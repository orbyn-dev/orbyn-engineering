//! Desktop streaming voice capture, model inspection, global hotkey, and Tauri IPC bridge.
//!
//! Exposes `voice_status`, `voice_start`, `voice_stop`, `voice_cancel`,
//! `voice_configure_hotkey`, and `voice_list_models` to the main application webview,
//! emitting `"orbyn://voice-transcript"` and `"orbyn://voice-hotkey"` events.

mod active_window;
mod hotkey;
mod worker;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use orbyn_voice::{ModelDirResolver, VoiceEngineKind, VoiceModelManifest, resolve_voice_engine};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State, WebviewWindow};
use tauri_plugin_global_shortcut::Shortcut;

pub use self::hotkey::DesktopVoiceHotkeyResult;
use self::worker::{WorkerParams, run_voice_worker};
use crate::desktop_coord::{AudioArbiter, AudioLease, AudioOwner};

const GRACEFUL_STOP_TIMEOUT: Duration = Duration::from_millis(3500);

/// Tauri event emitted for streaming voice VAD updates, partial transcripts, final transcripts, and errors.
pub const EVENT_VOICE_TRANSCRIPT: &str = "orbyn://voice-transcript";

/// Tauri event emitted when the global voice hotkey is pressed, released, or toggled.
pub const EVENT_VOICE_HOTKEY: &str = "orbyn://voice-hotkey";

const FORBIDDEN: &str = "forbidden";
const UNAVAILABLE: &str = "unavailable";

/// Snapshot returned by `voice_status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DesktopVoiceStatus {
    pub ready: bool,
    pub listening: bool,
    pub model_installed: bool,
    pub model_dir_checked: Vec<String>,
    pub engine: VoiceEngineKind,
    pub error: Option<String>,
}

/// Optional parameters accepted by `voice_start`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct DesktopVoiceStartOptions {
    pub engine: Option<VoiceEngineKind>,
    pub locale: Option<String>,
    pub model_dir: Option<String>,
    pub continuous: Option<bool>,
    pub include_active_window: Option<bool>,
    pub active_app_id: Option<String>,
    pub active_window_id: Option<String>,
    pub app_name: Option<String>,
    pub window_title: Option<String>,
    #[serde(default)]
    pub manual_stop: bool,
    #[serde(default)]
    pub turn_end_silence_ms: Option<u32>,
}

/// Result returned by `voice_start`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DesktopVoiceStartResult {
    pub session_id: String,
    pub listening: bool,
    pub engine: VoiceEngineKind,
}

/// Result returned by `voice_stop` and `voice_cancel`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DesktopVoiceStopResult {
    pub stopped: bool,
    pub session_id: Option<String>,
    pub last_transcript: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub routed_prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub utterance_seq: Option<u64>,
}

/// Model pack descriptor returned by `voice_list_models`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DesktopVoiceModelPack {
    pub id: String,
    pub name: String,
    pub description: String,
    pub required: bool,
    pub installed: bool,
    pub approx_bytes: u64,
}

/// Payload emitted on [`EVENT_VOICE_TRANSCRIPT`].
#[derive(Debug, Clone, Serialize)]
pub struct DesktopVoiceTranscriptEvent {
    pub session_id: String,
    pub text: String,
    pub is_final: bool,
    pub vad_active: bool,
    pub audio_level: f32,
    pub active_app_id: Option<String>,
    pub active_window_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub routed_prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub utterance_seq: Option<u64>,
    pub error: Option<String>,
}

pub(super) struct VoiceRuntimeState {
    session_id: Option<String>,
    listening: bool,
    configured_engine: VoiceEngineKind,
    active_engine: VoiceEngineKind,
    last_transcript: Option<String>,
    last_routed_prompt: Option<String>,
    last_utterance_seq: Option<u64>,
    last_error: Option<String>,
    finish_flag: Option<Arc<AtomicBool>>,
    cancel_flag: Option<Arc<AtomicBool>>,
    done_signal: Option<Arc<(Mutex<bool>, Condvar)>>,
    audio_lease: Option<AudioLease>,
    hotkey_shortcut: Option<Shortcut>,
    hotkey_push_to_talk: bool,
}

impl Default for VoiceRuntimeState {
    fn default() -> Self {
        Self {
            session_id: None,
            listening: false,
            configured_engine: VoiceEngineKind::BuiltinSherpa,
            active_engine: VoiceEngineKind::BuiltinSherpa,
            last_transcript: None,
            last_routed_prompt: None,
            last_utterance_seq: None,
            last_error: None,
            finish_flag: None,
            cancel_flag: None,
            done_signal: None,
            audio_lease: None,
            hotkey_shortcut: None,
            hotkey_push_to_talk: false,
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
}

impl Default for DesktopVoiceState {
    fn default() -> Self {
        Self {
            next_session_seq: AtomicU64::new(1),
            inner: Arc::new(Mutex::new(VoiceRuntimeState::default())),
            hotkey_apply_lock: Mutex::new(()),
        }
    }
}

impl DesktopVoiceState {
    /// Begins a new session, cancelling any previously active session first.
    /// Keeps `configured_engine` intact when a fallback engine is active.
    pub fn begin_session(
        &self,
        configured_engine: VoiceEngineKind,
        active_engine: VoiceEngineKind,
        arb: Option<&AudioArbiter>,
    ) -> Result<(String, Arc<AtomicBool>, Arc<AtomicBool>), String> {
        let seq = self.next_session_seq.fetch_add(1, Ordering::SeqCst);
        let session_id = format!("voice-desktop-{seq}");
        let finish_flag = Arc::new(AtomicBool::new(false));
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let done_signal = Arc::new((Mutex::new(false), Condvar::new()));
        let mut guard = self.inner.lock().map_err(|_| UNAVAILABLE.to_owned())?;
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
        guard.listening = true;
        guard.configured_engine = configured_engine;
        guard.active_engine = active_engine;
        guard.last_transcript = None;
        guard.last_routed_prompt = None;
        guard.last_utterance_seq = None;
        guard.last_error = None;
        Ok((session_id, finish_flag, cancel_flag))
    }

    /// Requests graceful finalization of any active session (`stream.finish()` -> final transcript),
    /// optionally waiting up to `timeout` for the worker to flush `Final`.
    pub fn stop_session_wait(&self, timeout: Duration) -> Result<DesktopVoiceStopResult, String> {
        let (was_listening, session_id, done_signal) = {
            let mut guard = self.inner.lock().map_err(|_| UNAVAILABLE.to_owned())?;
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
        self.stop_session_wait(Duration::ZERO)
    }

    /// Aborts any active session without emitting a final transcript.
    pub fn cancel_session(
        &self,
        a: Option<&AudioArbiter>,
    ) -> Result<DesktopVoiceStopResult, String> {
        let mut guard = self.inner.lock().map_err(|_| UNAVAILABLE.to_owned())?;
        let was_listening = guard.listening;
        let session_id = guard.session_id.clone();
        guard.finish_flag = None;
        if let Some(cancel) = guard.cancel_flag.take() {
            cancel.store(true, Ordering::SeqCst);
        }
        if let Some(done) = guard.done_signal.take() {
            wake_done_signal(&done);
        }
        if let (Some(arb), Some(lease)) = (a, guard.audio_lease.take()) {
            arb.release_lease(&lease);
        }
        guard.listening = false;
        Ok(DesktopVoiceStopResult {
            stopped: was_listening,
            session_id,
            last_transcript: None,
            routed_prompt: None,
            utterance_seq: None,
        })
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
        {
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

    fn unregister_hotkey(&self, app: &AppHandle) {
        hotkey::unregister_hotkey(&self.inner, &self.hotkey_apply_lock, app);
    }
}

/// Stops any active voice session and unregisters the voice hotkey cleanly on `RunEvent::Exit`.
pub fn shutdown(app: &AppHandle) {
    if let Some(voice) = app.try_state::<DesktopVoiceState>() {
        let _ = voice.cancel_session(app.try_state::<AudioArbiter>().as_deref());
        voice.unregister_hotkey(app);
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

fn require_caller(window: &WebviewWindow) -> Result<(), String> {
    crate::presence::require_caller(window).map_err(|_| FORBIDDEN.to_owned())
}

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
pub fn voice_start(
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
    let resolver = build_resolver(explicit_model_dir.clone(), resource_dir.as_deref());
    let resolution = resolve_voice_engine(
        requested_engine,
        &locale,
        &resolver,
        resource_dir.as_deref(),
    );
    if let Some(reason) = desktop_stream_error(resolution.engine) {
        return Err(reason.to_owned());
    }
    if !resolution.ready {
        return Err(resolution
            .error
            .unwrap_or_else(|| "No speech recognition engine is ready.".to_owned()));
    }
    let engine = resolution.engine;
    let worker_app = app.clone();
    let arbiter = app.try_state::<AudioArbiter>();
    let arb = arbiter.as_deref();
    let (session_id, finish_flag, cancel_flag) =
        state.begin_session(requested_engine, engine, arb)?;
    let inner = Arc::clone(&state.inner);
    let worker_session_id = session_id.clone();
    if let Err(err) = std::thread::Builder::new()
        .name("orbyn-voice-session".to_owned())
        .spawn(move || {
            run_voice_worker(WorkerParams {
                app: worker_app,
                inner,
                session_id: worker_session_id,
                finish_flag,
                cancel_flag,
                engine_kind: engine,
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
        app.state::<DesktopVoiceState>()
            .stop_session_wait(GRACEFUL_STOP_TIMEOUT)
    })
    .await
    .map_err(|err| err.to_string())?
}

#[tauri::command]
pub fn voice_cancel(
    window: WebviewWindow,
    app: AppHandle,
    state: State<'_, DesktopVoiceState>,
) -> Result<DesktopVoiceStopResult, String> {
    require_caller(&window)?;
    state.cancel_session(app.try_state::<AudioArbiter>().as_deref())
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

#[cfg(test)]
mod tests;
