//! Parity, consent/disabled invariant, cancellation, shutdown drain, and independent rollback
//! tests for `voice.config.read.v1` and `voice.status.adapter.v1`.

use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;

use orbyn_contracts::{VoiceConfig, VoiceEngineKind, VoiceStatus};

use super::kernel::*;
use crate::app::{Core, CoreConfig};
use crate::error::Result;
use crate::plugins::kernel::{
    AvailabilityState, Call, CallOptions, CancelToken, KernelError, Outcome, QueryHandler,
    RegistryBuilder,
};
use crate::testing::TempDir;

fn open_voice_core(reads: &[&str], integrations: &[&str]) -> (Core, TempDir) {
    let dir = TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_confine_workers = false;
    cfg.kernel_reads = reads.iter().map(|s| (*s).to_owned()).collect();
    cfg.kernel_integrations = integrations.iter().map(|s| (*s).to_owned()).collect();
    (Core::open(cfg).unwrap(), dir)
}

fn json_bytes<T: serde::Serialize>(value: &T) -> Vec<u8> {
    serde_json::to_vec(value).unwrap()
}

#[test]
fn parity_and_default_off_between_legacy_and_opt_in() {
    let dir = TempDir::new();
    let def = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    assert!(!def.kernel_reads.iter().any(|k| k == VOICE_CONFIG_QUERY_KEY));
    assert!(
        !def.kernel_integrations
            .iter()
            .any(|k| k == VOICE_STATUS_ADAPTER_KEY)
    );

    let (legacy, _d1) = open_voice_core(&[], &[]);
    let (opted_in, _d2) = open_voice_core(&[VOICE_CONFIG_QUERY_KEY], &[VOICE_STATUS_ADAPTER_KEY]);
    assert!(!legacy.kernel_read_selected(VOICE_CONFIG_QUERY_KEY));
    assert!(!legacy.kernel_integration_selected(VOICE_STATUS_ADAPTER_KEY));
    assert!(opted_in.kernel_read_selected(VOICE_CONFIG_QUERY_KEY));
    assert!(opted_in.kernel_integration_selected(VOICE_STATUS_ADAPTER_KEY));

    let variants = [
        VoiceConfig::default(),
        VoiceConfig {
            enabled: true,
            engine: VoiceEngineKind::BuiltinSherpa,
            hotkey: "Alt+Shift+V".into(),
            ..VoiceConfig::default()
        },
        VoiceConfig {
            enabled: true,
            engine: VoiceEngineKind::OsNative,
            hotkey: "Ctrl+Alt+V".into(),
            ..VoiceConfig::default()
        },
    ];
    for cfg in variants {
        legacy.set_voice_config(cfg.clone()).unwrap();
        opted_in.set_voice_config(cfg).unwrap();

        let lc = legacy.voice_config().unwrap();
        let oc = opted_in.voice_config().unwrap();
        assert_eq!(json_bytes(&lc), json_bytes(&oc));
        assert_eq!(
            json_bytes(&oc),
            json_bytes(&opted_in.voice_config_original().unwrap())
        );

        let ls = legacy.voice_status().unwrap();
        let os = opted_in.voice_status().unwrap();
        assert_eq!(json_bytes(&ls), json_bytes(&os));
        assert_eq!(
            json_bytes(&os),
            json_bytes(&opted_in.voice_status_original().unwrap())
        );
    }

    assert!(legacy.kernel.observations().is_empty());
    let obs = opted_in.kernel.observations();
    assert_eq!(obs.len(), 9);
    assert!(
        obs.iter()
            .all(|o| o.query_key == VOICE_CONFIG_QUERY_KEY && o.outcome == Outcome::Ok)
    );
}

#[test]
fn disabled_voice_never_reports_ready_or_starts_capture() {
    let (core, _dir) = open_voice_core(&[VOICE_CONFIG_QUERY_KEY], &[VOICE_STATUS_ADAPTER_KEY]);
    for engine in [VoiceEngineKind::BuiltinSherpa, VoiceEngineKind::OsNative] {
        let disabled = VoiceConfig {
            enabled: false,
            engine,
            ..VoiceConfig::default()
        };
        core.set_voice_config(disabled.clone()).unwrap();
        let status = core.voice_status().unwrap();
        assert!(!status.ready);
        assert!(!status.listening);
        assert_eq!(status, core.voice_status_original().unwrap());

        let synthetic = VoiceStatus {
            ready: true,
            engine,
            model_installed: true,
            model_name: Some("test-model".into()),
            listening: false,
            error: None,
        };
        assert!(!project_voice_status(&disabled, synthetic).ready);
    }
}

#[tokio::test]
async fn call_cancel_shutdown_drain_and_independent_rollback() {
    let (mut core, _dir) = open_voice_core(&[VOICE_CONFIG_QUERY_KEY], &[VOICE_STATUS_ADAPTER_KEY]);

    // Direct CallCancel refusal.
    let tok = CancelToken::new();
    tok.cancel();
    let opts = CallOptions {
        cancel: Some(&tok),
        deadline: None,
    };
    let reader = VoiceConfigReader::for_device(&core.store);
    let cancelled = core
        .kernel
        .invoke_with::<VoiceConfigReadQuery>(reader, (), opts);
    assert!(matches!(cancelled, Err(KernelError::Cancelled { .. })));

    // Independent per-key rollback: force_legacy on status adapter keeps config read active.
    core.integration_registry()
        .force_legacy(VOICE_STATUS_ADAPTER_KEY);
    assert!(!core.kernel_integration_selected(VOICE_STATUS_ADAPTER_KEY));
    assert!(core.kernel_read_selected(VOICE_CONFIG_QUERY_KEY));
    let before = core.kernel.observations().len();
    let _ = core.voice_status().unwrap();
    assert_eq!(core.kernel.observations().len(), before + 1);

    // Independent rollback of config read keeps status adapter selectable on a fresh core.
    let (mut c2, _d2) = open_voice_core(&[VOICE_CONFIG_QUERY_KEY], &[VOICE_STATUS_ADAPTER_KEY]);
    c2.config.kernel_reads.clear();
    assert!(!c2.kernel_read_selected(VOICE_CONFIG_QUERY_KEY));
    assert!(c2.kernel_integration_selected(VOICE_STATUS_ADAPTER_KEY));
    let _ = c2.voice_status().unwrap();
    assert!(c2.kernel.observations().is_empty());

    // Blocking handler drains cleanly on Core::shutdown().
    let expected_cfg = core.voice_config_original().unwrap();
    let expected_status = core.voice_status_original().unwrap();
    struct BlockingHandler(Arc<Mutex<mpsc::Sender<()>>>);
    impl QueryHandler<VoiceConfigReadQuery> for BlockingHandler {
        fn read(&self, call: Call<'_, VoiceConfigReadQuery>) -> Result<VoiceConfig> {
            let _ = self.0.lock().unwrap().send(());
            while !call.cancel.is_cancelled() {
                thread::yield_now();
            }
            Err(crate::error::CoreError::Internal("cancelled".into()))
        }
    }
    let (tx, rx) = mpsc::channel();
    let mut b = RegistryBuilder::new();
    let tx_shared = Arc::new(Mutex::new(tx));
    b.register_query::<VoiceConfigReadQuery>(VOICE_CONFIG_PLUGIN, move |_| {
        Ok(Box::new(BlockingHandler(Arc::clone(&tx_shared)))
            as Box<dyn QueryHandler<VoiceConfigReadQuery>>)
    })
    .unwrap();
    core.kernel = b.build().unwrap();
    let core = Arc::new(core);
    let worker_core = Arc::clone(&core);
    let handle = thread::spawn(move || worker_core.voice_config());
    rx.recv_timeout(Duration::from_secs(10)).unwrap();

    core.shutdown().await;
    assert_eq!(handle.join().unwrap().unwrap(), expected_cfg);
    assert!(
        core.kernel
            .observations()
            .iter()
            .all(|o| o.outcome == Outcome::Cancelled)
    );
    assert_eq!(
        core.kernel
            .read_availability::<VoiceConfigReadQuery>()
            .state,
        AvailabilityState::Stopped
    );
    assert!(core.integration_registry().is_shutdown());
    assert!(!core.kernel_integration_selected(VOICE_STATUS_ADAPTER_KEY));
    assert_eq!(core.voice_config().unwrap(), expected_cfg);
    assert_eq!(core.voice_status().unwrap(), expected_status);
}
