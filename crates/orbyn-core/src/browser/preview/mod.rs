//! The page a person watches beside a thread, and the servers a thread started. A
//! tab is a headless Chrome of its own, on a profile of its own, separate from the
//! governed browser agents use. Frames are polled and go out only while someone
//! watches or records. This is local: a client watches over the same access as the
//! rest of the API, and nothing here reaches another machine.

pub mod bridge;
mod crash;
mod inspect;
mod load;
mod open;
mod profiles;
mod pump;
pub(crate) mod recording;
mod servers;
mod tabs;
pub(crate) mod trace;
mod worker_privacy;
pub mod worker_stream;
#[cfg(test)]
mod worker_stream_tests;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use orbyn_contracts::{
    PointerPhase, PreviewPointer, PreviewTab, SessionWorkspaceMode, WorkerPointerEvent,
    WorkerPreviewFrame,
};
use tokio::sync::{broadcast, watch};
use tokio_util::sync::CancellationToken;

use crate::browser::preview_bridge::Bridge;
use crate::browser::preview_recording::Recording;
use crate::error::{CoreError, Result};
use crate::governance::computer::cdp::{BrowserSession, HistoryState, LaunchOptions};

pub(crate) use expressions::{DEFAULT_SCROLL, MAX_SCROLL, MAX_TYPE_CHARS, MAX_WAIT_TEXT_CHARS};
use inspect::{console, expressions, favicon, snapshots};
pub(crate) use snapshots::MAX_SELECTOR_CHARS;

const MAX_TABS: usize = 4;
const FRAME_EVERY: Duration = Duration::from_millis(200);
const FRAME_QUALITY: u32 = 60;
// Key overlays never inspect or retain a field value. Body and editing surfaces
// cannot establish safe focus (including a closed shadow root hosted by body).
// It runs in an isolated world, so the page cannot replace what it calls.
const RECORDING_SAFE_FOCUS: &str = r"(() => {
  const el = document.activeElement;
  return Boolean(el && document.hasFocus() && document.designMode === 'off' &&
    !el.closest('[contenteditable], [autocomplete=one-time-code]') &&
    ['BUTTON', 'A'].includes(el.tagName));
})()";

// Single-roundtrip isolated-world surface probe returning live URL, title, scroll offsets,
// and shadow-DOM / same-origin-iframe-piercing password focus state.
const WORKER_SURFACE_PROBE: &str = r#"(() => {
  const deepActive = (doc) => {
    let el = doc && doc.activeElement;
    for (let i = 0; i < 8 && el; i++) {
      if (el.shadowRoot && el.shadowRoot.activeElement) {
        el = el.shadowRoot.activeElement;
        continue;
      }
      if (el.tagName === 'IFRAME') {
        try {
          if (el.contentDocument && el.contentDocument.activeElement) {
            el = el.contentDocument.activeElement;
            continue;
          }
        } catch {
          return el;
        }
      }
      break;
    }
    return el;
  };
  const el = deepActive(document);
  let passwordFocus = false;
  if (el) {
    if (el.tagName === 'INPUT') {
      const t = (el.getAttribute('type') || '').toLowerCase();
      const ac = (el.getAttribute('autocomplete') || '').toLowerCase();
      if (t === 'password' || ac.includes('password') || ac === 'one-time-code') {
        passwordFocus = true;
      }
    }
    if (!passwordFocus && el.closest) {
      passwordFocus = Boolean(
        el.closest('[autocomplete="one-time-code"], [autocomplete="current-password"], [autocomplete="new-password"]')
      );
    }
  }
  return {
    url: String(location.href || ''),
    title: String(document.title || ''),
    scrollX: Number(window.scrollX || 0),
    scrollY: Number(window.scrollY || 0),
    passwordFocus,
  };
})()"#;

const DEFAULT_SIZE: (u32, u32) = (1280, 800);
/// A closed tab's profile is removed after the browser using it was stopped, which can
/// refuse the deletion for a moment: a directory-not-empty, sharing, lock or access-denied
/// error is retried within this deadline rather than leaking the folder.
const PROFILE_REMOVAL_DEADLINE: Duration = Duration::from_secs(1);
const PROFILE_REMOVAL_RETRY: Duration = Duration::from_millis(100);
/// Bounds a page's size, which sets how much memory each frame takes.
const SIZES: std::ops::RangeInclusive<u32> = 100..=4096;
/// How many frame ticks pass between looks at history, about one a second. A link
/// clicked in the page changes it with nobody telling this side.
const HISTORY_TICKS: u32 = 5;
const ZOOMS: std::ops::RangeInclusive<f64> = 0.25..=3.0;
pub(super) const HANDED_BACK_WINDOW: Duration = Duration::from_secs(4);

/// Whether an agent is actively driving the tab, paused because the person took over,
/// or in the brief confirmation window right after hand-back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum AgentControl {
    #[default]
    Idle,
    Active,
    Paused,
    HandedBack(Instant),
}

/// Signal emitted when agent pause state or run epoch changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct AgentLeaseSignal {
    pub(crate) paused: bool,
    pub(crate) epoch: u64,
}

pub(crate) struct Tab {
    pub(crate) info: Mutex<PreviewTab>,
    pub(crate) session: tokio::sync::Mutex<BrowserSession>,
    frames: broadcast::Sender<Arc<str>>,
    pub(crate) worker_frames: broadcast::Sender<WorkerPreviewFrame>,
    pub(crate) worker_frame_sequence: AtomicU64,
    pub(crate) worker_pointers: broadcast::Sender<WorkerPointerEvent>,
    pub(crate) worker_pointer_sequence: AtomicU64,
    initial_frame_pending: AtomicBool,
    pointers: broadcast::Sender<PreviewPointer>,
    trace: Mutex<crate::browser::preview_trace::Trace>,
    recording: Mutex<Option<Arc<Recording>>>,
    stop: CancellationToken,
    /// Woken by a person's Stop: it ends the navigation that is waiting on the page.
    stop_load: tokio::sync::Notify,
    pub(crate) agent_control: Mutex<AgentControl>,
    pub(crate) agent_paused_tx: watch::Sender<AgentLeaseSignal>,
    profile: PathBuf,
    /// A named profile stays when the tab ends.
    keep_profile: bool,
    browser: PathBuf,
    options: LaunchOptions,
    /// Clipboard, file chooser and downloads; see `preview_bridge`.
    pub(crate) bridge: Mutex<Bridge>,
    /// The tab's own folder for chosen and downloaded files, gone with the tab.
    pub(crate) files: PathBuf,
    /// Per-viewer adaptive cadence tracker (`None` effective keeps legacy `FRAME_EVERY`).
    pub(crate) cadence_tracker: Mutex<worker_stream::PreviewCadenceTracker>,
    /// Monotonically incremented on navigation, reload, resize, zoom, document change, and crash recovery.
    pub(crate) viewport_epoch: AtomicU64,
    /// True while a navigation or history step is in flight; causes worker preview capture to fail closed.
    pub(crate) in_flight_navigation: AtomicBool,
    /// Optional workspace isolation mode enforced at input boundaries.
    pub(crate) workspace_mode: Option<SessionWorkspaceMode>,
    /// Workspace lease identity for worker preview frame metadata.
    pub(crate) workspace_id: String,
    pub(crate) workspace_generation: u64,
    pub(crate) worker_id: String,
    pub(crate) worker_name: String,
}

#[derive(Default)]
pub struct PreviewManager {
    tabs: Mutex<HashMap<String, Arc<Tab>>>,
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl Tab {
    fn pointer(&self, phase: &str, x: f64, y: f64) {
        if self.stop.is_cancelled() {
            return;
        }
        let info = lock(&self.info);
        lock(&self.trace).emit(
            &self.pointers,
            phase,
            (x * info.zoom, y * info.zoom),
            (info.width, info.height),
        );
        if phase == "click"
            && let Some(recording) = lock(&self.recording).as_ref()
        {
            recording.mouse(x * info.zoom, y * info.zoom);
        }
        if let Some(mode) = self.workspace_mode
            && let Some(kind) = worker_stream::pointer_kind_for_workspace(mode)
        {
            let typed_phase = match phase {
                "click" => Some(PointerPhase::Click),
                "move" => Some(PointerPhase::Move),
                "clear" => Some(PointerPhase::Clear),
                _ => None,
            };
            if let Some(typed_phase) = typed_phase {
                let seq = self
                    .worker_pointer_sequence
                    .fetch_add(1, Ordering::AcqRel)
                    .saturating_add(1);
                let zoom = if info.zoom.is_finite() && info.zoom > 0.0 {
                    info.zoom
                } else {
                    1.0
                };
                let css_width = (f64::from(info.width) / zoom).round().max(1.0) as u32;
                let css_height = (f64::from(info.height) / zoom).round().max(1.0) as u32;
                let event = WorkerPointerEvent {
                    workspace_id: self.workspace_id.clone(),
                    generation: self.workspace_generation,
                    surface_id: info.id.clone(),
                    viewport_epoch: self.viewport_epoch.load(Ordering::Acquire),
                    sequence: seq,
                    captured_at_ms: worker_stream::now_unix_ms(),
                    x,
                    y,
                    width: css_width,
                    height: css_height,
                    scale: zoom,
                    worker_id: self.worker_id.clone(),
                    worker_name: self.worker_name.clone(),
                    kind,
                    phase: typed_phase,
                    acknowledged: true,
                    action_label: None,
                };
                if typed_phase == PointerPhase::Clear || worker_stream::is_verified_pointer(&event)
                {
                    let _ = self.worker_pointers.send(event);
                }
            }
        }
    }

    pub(crate) fn bump_viewport_epoch(&self) -> u64 {
        let mut current = self.viewport_epoch.load(Ordering::Acquire);
        loop {
            let next = current.saturating_add(1);
            match self.viewport_epoch.compare_exchange_weak(
                current,
                next,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return next,
                Err(observed) => current = observed,
            }
        }
    }

    fn clear_pointer(&self) {
        self.pointer("clear", 0.0, 0.0);
        if let Some(recording) = lock(&self.recording).as_ref() {
            recording.clear_input();
        }
    }

    fn view(&self) -> PreviewTab {
        let mut info = lock(&self.info).clone();
        info.viewers = self.frames.receiver_count();
        let recording = lock(&self.recording);
        info.recording = recording
            .as_ref()
            .is_some_and(|recording| recording.active());
        info.recording_error = recording.as_ref().and_then(|recording| recording.error());
        drop(recording);
        let bridge = lock(&self.bridge);
        info.file_chooser = bridge.chooser();
        info.downloads = bridge.downloads();
        info.console = bridge.console();
        drop(bridge);
        info.agent_control = {
            let mut agent = lock(&self.agent_control);
            match *agent {
                AgentControl::Idle => None,
                AgentControl::Active => Some("active".to_owned()),
                AgentControl::Paused => Some("paused".to_owned()),
                AgentControl::HandedBack(at) => {
                    if at.elapsed() < HANDED_BACK_WINDOW {
                        Some("handed_back".to_owned())
                    } else {
                        *agent = AgentControl::Active;
                        Some("active".to_owned())
                    }
                }
            }
        };
        info
    }

    /// Waits while the person holds control after taking over from the agent, then marks
    /// the agent active on this tab again (preserving an active hand-back confirmation window).
    pub(crate) async fn wait_agent_turn(&self) -> Result<()> {
        let mut rx = self.agent_paused_tx.subscribe();
        let start_epoch = rx.borrow_and_update().epoch;
        loop {
            let paused = {
                let mut agent = lock(&self.agent_control);
                if rx.borrow().epoch != start_epoch {
                    return Err(CoreError::RunClosed);
                }
                match *agent {
                    AgentControl::Paused => true,
                    AgentControl::HandedBack(at) if at.elapsed() < HANDED_BACK_WINDOW => {
                        if lock(&self.info).control == "human" {
                            *agent = AgentControl::Paused;
                            let _ = self.agent_paused_tx.send(AgentLeaseSignal {
                                paused: true,
                                epoch: start_epoch,
                            });
                            true
                        } else {
                            false
                        }
                    }
                    AgentControl::Idle | AgentControl::Active | AgentControl::HandedBack(_) => {
                        if lock(&self.info).control == "human" {
                            *agent = AgentControl::Paused;
                            let _ = self.agent_paused_tx.send(AgentLeaseSignal {
                                paused: true,
                                epoch: start_epoch,
                            });
                            true
                        } else {
                            *agent = AgentControl::Active;
                            false
                        }
                    }
                }
            };
            if !paused {
                return Ok(());
            }
            tokio::select! {
                () = self.stop.cancelled() => {
                    return Err(CoreError::NotFound("preview".into()));
                }
                changed = rx.wait_for(|signal| !signal.paused || signal.epoch != start_epoch) => {
                    let Ok(signal) = changed else {
                        return Err(CoreError::NotFound("preview".into()));
                    };
                    if signal.epoch != start_epoch {
                        return Err(CoreError::RunClosed);
                    }
                }
            }
        }
    }

    fn note_history(&self, history: &HistoryState) {
        let mut info = lock(&self.info);
        if !history.url.is_empty() {
            if info.url != history.url {
                self.bump_viewport_epoch();
                lock(&self.trace).emit(
                    &self.pointers,
                    "clear",
                    (0.0, 0.0),
                    (info.width, info.height),
                );
                info.favicon_url = None;
            }
            history.url.clone_into(&mut info.url);
        }
        info.can_go_back = history.can_go_back;
        info.can_go_forward = history.can_go_forward;
    }
}

fn check_size(width: u32, height: u32) -> Result<()> {
    if SIZES.contains(&width) && SIZES.contains(&height) {
        return Ok(());
    }
    Err(CoreError::Invalid(format!(
        "A preview is {} to {} pixels each way.",
        SIZES.start(),
        SIZES.end()
    )))
}

/// How a tab starts, apart from where it goes.
#[derive(Clone, Debug, Default)]
pub struct OpenHow {
    pub private: bool,
    pub profile: Option<String>,
    /// Base directory owned by a Crew role workspace; each tab gets an isolated subdirectory.
    pub workspace_profile: Option<PathBuf>,
    /// Optional worker workspace isolation mode enforced at input boundaries.
    pub workspace_mode: Option<SessionWorkspaceMode>,
    /// Optional worker workspace lease identifier and generation for frame metadata.
    pub workspace_id: Option<String>,
    pub workspace_generation: u64,
}

/// A page action an agent asked for, once its arguments are checked.
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewAct {
    pub action: PreviewAction,
    pub selector: Option<String>,
    pub text: Option<String>,
    pub dy: f64,
}

/// The three ways an agent may drive a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewAction {
    Click,
    Type,
    Scroll,
}

impl PreviewManager {
    /// A tab a person holds, for crossings that must be theirs.
    pub(crate) fn held_tab(&self, thread_id: &str, id: &str) -> Result<Arc<Tab>> {
        let tab = self.tab(thread_id, id)?;
        if lock(&tab.info).control != "human" {
            return Err(CoreError::Invalid(
                "Take control of this page first.".into(),
            ));
        }
        Ok(tab)
    }

    pub(crate) fn tab(&self, thread_id: &str, id: &str) -> Result<Arc<Tab>> {
        lock(&self.tabs)
            .get(id)
            .filter(|tab| lock(&tab.info).thread_id == thread_id)
            .cloned()
            .ok_or_else(|| CoreError::NotFound("preview".into()))
    }
}

#[cfg(test)]
mod tests;
