//! Unit tests for Streaming Voice runtime lifecycle, decoupling, and transcript routing.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    ComputerUseConfig, CreateThread, EngineCapabilities, EngineTier, PermissionMode,
    PluginToggleRequest, VoiceConfig, VoiceEngineKind, WorkspaceSetup,
};
use orbyn_voice::asr::FakeAsrBackend;
use orbyn_voice::audio::FakeAudioSource;
use orbyn_voice::vad::EnergyVad;
use orbyn_voice::{ActiveWindowContext, FinalTranscript, VoiceEngineKind as PipelineEngineKind};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::*;
use crate::agents::driver::{
    EngineDescriptor, EngineDriver, EngineEvent, EngineOutcome, EngineProbe, RunHandle, RunSpec,
};
use crate::app::{Core, CoreConfig};
use crate::error::CoreError;
use crate::testing::{TempDir, poll_until};

#[test]
fn unavailable_live_recognizers_never_start_capture() {
    let dir = TempDir::new();
    let service = VoiceService::new(dir.path());
    let sherpa_cfg = VoiceConfig {
        enabled: true,
        engine: VoiceEngineKind::BuiltinSherpa,
        ..VoiceConfig::default()
    };
    let sherpa_status = service.status(&sherpa_cfg);
    assert!(!sherpa_status.ready && !sherpa_status.model_installed);
    let reason = sherpa_status.error.expect("expected missing-model error");
    assert!(reason.contains("missing required files"));
    assert!(!reason.contains("unavailable in this build"));
    let start = service.start(&sherpa_cfg, VoiceStartRequest::default(), None);
    assert!(matches!(start, Err(CoreError::Invalid(m)) if m == reason));
    assert!(!service.status(&sherpa_cfg).listening);

    let os_cfg = VoiceConfig {
        engine: VoiceEngineKind::OsNative,
        ..sherpa_cfg
    };
    let os_status = service.status(&os_cfg);
    #[cfg(not(target_os = "macos"))]
    {
        assert!(!os_status.ready && !os_status.model_installed);
        let reason = os_status.error.expect("expected native recognizer error");
        #[cfg(windows)]
        let expected = "Windows SpeechRecognizer WinRT bridge is not yet enabled in this build";
        #[cfg(not(windows))]
        let expected = "not supported on this platform";
        assert!(reason.contains(expected));
        let start = service.start(&os_cfg, VoiceStartRequest::default(), None);
        assert!(matches!(start, Err(CoreError::Invalid(m)) if m == reason));
        assert!(!service.status(&os_cfg).listening);
    }
    #[cfg(target_os = "macos")]
    assert_eq!(os_status.ready, os_status.error.is_none());

    let disabled = service.status(&VoiceConfig::default());
    assert!(!disabled.ready);
    assert!(disabled.error.unwrap().contains("missing required files"));
}

#[test]
fn persisted_invalid_hotkey_does_not_block_plugin_toggle() {
    let dir = TempDir::new();
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    let core = Core::open(config).unwrap();
    core.store
        .save_voice_config(&VoiceConfig {
            enabled: false,
            hotkey: "Space".into(),
            ..VoiceConfig::default()
        })
        .unwrap();

    let toggled = core
        .toggle_plugin(
            "streaming_voice",
            PluginToggleRequest {
                enabled: true,
                config: None,
            },
        )
        .unwrap();
    assert!(toggled.enabled);
    assert_eq!(
        core.voice_config().unwrap().hotkey,
        VoiceConfig::default().hotkey
    );
}

struct CapturingDriver {
    prompts: Arc<Mutex<Vec<String>>>,
}

#[async_trait]
impl EngineDriver for CapturingDriver {
    fn descriptor(&self) -> EngineDescriptor {
        EngineDescriptor {
            id: "voice-test".into(),
            name: "VoiceTest".into(),
            tier: EngineTier::Terminal,
            capabilities: EngineCapabilities {
                streaming: true,
                approvals: true,
                resume: true,
                mcp: false,
                sandbox: false,
                managed: true,
                skill_delivery: Vec::new(),
                permission_modes: PermissionMode::ALL.to_vec(),
                ..Default::default()
            },
        }
    }

    async fn probe(&self) -> EngineProbe {
        EngineProbe {
            path: Some("/bin/echo".into()),
            version: Some("1.0.0".into()),
            ..EngineProbe::default()
        }
    }

    async fn start_run(
        &self,
        spec: RunSpec,
        events: mpsc::Sender<EngineEvent>,
    ) -> crate::error::Result<RunHandle> {
        self.prompts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(spec.prompt);
        let cancel = CancellationToken::new();
        let task = tokio::spawn(async move {
            // An ordinary turn ending without a reply is correctly recorded as failed.
            let reply = orbyn_contracts::AgUiEvent::TextMessageContent {
                message_id: format!("reply-{}", spec.run_id),
                delta: "Done.".into(),
            };
            events.send(reply.into()).await.unwrap();
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        });
        Ok(RunHandle {
            cancel,
            task,
            input: None,
            control: None,
        })
    }
}

async fn core_with_thread(prompts: Arc<Mutex<Vec<String>>>) -> (TempDir, Arc<Core>, String) {
    let dir = TempDir::new();
    let root = crate::testing::library(&dir.path().join("library"));
    let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.update_timeout = Duration::from_secs(30);
    let core = Arc::new(Core::open(config).unwrap());
    core.engines.register(Arc::new(CapturingDriver { prompts }));
    core.workspace
        .setup(WorkspaceSetup {
            url: None,
            adopt_path: Some(root.to_string_lossy().into_owned()),
        })
        .await
        .unwrap();
    let project = core.new_project("voice-proj", false, None).await.unwrap();
    core.store.trust_project(&project.id, "t").unwrap();
    let thread = core
        .create_thread(CreateThread {
            project_id: Some(project.id),
            engine: "voice-test".into(),
            model: None,
            title: None,
            worktree: None,
            skill_profile: None,
            base_branch: None,
            effort: None,
            options: BTreeMap::new(),
            branch_name_seed: None,
        })
        .await
        .unwrap();
    (dir, core, thread.id)
}

#[tokio::test]
async fn voice_service_streams_partials_audio_level_and_final_with_fakes() {
    let dir = TempDir::new();
    let service = VoiceService::new(&dir.path().join("data"));
    let mut rx = service.subscribe();

    let cfg = VoiceConfig {
        enabled: true,
        ..VoiceConfig::default()
    };
    let audio = Box::new(FakeAudioSource::speech_with_silence(160, 480, 640));
    let engine = Box::new(FakeAsrBackend::with_transcript(
        "summarize open pull requests",
    ));
    let vad = Box::new(EnergyVad::new(0.05, 320));

    let started = service
        .start_with_runtime(
            &cfg,
            VoiceStartRequest {
                locale: Some("en-US".into()),
                thread_id: None,
                active_app_id: Some("com.apple.Terminal".into()),
                active_window_id: Some("win-7".into()),
                app_name: Some("Terminal".into()),
                window_title: Some("orbyn".into()),
                ..VoiceStartRequest::default()
            },
            audio,
            engine,
            vad,
            None,
        )
        .expect("start_with_runtime");

    assert!(started.listening);
    assert_eq!(started.engine, VoiceEngineKind::BuiltinSherpa);
    assert!(started.error.is_none());

    let mut events = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            break;
        }
        match tokio::time::timeout(remaining, rx.recv()).await {
            Ok(Ok(ev)) => {
                let is_final = ev.is_final;
                events.push(ev);
                if is_final {
                    break;
                }
            }
            _ => break,
        }
    }

    assert!(
        events.iter().any(|e| e.audio_level > 0.0 && e.vad_active),
        "expected non-zero audio_level with vad_active in {events:?}"
    );
    assert!(
        events.iter().any(|e| !e.is_final && !e.text.is_empty()),
        "expected partial transcript event in {events:?}"
    );
    let final_ev = events
        .iter()
        .find(|e| e.is_final)
        .expect("expected final transcript event");
    assert_eq!(final_ev.session_id, started.session_id);
    assert_eq!(final_ev.text, "summarize open pull requests");
    assert_eq!(
        final_ev.active_app_id.as_deref(),
        Some("com.apple.Terminal")
    );
    assert_eq!(final_ev.active_window_id.as_deref(), Some("win-7"));
    assert!(final_ev.error.is_none());

    let stopped = service.stop();
    assert_eq!(
        stopped.last_transcript.as_deref(),
        Some("summarize open pull requests")
    );
    assert!(!service.status(&cfg).listening);
}

#[tokio::test]
async fn voice_service_rejects_when_disabled_and_stays_decoupled_from_computer_use() {
    let dir = TempDir::new();
    let mut core_cfg = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    core_cfg.engines.lookup_latest = false;
    let core = Core::open(core_cfg).unwrap();

    // Explicitly disable Computer Use.
    core.set_computer_use_config(ComputerUseConfig {
        enabled: false,
        ..ComputerUseConfig::default()
    })
    .unwrap();
    assert!(!core.computer_use_config().unwrap().enabled);

    // Voice disabled -> rejected with Invalid error.
    let disabled_cfg = VoiceConfig {
        enabled: false,
        ..VoiceConfig::default()
    };
    let err = core
        .voice
        .start_with_runtime(
            &disabled_cfg,
            VoiceStartRequest::default(),
            Box::new(FakeAudioSource::speech_with_silence(160, 320, 320)),
            Box::new(FakeAsrBackend::with_transcript("blocked")),
            Box::new(EnergyVad::new(0.05, 320)),
            None,
        )
        .unwrap_err();
    assert!(matches!(err, CoreError::Invalid(_)));

    // Voice enabled while Computer Use is disabled -> succeeds cleanly.
    let default_cfg = core.voice_config().unwrap();
    assert!(!default_cfg.enabled);
    let enabled_cfg = core
        .set_voice_config(VoiceConfig {
            enabled: true,
            ..default_cfg
        })
        .unwrap();
    assert!(enabled_cfg.enabled);
    let started = core
        .voice
        .start_with_runtime(
            &enabled_cfg,
            VoiceStartRequest::default(),
            Box::new(FakeAudioSource::speech_with_silence(160, 320, 320)),
            Box::new(FakeAsrBackend::with_transcript("still works")),
            Box::new(EnergyVad::new(0.05, 320)),
            None,
        )
        .expect("voice must start even when computer_use is disabled");
    assert!(started.listening);
    let stop_resp = core.stop_voice();
    assert!(stop_resp.stopped);
    assert!(!core.computer_use_config().unwrap().enabled);
}

async fn expect_completed(core: &Core, run: &Run, deadline: tokio::time::Instant) {
    assert!(!run.id.is_empty());
    let mut events = core.subscribe_thread_events(&run.thread_id);
    let state = || core.store.run(&run.id).unwrap().state;
    while !state().is_terminal() {
        tokio::time::timeout_at(deadline, events.changed())
            .await
            .unwrap_or_else(|_| panic!("run {} stalled in {:?}", run.id, state()))
            .expect("thread events closed");
    }
    assert_eq!(state(), orbyn_contracts::RunState::Completed);
    // The manager releases its active slot after publishing the terminal event.
    let left = deadline.saturating_duration_since(tokio::time::Instant::now());
    poll_until(left, || (core.runs.active_count() == 0).then_some(()))
        .await
        .unwrap_or_else(|| panic!("run {} did not release its slot", run.id));
}

#[tokio::test]
async fn route_voice_transcript_admits_turns_with_and_without_active_window() {
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let (_dir, core, thread_id) = core_with_thread(Arc::clone(&prompts)).await;

    core.set_voice_config(VoiceConfig {
        enabled: true,
        ..VoiceConfig::default()
    })
    .unwrap();

    // Computer Use remains off throughout.
    assert!(!core.computer_use_config().unwrap().enabled);

    let transcript = |id: &str, text: &str, duration_ms| FinalTranscript {
        session_id: id.into(),
        text: text.into(),
        duration_ms,
        engine: PipelineEngineKind::Fake,
        locale: "en-US".into(),
    };
    let blank = transcript("vs-blank", "   ", 160);
    assert!(
        core.route_voice_transcript(&thread_id, &blank, None)
            .await
            .unwrap()
            .is_none()
    );

    // Both real checkpoint cycles share a single hang guard.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(90);
    let plain = transcript("vs-1", "  check CI status  ", 480);
    let run1 = core
        .route_voice_transcript(&thread_id, &plain, None)
        .await
        .unwrap()
        .expect("run admitted");
    expect_completed(&core, &run1, deadline).await;

    let with_ctx = transcript("vs-2", "explain this error", 640);
    let ctx = ActiveWindowContext {
        active_app_id: "com.apple.Terminal".into(),
        active_window_id: Some("win-99".into()),
        app_name: Some("Terminal".into()),
        window_title: Some("cargo test".into()),
    };
    let run2 = core
        .route_voice_transcript(&thread_id, &with_ctx, Some(ctx))
        .await
        .unwrap()
        .expect("run admitted with context");
    assert_ne!(run1.id, run2.id);
    expect_completed(&core, &run2, deadline).await;

    let seen = prompts
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    assert_eq!(seen.len(), 2);
    assert!(
        seen[0].ends_with("check CI status"),
        "expected clean transcript in prompt: {}",
        seen[0]
    );
    assert!(
        !seen[0].contains("[Active window:"),
        "unexpected active window header in plain prompt: {}",
        seen[0]
    );
    assert!(seen[1].contains("Terminal (com.apple.Terminal)"));
    assert!(seen[1].contains("window=\"cargo test\""));
    assert!(seen[1].ends_with("\n\nexplain this error"));
    assert!(!seen[1].contains("computer_"));
}

struct ContinuousSilentAudio {
    stopped: Arc<AtomicBool>,
    stop_tx: std::sync::mpsc::Sender<()>,
    stop_rx: std::sync::mpsc::Receiver<()>,
}

impl ContinuousSilentAudio {
    fn new(stopped: Arc<AtomicBool>) -> Self {
        let (stop_tx, stop_rx) = std::sync::mpsc::channel();
        Self {
            stopped,
            stop_tx,
            stop_rx,
        }
    }
}

impl AudioSource for ContinuousSilentAudio {
    fn sample_rate_hz(&self) -> u32 {
        orbyn_voice::TARGET_SAMPLE_RATE_HZ
    }

    fn read_chunk(
        &mut self,
        max_samples: usize,
    ) -> orbyn_voice::VoiceResult<Option<orbyn_voice::AudioFrame>> {
        if self.stopped.load(Ordering::SeqCst) {
            return Ok(None);
        }
        match self.stop_rx.recv_timeout(Duration::from_millis(5)) {
            Ok(()) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Ok(None),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
        Ok(Some(orbyn_voice::AudioFrame {
            samples: vec![0.0; max_samples.max(160)],
            sample_rate_hz: orbyn_voice::TARGET_SAMPLE_RATE_HZ,
            timestamp_ms: 0,
        }))
    }

    fn stop(&mut self) {
        self.stopped.store(true, Ordering::SeqCst);
        let _ = self.stop_tx.send(());
    }
}

#[tokio::test]
async fn disabling_streaming_voice_stops_active_capture_via_toggle_and_set_config() {
    let dir = TempDir::new();
    let mut core_cfg = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    core_cfg.engines.lookup_latest = false;
    let core = Core::open(core_cfg).unwrap();

    let enabled_cfg = core
        .set_voice_config(VoiceConfig {
            enabled: true,
            ..VoiceConfig::default()
        })
        .unwrap();

    // 1. Disabling via toggle_plugin("streaming_voice", enabled: false) stops live capture.
    let audio_stopped_toggle = Arc::new(AtomicBool::new(false));
    core.voice
        .start_with_runtime(
            &enabled_cfg,
            VoiceStartRequest::default(),
            Box::new(ContinuousSilentAudio::new(Arc::clone(
                &audio_stopped_toggle,
            ))),
            Box::new(FakeAsrBackend::with_transcript("ignored")),
            Box::new(EnergyVad::new(0.05, 320)),
            None,
        )
        .expect("start voice before toggle disable");
    assert!(core.voice_status().unwrap().listening);

    let toggled = core
        .toggle_plugin(
            "streaming_voice",
            PluginToggleRequest {
                enabled: false,
                config: None,
            },
        )
        .unwrap();
    assert!(!toggled.enabled);
    assert!(!core.voice_status().unwrap().listening);
    assert!(!core.stop_voice().stopped);
    tokio::time::timeout(Duration::from_secs(2), async {
        while !audio_stopped_toggle.load(Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("toggle_plugin(false) must cancel and stop active audio source");

    // 2. Disabling via set_voice_config(enabled: false) also stops live capture.
    let enabled_cfg = core
        .set_voice_config(VoiceConfig {
            enabled: true,
            ..VoiceConfig::default()
        })
        .unwrap();
    let audio_stopped_cfg = Arc::new(AtomicBool::new(false));
    core.voice
        .start_with_runtime(
            &enabled_cfg,
            VoiceStartRequest::default(),
            Box::new(ContinuousSilentAudio::new(Arc::clone(&audio_stopped_cfg))),
            Box::new(FakeAsrBackend::with_transcript("ignored")),
            Box::new(EnergyVad::new(0.05, 320)),
            None,
        )
        .expect("start voice before set_voice_config disable");
    assert!(core.voice_status().unwrap().listening);

    let saved = core
        .set_voice_config(VoiceConfig {
            enabled: false,
            ..enabled_cfg
        })
        .unwrap();
    assert!(!saved.enabled);
    assert!(!core.voice_status().unwrap().listening);
    assert!(!core.stop_voice().stopped);
    tokio::time::timeout(Duration::from_secs(2), async {
        while !audio_stopped_cfg.load(Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("set_voice_config(enabled: false) must cancel and stop active audio source");
}

#[tokio::test]
async fn route_voice_transcript_refuses_when_streaming_voice_is_disabled() {
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let (_dir, core, thread_id) = core_with_thread(Arc::clone(&prompts)).await;

    assert!(!core.voice_config().unwrap().enabled);

    let transcript = FinalTranscript {
        session_id: "vs-disabled".into(),
        text: "run tests now".into(),
        duration_ms: 480,
        engine: PipelineEngineKind::Fake,
        locale: "en-US".into(),
    };
    let err = core
        .route_voice_transcript(&thread_id, &transcript, None)
        .await
        .unwrap_err();
    assert!(matches!(err, CoreError::Invalid(_)));
    assert!(
        prompts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_empty()
    );
}
