//! Desktop streaming voice capture, model inspection, and Tauri IPC bridge.
//!
//! Exposes `voice_status`, `voice_start`, `voice_stop`, and `voice_list_models`
//! to the main application webview and emits `"orbyn://voice-transcript"` events
//! as audio chunks, VAD states, partial transcripts, and final transcripts arrive.

mod worker;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use orbyn_voice::asr::os_native::OsNativeBackend;
use orbyn_voice::asr::sherpa::BuiltinSherpaBackend;
use orbyn_voice::{ModelDirResolver, VoiceEngineKind, VoiceModelManifest};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager, State, WebviewWindow};

use self::worker::{WorkerParams, run_voice_worker};

/// Tauri event emitted for streaming voice VAD updates, partial transcripts, final transcripts, and errors.
pub const EVENT_VOICE_TRANSCRIPT: &str = "orbyn://voice-transcript";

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
    pub active_app_id: Option<String>,
    pub active_window_id: Option<String>,
}

/// Result returned by `voice_start`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DesktopVoiceStartResult {
    pub session_id: String,
    pub listening: bool,
    pub engine: VoiceEngineKind,
}

/// Result returned by `voice_stop`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DesktopVoiceStopResult {
    pub stopped: bool,
    pub session_id: Option<String>,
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
    pub error: Option<String>,
}

pub(super) struct VoiceRuntimeState {
    session_id: Option<String>,
    listening: bool,
    engine: VoiceEngineKind,
    last_error: Option<String>,
    cancel_flag: Option<Arc<AtomicBool>>,
}

impl Default for VoiceRuntimeState {
    fn default() -> Self {
        Self {
            session_id: None,
            listening: false,
            engine: VoiceEngineKind::BuiltinSherpa,
            last_error: None,
            cancel_flag: None,
        }
    }
}

/// Managed Tauri state tracking the active desktop voice session.
pub struct DesktopVoiceState {
    next_session_seq: AtomicU64,
    inner: Arc<Mutex<VoiceRuntimeState>>,
}

impl Default for DesktopVoiceState {
    fn default() -> Self {
        Self {
            next_session_seq: AtomicU64::new(1),
            inner: Arc::new(Mutex::new(VoiceRuntimeState::default())),
        }
    }
}

impl DesktopVoiceState {
    /// Begins a new session, cancelling any previously active session first.
    pub fn begin_session(
        &self,
        engine: VoiceEngineKind,
    ) -> Result<(String, Arc<AtomicBool>), String> {
        let seq = self.next_session_seq.fetch_add(1, Ordering::SeqCst);
        let session_id = format!("voice-desktop-{seq}");
        let cancel_flag = Arc::new(AtomicBool::new(false));

        let mut guard = self.inner.lock().map_err(|_| UNAVAILABLE.to_owned())?;
        if let Some(previous_cancel) = guard.cancel_flag.take() {
            previous_cancel.store(true, Ordering::SeqCst);
        }
        guard.session_id = Some(session_id.clone());
        guard.listening = true;
        guard.engine = engine;
        guard.last_error = None;
        guard.cancel_flag = Some(Arc::clone(&cancel_flag));

        Ok((session_id, cancel_flag))
    }

    /// Requests cancellation of any active session and marks `listening = false`.
    pub fn stop_session(&self) -> Result<DesktopVoiceStopResult, String> {
        let mut guard = self.inner.lock().map_err(|_| UNAVAILABLE.to_owned())?;
        let was_listening = guard.listening;
        let session_id = guard.session_id.clone();
        if let Some(cancel) = guard.cancel_flag.take() {
            cancel.store(true, Ordering::SeqCst);
        }
        guard.listening = false;
        Ok(DesktopVoiceStopResult {
            stopped: was_listening,
            session_id,
        })
    }

    /// Marks the given session as finished if it is still the active session.
    pub(super) fn finish_session(
        inner: &Mutex<VoiceRuntimeState>,
        session_id: &str,
        error: Option<String>,
    ) {
        if let Ok(mut guard) = inner.lock()
            && guard.session_id.as_deref() == Some(session_id)
        {
            guard.listening = false;
            guard.cancel_flag = None;
            if error.is_some() {
                guard.last_error = error;
            }
        }
    }

    /// Computes the current [`DesktopVoiceStatus`] against `resource_dir`.
    pub fn status(&self, resource_dir: Option<&Path>) -> Result<DesktopVoiceStatus, String> {
        let (listening, engine, last_error) = {
            let guard = self.inner.lock().map_err(|_| UNAVAILABLE.to_owned())?;
            (guard.listening, guard.engine, guard.last_error.clone())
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

        let (ready, probe_error) = match engine {
            VoiceEngineKind::BuiltinSherpa => {
                match BuiltinSherpaBackend::new(
                    resolver.clone(),
                    resource_dir.map(Path::to_path_buf),
                ) {
                    Ok(backend) => {
                        let err = backend.availability_error("en-US");
                        (err.is_none(), err)
                    }
                    Err(err) => (false, Some(err.to_string())),
                }
            }
            VoiceEngineKind::OsNative => {
                let err = OsNativeBackend::new().availability_error();
                (err.is_none(), err)
            }
            VoiceEngineKind::Fake => (false, None),
        };

        let unavailable = desktop_stream_error(engine);
        Ok(DesktopVoiceStatus {
            ready: ready && unavailable.is_none(),
            listening,
            model_installed,
            model_dir_checked,
            engine,
            error: last_error
                .or_else(|| unavailable.map(str::to_owned))
                .or(probe_error),
        })
    }
}

/// Stops any active voice session cleanly on `RunEvent::Exit`.
pub fn shutdown(app: &AppHandle) {
    if let Some(voice) = app.try_state::<DesktopVoiceState>() {
        let _ = voice.stop_session();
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

fn runtime_availability_error(
    engine: VoiceEngineKind,
    locale: &str,
    explicit_model_dir: Option<PathBuf>,
    resource_dir: Option<&Path>,
) -> Option<String> {
    if let Some(reason) = desktop_stream_error(engine) {
        return Some(reason.to_owned());
    }
    match engine {
        VoiceEngineKind::BuiltinSherpa => {
            let resolver = build_resolver(explicit_model_dir, resource_dir);
            match BuiltinSherpaBackend::new(resolver, resource_dir.map(Path::to_path_buf)) {
                Ok(backend) => backend.availability_error(locale),
                Err(err) => Some(err.to_string()),
            }
        }
        VoiceEngineKind::OsNative => OsNativeBackend::new().availability_error(),
        VoiceEngineKind::Fake => Some("The test recognizer cannot capture live speech.".to_owned()),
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
    let options = options.unwrap_or_default();
    let engine = options.engine.unwrap_or(VoiceEngineKind::BuiltinSherpa);
    let locale = options
        .locale
        .filter(|value| !value.trim().is_empty())
        .unwrap_or_else(|| "en-US".to_owned());
    let explicit_model_dir = options
        .model_dir
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from);
    let resource_dir = app.path().resource_dir().ok();

    if let Some(reason) = runtime_availability_error(
        engine,
        &locale,
        explicit_model_dir.clone(),
        resource_dir.as_deref(),
    ) {
        return Err(reason);
    }
    let (session_id, cancel_flag) = state.begin_session(engine)?;
    let inner = Arc::clone(&state.inner);
    let worker_session_id = session_id.clone();

    if let Err(err) = std::thread::Builder::new()
        .name("orbyn-voice-session".to_owned())
        .spawn(move || {
            run_voice_worker(WorkerParams {
                app,
                inner,
                session_id: worker_session_id,
                cancel_flag,
                engine_kind: engine,
                locale,
                explicit_model_dir,
                resource_dir,
                active_app_id: options.active_app_id,
                active_window_id: options.active_window_id,
            });
        })
    {
        DesktopVoiceState::finish_session(&state.inner, &session_id, Some(err.to_string()));
        return Err(format!("Failed to start voice session thread: {err}"));
    }

    Ok(DesktopVoiceStartResult {
        session_id,
        listening: true,
        engine,
    })
}

#[tauri::command]
pub fn voice_stop(
    window: WebviewWindow,
    state: State<'_, DesktopVoiceState>,
) -> Result<DesktopVoiceStopResult, String> {
    require_caller(&window)?;
    state.stop_session()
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
mod tests {
    use super::*;

    #[test]
    fn fake_recognizer_is_never_ready_for_desktop_capture() {
        assert!(desktop_stream_error(VoiceEngineKind::Fake).is_some());
    }

    #[test]
    fn desktop_voice_state_start_stop_and_cancel_are_idempotent() {
        let state = DesktopVoiceState::default();

        // Stopping when idle is idempotent and reports stopped = false.
        let idle_stop = state.stop_session().expect("idle stop");
        assert!(!idle_stop.stopped);
        assert_eq!(idle_stop.session_id, None);

        // Starting a session sets listening = true and creates a cancel flag.
        let (session_1, cancel_1) = state
            .begin_session(VoiceEngineKind::BuiltinSherpa)
            .expect("begin session 1");
        assert!(!cancel_1.load(Ordering::SeqCst));
        let status_1 = state.status(None).expect("status while listening");
        assert!(status_1.listening);
        assert_eq!(status_1.engine, VoiceEngineKind::BuiltinSherpa);

        // Starting a second session cancels the first session cleanly.
        let (session_2, cancel_2) = state
            .begin_session(VoiceEngineKind::OsNative)
            .expect("begin session 2");
        assert_ne!(session_1, session_2);
        assert!(cancel_1.load(Ordering::SeqCst));
        assert!(!cancel_2.load(Ordering::SeqCst));

        // Stopping cancels the active session and flips listening = false.
        let stop_1 = state.stop_session().expect("stop active session");
        assert!(stop_1.stopped);
        assert_eq!(stop_1.session_id.as_deref(), Some(session_2.as_str()));
        assert!(cancel_2.load(Ordering::SeqCst));

        // A second stop is idempotent and reports stopped = false.
        let stop_2 = state.stop_session().expect("second stop");
        assert!(!stop_2.stopped);
        assert_eq!(stop_2.session_id.as_deref(), Some(session_2.as_str()));

        let status_after = state.status(None).expect("status after stop");
        assert!(!status_after.listening);
    }

    #[test]
    fn embedded_manifest_lists_expected_model_packs() {
        let packs = list_model_packs(None).expect("list embedded model packs");
        assert_eq!(packs.len(), 3);

        let vad = packs
            .iter()
            .find(|pack| pack.id == "silero-vad-v5")
            .expect("silero-vad-v5 pack");
        assert!(vad.required);
        assert!(vad.approx_bytes > 0);
        assert!(!vad.description.is_empty());

        let sherpa_en = packs
            .iter()
            .find(|pack| pack.id == "sherpa-zipformer-en-int8")
            .expect("sherpa-zipformer-en-int8 pack");
        assert!(sherpa_en.required);
        assert!(sherpa_en.approx_bytes > 0);

        let bilingual = packs
            .iter()
            .find(|pack| pack.id == "sherpa-zipformer-bilingual-zh-en-int8")
            .expect("sherpa-zipformer-bilingual-zh-en-int8 pack");
        assert!(!bilingual.required);
        assert!(bilingual.approx_bytes > 0);
    }
}
