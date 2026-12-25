//! The frame loop: polls a tab while anyone watches or records.

use super::crash::{Crashes, bring_back};
use super::favicon::{FAVICON, favicon_url};
use super::load;
use super::lock;
use super::worker_stream::{
    PreviewCadence, PrivacyDecision, WorkerPreviewFrameMeta, build_worker_frame,
    classify_private_surface, now_unix_ms,
};
use super::{
    FRAME_EVERY, FRAME_QUALITY, HISTORY_TICKS, PROFILE_REMOVAL_DEADLINE, PROFILE_REMOVAL_RETRY,
    RECORDING_SAFE_FOCUS, Tab, WORKER_SURFACE_PROBE,
};
use crate::browser::preview_bridge;
use crate::browser::preview_recording::MAX_JPEG;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const DEFAULT_PUMP_TICK: Duration = Duration::from_millis(100);
const FOCUSED_PUMP_TICK: Duration = Duration::from_millis(40);

struct SurfaceProbe {
    url: String,
    title: String,
    scroll_x: f64,
    scroll_y: f64,
    password_focus: bool,
}

fn parse_surface_probe(value: &serde_json::Value) -> Result<SurfaceProbe, &'static str> {
    let url = value["url"]
        .as_str()
        .ok_or("Surface probe missing url")?
        .to_owned();
    let title = value["title"]
        .as_str()
        .ok_or("Surface probe missing title")?
        .to_owned();
    let scroll_x = value["scrollX"]
        .as_f64()
        .filter(|v| v.is_finite())
        .unwrap_or(0.0);
    let scroll_y = value["scrollY"]
        .as_f64()
        .filter(|v| v.is_finite())
        .unwrap_or(0.0);
    let password_focus = value["passwordFocus"]
        .as_bool()
        .ok_or("Surface probe missing passwordFocus")?;
    Ok(SurfaceProbe {
        url,
        title,
        scroll_x,
        scroll_y,
        password_focus,
    })
}

/// How long one periodic read may take. A read sent as the page swaps documents can
/// go unanswered, and the tab's session is held for the whole wait, so a lost reply
/// skips this look instead of stalling the pump until the command timeout.
const READ_TIMEOUT: Duration = Duration::from_secs(2);

pub(super) fn decode_base64(text: &str) -> Vec<u8> {
    let value = |byte: u8| match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0u8);
    for six in text.bytes().filter_map(value) {
        bits = (bits << 6) | u32::from(six);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    out
}

/// The document's own word on loading, and the browser's code when it shows its error page.
const LOAD_STATE: &str = r"(() => ({
  ready: document.readyState,
  at: location.href,
  code: (document.querySelector('.error-code') || {}).textContent || ''
}))()";

/// Follows a load the page started itself, such as a link or a script, which no request told this side about.
/// `loading` is the main frame's own start-to-stop, which is known before the new document commits.
fn note_load(tab: &Tab, state: &serde_json::Value, loading: bool, destination_known: bool) {
    let ready = state["ready"].as_str().unwrap_or("complete");
    let at = state["at"].as_str().unwrap_or_default();
    let mut info = lock(&tab.info);
    // A retry of a failed page leaves the browser's error page in place until the new one answers: loading first.
    if loading {
        if info.load != load::LOADING {
            load::set(&mut info, load::LOADING, None);
        }
    } else if at.starts_with(load::ERROR_PAGE) {
        // The code is the browser's. The destination is the tab's address once this poll's history has been
        // read; without it the failure is published with no address, so the panel offers no Reload that could
        // go back to the page before.
        let asked = if destination_known {
            info.url.clone()
        } else {
            String::new()
        };
        let current = info.load_error.as_ref().map(|failure| failure.url.as_str());
        if info.load != load::FAILED || (destination_known && current != Some(asked.as_str())) {
            let code = state["code"].as_str().unwrap_or_default().trim();
            let code = if code.is_empty() {
                "net::ERR_FAILED".to_owned()
            } else {
                format!("net::{code}")
            };
            load::set(&mut info, load::FAILED, Some(load::error(&asked, &code)));
        }
    } else if ready != "complete" {
        if info.load != load::LOADING {
            load::set(&mut info, load::LOADING, None);
        }
    } else if info.load != load::IDLE {
        load::set(&mut info, load::IDLE, None);
    }
}

async fn refresh_metadata(tab: &Tab) {
    let mut session = tab.session.lock().await;
    let history = session.history_within(READ_TIMEOUT).await;
    let title = session.title_within(READ_TIMEOUT).await;
    let icon = session.read_within(FAVICON, READ_TIMEOUT).await;
    let state = session.read_within(LOAD_STATE, READ_TIMEOUT).await;
    let loading = session.main_frame_loading();
    preview_bridge::settle(&tab.bridge, &mut session, &tab.files).await;
    let destination_known = history.is_ok();
    if let Ok(history) = history {
        tab.note_history(&history);
    }
    // After history, so a failed page is named by the address the tab now shows.
    if let Ok(state) = state {
        note_load(tab, &state, loading, destination_known);
    }
    if let Ok(title) = title {
        lock(&tab.info).title = title;
    }
    if let Ok(icon) = icon {
        let mut info = lock(&tab.info);
        info.favicon_url = favicon_url(&icon, &info.url);
    }
}

/// Takes a closed tab's profile away. The browser that used it was stopped a moment
/// before, so the system can still refuse to delete files it has not released; a refusal
/// is retried inside the one-second deadline other owned folders get, and one that
/// outlasts it is returned so the caller can log its path and OS error. A profile left
/// behind is a folder nothing else ever collects.
pub(super) async fn remove_profile(profile: &std::path::Path) -> std::io::Result<()> {
    let deadline = Instant::now() + PROFILE_REMOVAL_DEADLINE;
    loop {
        match std::fs::remove_dir_all(profile) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) if Instant::now() >= deadline => return Err(error),
            Err(_) => tokio::time::sleep(PROFILE_REMOVAL_RETRY).await,
        }
    }
}

/// Polls frames while anyone wants them. A page that did not change sends nothing,
/// and a tab that stops answering just skips that frame.
pub(super) async fn pump(tab: Arc<Tab>) {
    let mut last = Vec::new();
    let mut tick_period = DEFAULT_PUMP_TICK;
    let mut ticks = tokio::time::interval(tick_period);
    let mut since_history = Instant::now();
    let mut last_view = Instant::now() - FRAME_EVERY;
    let mut crashes = Crashes::default();
    'frames: loop {
        tokio::select! {
            () = tab.stop.cancelled() => {
                let recording = { lock(&tab.recording).take() };
                if let Some(recording) = recording
                    && let Err(error) = recording.finish(Some("The tab closed while recording.")).await
                {
                    tracing::warn!(%error, "could not finalize a closed tab's recording");
                }
                let (profile, keep) = (tab.profile.clone(), tab.keep_profile);
                let files = tab.files.clone();
                // Dropping the last handle stops the browser; its files are only free
                // once the process has gone, which is why the removal is retried.
                drop(tab);
                if !keep
                    && let Err(error) = remove_profile(&profile).await
                {
                    tracing::warn!(
                        %error,
                        path = %profile.display(),
                        "could not remove a closed preview tab's profile"
                    );
                }
                let _ = std::fs::remove_dir_all(files);
                return;
            }
            _ = ticks.tick() => {}
        }
        let recording = { lock(&tab.recording).clone() };
        let record_due = match &recording {
            Some(recording) => recording.due().await,
            None => false,
        };
        let viewers = tab.frames.receiver_count();
        let worker_viewers = tab.worker_frames.receiver_count();
        let any_viewers = viewers > 0 || worker_viewers > 0;
        let effective_cadence = lock(&tab.cadence_tracker).effective();
        let desired_tick = if effective_cadence == Some(PreviewCadence::Focused) {
            FOCUSED_PUMP_TICK
        } else {
            DEFAULT_PUMP_TICK
        };
        if desired_tick != tick_period {
            tick_period = desired_tick;
            ticks = tokio::time::interval(tick_period);
        }
        let frame_interval = match effective_cadence {
            Some(cadence) => cadence.interval(),
            None => Some(FRAME_EVERY),
        };
        // Consume before capture: a subscription during capture stays pending
        // for the next tick, even when the viewer count does not change.
        if tab.initial_frame_pending.swap(false, Ordering::AcqRel) {
            last.clear();
        }
        let view_due =
            any_viewers && frame_interval.is_some_and(|interval| last_view.elapsed() >= interval);
        // The title and icon are the tab's own state, shown in its tab strip, so they are
        // refreshed even while nobody watches frames.
        if since_history.elapsed() >= FRAME_EVERY * HISTORY_TICKS {
            since_history = Instant::now();
            tokio::select! {
                biased;
                () = tab.stop.cancelled() => continue,
                () = refresh_metadata(&tab) => {}
            }
        }
        if !view_due && !record_due {
            continue;
        }
        let probe_worker_surface = view_due && worker_viewers > 0;
        // Capture owns its reply slot, so metadata and input can use the session
        // while the browser renders. Close cancels that slot before releasing Tab.
        let prepare = async {
            let mut session = tab.session.lock().await;
            let pre_doc_gen = session.document_generation();
            let pre_viewport_epoch = tab.viewport_epoch.load(Ordering::Acquire);
            let pre_nav_in_flight = tab.in_flight_navigation.load(Ordering::Acquire);
            let pre_probe = if probe_worker_surface {
                Some(
                    session
                        .isolated_read_within(WORKER_SURFACE_PROBE, READ_TIMEOUT)
                        .await
                        .map_err(|_| "Live surface probe unavailable")
                        .and_then(|value| parse_surface_probe(&value)),
                )
            } else {
                None
            };
            let request = if record_due && let Some(recording) = &recording {
                let safe = !recording.keys_enabled()
                    || session
                        .isolated_read_within(RECORDING_SAFE_FOCUS, READ_TIMEOUT)
                        .await
                        .is_ok_and(|value| value == json!(true));
                Some(recording.begin_capture(pre_doc_gen, safe))
            } else {
                None
            };
            (
                session.pending_frame(FRAME_QUALITY),
                request,
                pre_doc_gen,
                pre_viewport_epoch,
                pre_nav_in_flight,
                pre_probe,
            )
        };
        let (
            capture,
            recording_request,
            pre_doc_gen,
            pre_viewport_epoch,
            pre_nav_in_flight,
            pre_probe,
        ) = tokio::select! {
            biased;
            () = tab.stop.cancelled() => continue 'frames,
            prepared = prepare => prepared,
        };
        let capture = async move { (capture.await, recording_request) };
        tokio::pin!(capture);
        let (frame, recording_request) = loop {
            tokio::select! {
                biased;
                () = tab.stop.cancelled() => continue 'frames,
                frame = &mut capture => break frame,
                // Reuse the pump's existing ticks: metadata keeps its cadence
                // even if this capture will never produce a reply.
                _ = ticks.tick() => {
                    if since_history.elapsed() >= FRAME_EVERY * HISTORY_TICKS {
                        since_history = Instant::now();
                        tokio::select! {
                            biased;
                            () = tab.stop.cancelled() => continue 'frames,
                            frame = &mut capture => break frame,
                            () = refresh_metadata(&tab) => {}
                        }
                    }
                }
            }
        };
        let complete = async {
            let mut session = tab.session.lock().await;
            let post_doc_gen = session.document_generation();
            let post_viewport_epoch = tab.viewport_epoch.load(Ordering::Acquire);
            let post_nav_in_flight = tab.in_flight_navigation.load(Ordering::Acquire);
            let post_probe = if probe_worker_surface {
                Some(
                    session
                        .isolated_read_within(WORKER_SURFACE_PROBE, READ_TIMEOUT)
                        .await
                        .map_err(|_| "Live surface probe unavailable")
                        .and_then(|value| parse_surface_probe(&value)),
                )
            } else {
                None
            };
            let captured = if let (Ok(frame), Some(request)) = (&frame, recording_request) {
                let safe = if recording
                    .as_ref()
                    .is_some_and(|recording| recording.keys_enabled())
                {
                    session
                        .isolated_read_within(RECORDING_SAFE_FOCUS, READ_TIMEOUT)
                        .await
                        .is_ok_and(|value| value == json!(true))
                } else {
                    true
                };
                // Reject the encoded size before allocating the decoded byte vector.
                let jpeg = (frame.len() <= (MAX_JPEG / 3 + 1) * 4).then(|| decode_base64(frame));
                let current = lock(&tab.recording).clone();
                request.finish(jpeg, post_doc_gen, safe, current.as_ref())
            } else {
                None
            };
            (
                frame,
                captured,
                post_doc_gen,
                post_viewport_epoch,
                post_nav_in_flight,
                post_probe,
            )
        };
        let (frame, captured, post_doc_gen, post_viewport_epoch, post_nav_in_flight, post_probe) = tokio::select! {
            biased;
            () = tab.stop.cancelled() => continue 'frames,
            completed = complete => completed,
        };
        let Ok(frame) = frame else {
            if !tab.session.lock().await.is_alive().await {
                bring_back(&tab, &mut crashes).await;
            }
            continue;
        };
        preview_bridge::settle(&tab.bridge, &mut *tab.session.lock().await, &tab.files).await;
        if let Some(captured) = captured {
            // Normal frames hand over without waiting on encoding.
            captured.submit().await;
        }
        if view_due {
            last_view = Instant::now();
            let (surface_id, info_url, info_title, width, height, scale) = {
                let info = lock(&tab.info);
                (
                    info.id.clone(),
                    info.url.clone(),
                    info.title.clone(),
                    info.width,
                    info.height,
                    info.zoom,
                )
            };
            let (scroll_x, scroll_y) = match &post_probe {
                Some(Ok(probe)) => (probe.scroll_x, probe.scroll_y),
                _ => (0.0, 0.0),
            };
            let decision = if pre_doc_gen != post_doc_gen {
                PrivacyDecision::Suppress {
                    reason: "Document changed during capture".into(),
                }
            } else if pre_viewport_epoch != post_viewport_epoch {
                PrivacyDecision::Suppress {
                    reason: "Viewport changed during capture".into(),
                }
            } else if pre_nav_in_flight || post_nav_in_flight {
                PrivacyDecision::Suppress {
                    reason: "Navigation in progress".into(),
                }
            } else if probe_worker_surface {
                match (&pre_probe, &post_probe) {
                    (Some(Ok(pre)), Some(Ok(post))) => {
                        let pre_decision =
                            classify_private_surface(&pre.url, &pre.title, pre.password_focus);
                        if pre_decision.is_suppressed() {
                            pre_decision
                        } else {
                            classify_private_surface(&post.url, &post.title, post.password_focus)
                        }
                    }
                    (Some(Err(reason)), _) | (_, Some(Err(reason))) => PrivacyDecision::Suppress {
                        reason: (*reason).into(),
                    },
                    _ => PrivacyDecision::Suppress {
                        reason: "Live surface probe unavailable".into(),
                    },
                }
            } else {
                classify_private_surface(&info_url, &info_title, false)
            };

            if worker_viewers > 0 {
                let sequence = tab
                    .worker_frame_sequence
                    .fetch_add(1, Ordering::AcqRel)
                    .saturating_add(1);
                let meta = WorkerPreviewFrameMeta {
                    workspace_id: tab.workspace_id.clone(),
                    generation: tab.workspace_generation,
                    surface_id,
                    viewport_epoch: post_viewport_epoch,
                    sequence,
                    captured_at_ms: now_unix_ms(),
                    width,
                    height,
                    scroll_x,
                    scroll_y,
                    scale,
                    redacted: false,
                    redact_reason: None,
                };
                let worker_frame = build_worker_frame(meta, Some(frame.clone()), decision.clone());
                let _ = tab.worker_frames.send(worker_frame);
            }

            if decision.is_suppressed() {
                last.clear();
                tab.clear_pointer();
            } else if viewers > 0 {
                let digest = Sha256::digest(frame.as_bytes()).to_vec();
                if digest != last {
                    last = digest;
                    let _ = tab.frames.send(Arc::from(frame));
                }
            }
        }
    }
}
