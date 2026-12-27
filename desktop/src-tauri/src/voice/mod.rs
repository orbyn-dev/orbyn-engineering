//! Desktop streaming voice capture, model inspection, global hotkey, and Tauri IPC bridge.
//!
//! Exposes `voice_status`, `voice_start`, `voice_stop`, `voice_cancel`,
//! `voice_configure_hotkey`, and `voice_list_models` to the main application webview,
//! emitting `"orbyn://voice-transcript"` and `"orbyn://voice-hotkey"` events.

mod active_window;
mod hotkey;
mod live_capture;
#[cfg(test)]
mod live_capture_tests;
mod live_transport;
mod startup;
mod turn_engine;
mod types;
mod worker;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use orbyn_voice::{ModelDirResolver, VoiceEngineKind, VoiceModelManifest, resolve_voice_engine};
use tauri::{AppHandle, Manager, State, WebviewWindow};

pub use self::hotkey::DesktopVoiceHotkeyResult;
pub use self::types::{
    DesktopLiveCaptureOptions, DesktopLiveCaptureStartResult, DesktopVoiceModelPack,
    DesktopVoiceStartOptions, DesktopVoiceStartResult, DesktopVoiceStatus, DesktopVoiceStopResult,
    DesktopVoiceTranscriptEvent,
};
use self::worker::{WorkerParams, run_voice_worker};
use crate::desktop_coord::{AudioArbiter, AudioLease, AudioOwner};

const GRACEFUL_STOP_TIMEOUT: Duration = Duration::from_millis(3500);

/// Tauri event emitted for streaming voice VAD updates, partial transcripts, final transcripts, and errors.
pub const EVENT_VOICE_TRANSCRIPT: &str = "orbyn://voice-transcript";

/// Tauri event emitted when the global voice hotkey is pressed, released, or toggled.
pub const EVENT_VOICE_HOTKEY: &str = "orbyn://voice-hotkey";

const UNAVAILABLE: &str = "unavailable";

pub(super) struct VoiceRuntimeState {
    session_id: Option<String>,
    requests: startup::RequestIds,
    startup: Option<std::sync::mpsc::SyncSender<startup::Reply>>,
    listening: bool,
    configured_engine: VoiceEngineKind,
    last_transcript: Option<String>,
    last_routed_prompt: Option<String>,
    last_utterance_seq: Option<u64>,
    last_error: Option<String>,
    finish_flag: Option<Arc<AtomicBool>>,
    cancel_flag: Option<Arc<AtomicBool>>,
    done_signal: Option<Arc<(Mutex<bool>, Condvar)>>,
    audio_lease: Option<AudioLease>,
    hotkey: hotkey::HotkeyState,
}

impl Default for VoiceRuntimeState {
    fn default() -> Self {
        Self {
            session_id: None,
            requests: Default::default(),
            startup: None,
            listening: false,
            configured_engine: VoiceEngineKind::BuiltinSherpa,
            last_transcript: None,
            last_routed_prompt: None,
            last_utterance_seq: None,
            last_error: None,
            finish_flag: None,
            cancel_flag: None,
            done_signal: None,
            audio_lease: None,
            hotkey: hotkey::HotkeyState::default(),
        }
    }
}

fn wake_done_signal(signal: &(Mutex<bool>, Condvar)) {
    let (lock, cvar) = signal;
    if let Ok(mut done) = lock.lock() {
        *done = true;
        cvar.notify_all();
    }
}

/// Managed Tauri state tracking the active desktop voice session and global hotkey.
pub struct DesktopVoiceState {
    next_session_seq: AtomicU64,
    inner: Arc<Mutex<VoiceRuntimeState>>,
    hotkey_apply_lock: Mutex<()>,
    live_capture: live_capture::LiveCaptureRuntime,
}

impl Default for DesktopVoiceState {
    fn default() -> Self {
        Self {
            next_session_seq: AtomicU64::new(1),
            inner: Arc::new(Mutex::new(VoiceRuntimeState::default())),
            hotkey_apply_lock: Mutex::new(()),
            live_capture: live_capture::LiveCaptureRuntime::default(),
        }
    }
}

impl DesktopVoiceState {
    /// Begins a new session, cancelling any previously active session first.
    /// Keeps `configured_engine` intact when a fallback engine is active.
    pub fn begin_session(
        &self,
        configured_engine: VoiceEngineKind,
        startup_id: Option<u64>,
        arb: Option<&AudioArbiter>,
    ) -> Result<startup::PendingSession, String> {
        let seq = self.next_session_seq.fetch_add(1, Ordering::SeqCst);
        let session_id = format!("voice-desktop-{seq}");
        let finish_flag = Arc::new(AtomicBool::new(false));
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let done_signal = Arc::new((Mutex::new(false), Condvar::new()));
        let mut guard = self.inner.lock().map_err(|_| UNAVAILABLE.to_owned())?;
        guard.requests.register(startup_id)?;
        if let Some(previous_cancel) = guard.cancel_flag.take() {
            previous_cancel.store(true, Ordering::SeqCst);
        }
        if let Some(previous_done) = guard.done_signal.take() {
            wake_done_signal(&previous_done);
        }
        let owner = AudioOwner::Dictation {
            session_id: session_id.clone(),
        };
        guard.audio_lease = arb.map(|a| a.acquire_lease(owner).lease);
        guard.finish_flag = Some(Arc::clone(&finish_flag));
        guard.cancel_flag = Some(Arc::clone(&cancel_flag));
        guard.done_signal = Some(done_signal);
        guard.session_id = Some(session_id.clone());
        let (tx, ready) = std::sync::mpsc::sync_channel(1);
        guard.startup = Some(tx);
        guard.listening = false;
        guard.configured_engine = configured_engine;
        guard.last_transcript = None;
        guard.last_routed_prompt = None;
        guard.last_utterance_seq = None;
        guard.last_error = None;
        Ok((session_id, finish_flag, cancel_flag, ready))
    }

    /// Claims the dictation audio lease on `arb` before stopping any active live-capture session,
    /// eliminating the TOCTOU window where a concurrent live-capture start could acquire the
    /// microphone between `live_capture.stop` and `begin_session`.
    pub fn begin_session_preempting_live(
        &self,
        configured_engine: VoiceEngineKind,
        startup_id: Option<u64>,
        arb: Option<&AudioArbiter>,
    ) -> Result<(startup::PendingSession, Option<std::thread::JoinHandle<()>>), String> {
        let started = self.begin_session(configured_engine, startup_id, arb)?;
        Ok((started, self.live_capture.stop_for_dictation()))
    }

    /// Requests graceful finalization of any active session (`stream.finish()` -> final transcript),
    /// optionally waiting up to `timeout` for the worker to flush `Final`.
    pub fn stop_session_wait(
        &self,
        timeout: Duration,
        arb: Option<&AudioArbiter>,
    ) -> Result<DesktopVoiceStopResult, String> {
        let (was_listening, session_id, done_signal) = {
            let mut guard = self.inner.lock().map_err(|_| UNAVAILABLE.to_owned())?;
            if guard.startup.is_some() {
                return Ok(Self::cancel_locked(&mut guard, arb));
            }
            let was_listening = guard.listening;
            let session_id = guard.session_id.clone();
            if let Some(finish) = guard.finish_flag.take() {
                finish.store(true, Ordering::SeqCst);
            }
            guard.listening = false;
            (was_listening, session_id, guard.done_signal.clone())
        };

        if was_listening
            && !timeout.is_zero()
            && let Some(signal) = done_signal
        {
            let (lock, cvar) = &*signal;
            let deadline = Instant::now() + timeout;
            if let Ok(mut done) = lock.lock() {
                while !*done {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        break;
                    }
                    match cvar.wait_timeout(done, remaining) {
                        Ok((guard, wait_res)) => {
                            done = guard;
                            if wait_res.timed_out() {
                                break;
                            }
                        }
                        Err(_) => break,
                    }
                }
            }
        }

        let (last_transcript, routed_prompt, utterance_seq) = self
            .inner
            .lock()
            .ok()
            .map(|guard| {
                (
                    guard.last_transcript.clone(),
                    guard.last_routed_prompt.clone(),
                    guard.last_utterance_seq,
                )
            })
            .unwrap_or((None, None, None));

        Ok(DesktopVoiceStopResult {
            stopped: was_listening,
            session_id,
            last_transcript,
            routed_prompt,
            utterance_seq,
        })
    }

    /// Requests graceful finalization without blocking (for unit tests).
    #[cfg(test)]
    pub fn stop_session(&self) -> Result<DesktopVoiceStopResult, String> {
        self.stop_session_wait(Duration::ZERO, None)
    }

    /// Aborts any active session without emitting a final transcript.
    pub fn cancel_session(
        &self,
        a: Option<&AudioArbiter>,
    ) -> Result<DesktopVoiceStopResult, String> {
        self.cancel_request(None, a)
    }

    /// Records the latest finalized utterance for the active session (supports multi-utterance continuous mode).
    pub(super) fn record_utterance(
        inner: &Mutex<VoiceRuntimeState>,
        session_id: &str,
        utterance_seq: u64,
        transcript: String,
        routed_prompt: Option<String>,
    ) {
        if let Ok(mut guard) = inner.lock()
            && guard.session_id.as_deref() == Some(session_id)
        {
            guard.last_utterance_seq = Some(utterance_seq);
            guard.last_transcript = Some(transcript);
            guard.last_routed_prompt = routed_prompt;
        }
    }

    /// Marks the given session as finished if it is still the active session.
    pub(super) fn finish_session(
        inner: &Mutex<VoiceRuntimeState>,
        arb: Option<&AudioArbiter>,
        session_id: &str,
        final_transcript: Option<String>,
        error: Option<String>,
    ) {
        if let Ok(mut guard) = inner.lock()
            && guard.session_id.as_deref() == Some(session_id)
            && guard.cancel_flag.is_some()
        {
            if let Some(tx) = guard.startup.take()
                && let Some(message) = &error
            {
                let _ = tx.try_send(Err(message.clone()));
            }
            guard.listening = false;
            guard.finish_flag = None;
            guard.cancel_flag = None;
            if let (Some(a), Some(lease)) = (arb, guard.audio_lease.take()) {
                a.release_lease(&lease);
            }
            if final_transcript.is_some() {
                guard.last_transcript = final_transcript;
            }
            if error.is_some() {
                guard.last_error = error;
            }
            if let Some(done) = guard.done_signal.take() {
                wake_done_signal(&done);
            }
        }
    }

    /// Computes the current [`DesktopVoiceStatus`] against `resource_dir`.
    pub fn status(&self, resource_dir: Option<&Path>) -> Result<DesktopVoiceStatus, String> {
        let (listening, configured_engine, last_error) = {
            let guard = self.inner.lock().map_err(|_| UNAVAILABLE.to_owned())?;
            (
                guard.listening,
                guard.configured_engine,
                guard.last_error.clone(),
            )
        };

        let resolver = build_resolver(None, resource_dir);
        let model_dir_checked = resolver
            .candidate_dirs()
            .into_iter()
            .map(|p| p.display().to_string())
            .collect();

        let manifest = VoiceModelManifest::load_embedded().map_err(|e| e.to_string())?;
        let model_installed = manifest
            .packs
            .iter()
            .filter(|pack| pack.required)
            .all(|pack| manifest.resolve_pack(&pack.id, &resolver).is_ok());

        let resolution = resolve_voice_engine(configured_engine, "en-US", &resolver, resource_dir);
        let unavailable = desktop_stream_error(resolution.engine);
        let effective_model_installed =
            model_installed || (resolution.engine == VoiceEngineKind::OsNative && resolution.ready);

        Ok(DesktopVoiceStatus {
            ready: resolution.ready && unavailable.is_none(),
            listening,
            model_installed: effective_model_installed,
            model_dir_checked,
            engine: resolution.engine,
            error: last_error
                .or_else(|| unavailable.map(str::to_owned))
                .or(resolution.error),
        })
    }

    /// Registers or replaces the global voice hotkey.
    pub fn configure_hotkey(
        &self,
        app: &AppHandle,
        hotkey: &str,
        push_to_talk: bool,
    ) -> Result<DesktopVoiceHotkeyResult, String> {
        hotkey::configure_hotkey(
            &self.inner,
            &self.hotkey_apply_lock,
            app,
            hotkey,
            push_to_talk,
        )
    }

    /// Re-attempts global voice hotkey registration once after another owner releases a chord.
    pub fn retry_if_unregistered(&self, app: &AppHandle) {
        hotkey::retry_if_unregistered(&self.inner, &self.hotkey_apply_lock, app);
    }
}

/// Stops any active voice session and unregisters the voice hotkey cleanly on `RunEvent::Exit`.
pub fn shutdown(app: &AppHandle) {
    if let Some(voice) = app.try_state::<DesktopVoiceState>() {
        let _ = voice.live_capture.stop(true);
        let _ = voice.cancel_session(app.try_state::<AudioArbiter>().as_deref());
        hotkey::unregister_hotkey(&voice.inner, &voice.hotkey_apply_lock, app);
    }
}

/// Lists all embedded voice model packs with their installed status against `resource_dir`.
pub fn list_model_packs(resource_dir: Option<&Path>) -> Result<Vec<DesktopVoiceModelPack>, String> {
    let manifest = VoiceModelManifest::load_embedded().map_err(|e| e.to_string())?;
    let resolver = build_resolver(None, resource_dir);

    Ok(manifest
        .packs
        .iter()
        .map(|pack| {
            let installed = manifest.resolve_pack(&pack.id, &resolver).is_ok();
            let file_bytes: u64 = pack.files.iter().map(|file| file.size_bytes).sum();
            let approx_bytes = if file_bytes > 0 {
                file_bytes
            } else {
                u64::from(pack.approx_size_mb) * 1024 * 1024
            };
            DesktopVoiceModelPack {
                id: pack.id.clone(),
                name: pack.name.clone(),
                description: pack.description.clone(),
                required: pack.required,
                installed,
                approx_bytes,
            }
        })
        .collect())
}

pub(super) fn build_resolver(
    explicit_dir: Option<PathBuf>,
    resource_dir: Option<&Path>,
) -> ModelDirResolver {
    let mut resolver = ModelDirResolver::new(explicit_dir);
    if let Some(dir) = resource_dir {
        resolver = resolver.with_app_resources_dir(dir);
    }
    resolver
}

use crate::presence::require_product_caller as require_caller;

fn desktop_stream_error(engine: VoiceEngineKind) -> Option<&'static str> {
    match engine {
        VoiceEngineKind::Fake => Some("The test recognizer cannot capture live speech."),
        VoiceEngineKind::BuiltinSherpa | VoiceEngineKind::OsNative => None,
    }
}

#[tauri::command]
pub fn voice_status(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, DesktopVoiceState>,
) -> Result<DesktopVoiceStatus, String> {
    require_caller(&window)?;
    let resource_dir = app.path().resource_dir().ok();
    state.status(resource_dir.as_deref())
}

#[tauri::command]
pub async fn voice_start(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, DesktopVoiceState>,
    options: Option<DesktopVoiceStartOptions>,
) -> Result<DesktopVoiceStartResult, String> {
    require_caller(&window)?;
    let mut options = options.unwrap_or_default();
    let requested_engine = options.engine.unwrap_or(VoiceEngineKind::BuiltinSherpa);
    let locale = options
        .locale
        .take()
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "en-US".to_owned());
    let explicit_model_dir = options
        .model_dir
        .take()
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from);
    let resource_dir = app.path().resource_dir().ok();
    let worker_app = app.clone();
    let arbiter = app.try_state::<AudioArbiter>();
    let arb = arbiter.as_deref();
    let ((session_id, finish_flag, cancel_flag, ready), previous) =
        state.begin_session_preempting_live(requested_engine, options.startup_id, arb)?;
    let inner = Arc::clone(&state.inner);
    let worker_session_id = session_id.clone();
    if let Err(err) = std::thread::Builder::new()
        .name("orbyn-voice-session".to_owned())
        .spawn(move || {
            if let Some(worker) = previous {
                let _ = worker.join();
            }
            run_voice_worker(WorkerParams {
                app: worker_app,
                inner,
                session_id: worker_session_id,
                finish_flag,
                cancel_flag,
                engine_kind: requested_engine,
                locale,
                explicit_model_dir,
                resource_dir,
                options,
            });
        })
    {
        let msg = Some(err.to_string());
        DesktopVoiceState::finish_session(&state.inner, arb, &session_id, None, msg);
        return Err(format!("Failed to start voice session thread: {err}"));
    }
    let id = session_id.clone();
    let engine = tauri::async_runtime::spawn_blocking(move || {
        let arb = app.try_state::<AudioArbiter>();
        app.state::<DesktopVoiceState>().await_startup(
            &id,
            arb.as_deref(),
            ready,
            Duration::from_secs(45),
        )
    })
    .await
    .map_err(|err| err.to_string())??;
    Ok(DesktopVoiceStartResult {
        session_id,
        listening: true,
        engine,
    })
}

#[tauri::command]
pub async fn voice_stop(
    window: WebviewWindow,
    app: AppHandle,
) -> Result<DesktopVoiceStopResult, String> {
    require_caller(&window)?;
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<DesktopVoiceState>().stop_session_wait(
            GRACEFUL_STOP_TIMEOUT,
            app.try_state::<AudioArbiter>().as_deref(),
        )
    })
    .await
    .map_err(|err| err.to_string())?
}

#[tauri::command]
pub fn voice_cancel(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, DesktopVoiceState>,
    startup_id: Option<u64>,
) -> Result<DesktopVoiceStopResult, String> {
    require_caller(&window)?;
    state.cancel_request(startup_id, app.try_state::<AudioArbiter>().as_deref())
}

#[tauri::command]
pub fn voice_configure_hotkey(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, DesktopVoiceState>,
    hotkey: String,
    push_to_talk: bool,
) -> Result<DesktopVoiceHotkeyResult, String> {
    require_caller(&window)?;
    state.configure_hotkey(&app, &hotkey, push_to_talk)
}

#[tauri::command]
pub fn voice_list_models(
    window: WebviewWindow,
    app: AppHandle,
) -> Result<Vec<DesktopVoiceModelPack>, String> {
    require_caller(&window)?;
    let resource_dir = app.path().resource_dir().ok();
    list_model_packs(resource_dir.as_deref())
}

#[tauri::command]
pub async fn voice_live_capture_start(
    window: WebviewWindow,
    app: AppHandle,
    options: DesktopLiveCaptureOptions,
) -> Result<DesktopLiveCaptureStartResult, String> {
    require_caller(&window)?;
    tauri::async_runtime::spawn_blocking(move || {
        live_capture::start_live_capture_blocking(app, options)
    })
    .await
    .map_err(|err| format!("Live voice capture failed to start: {err}"))?
}

#[tauri::command]
pub fn voice_live_capture_set_muted(
    window: WebviewWindow,
    state: State<'_, DesktopVoiceState>,
    muted: bool,
) -> Result<bool, String> {
    require_caller(&window)?;
    Ok(state.live_capture.set_muted(muted))
}

#[tauri::command]
pub fn voice_live_capture_set_speaking(
    window: WebviewWindow,
    state: State<'_, DesktopVoiceState>,
    speaking: bool,
) -> Result<bool, String> {
    require_caller(&window)?;
    Ok(state.live_capture.set_speaking(speaking))
}

#[tauri::command]
pub async fn voice_live_capture_stop(
    window: WebviewWindow,
    app: AppHandle,
) -> Result<bool, String> {
    require_caller(&window)?;
    tauri::async_runtime::spawn_blocking(move || {
        app.state::<DesktopVoiceState>().live_capture.stop(true)
    })
    .await
    .map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests;
