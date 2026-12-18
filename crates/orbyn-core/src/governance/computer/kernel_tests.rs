use super::kernel::*;
use super::{Caller, ComputerBackend, ComputerCommand, ComputerGateway, ResolvedAction};
use crate::app::{Core, CoreConfig};
use crate::error::{CoreError, Result};
use crate::governance::approvals::RunScope;
use crate::plugins::kernel::*;
use crate::testing::TempDir;
use async_trait::async_trait;
use orbyn_contracts::*;
use serde_json::{Value, from_str};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
struct CountingBackend(AtomicUsize);
#[async_trait]
impl ComputerBackend for CountingBackend {
    async fn resolve(&self, a: &ComputerAction) -> Result<ResolvedAction> {
        Ok(ResolvedAction {
            kind: ActionKind::Computer,
            target: a.target.clone(),
            summary: a.target.clone(),
            command: ComputerCommand::BrowserText,
        })
    }
    async fn perform(&self, _: &ResolvedAction) -> Result<Value> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(Value::Bool(true))
    }
    fn status(&self) -> ComputerStatus {
        unreachable!()
    }
}
#[tokio::test]
async fn computer_kernel_parity_redaction_consent_cancel_and_shutdown() {
    let dir = TempDir::new();
    let mut cfg = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
    cfg.crew_confine_workers = false;
    cfg.kernel_reads = vec![STATE_QUERY_KEY.into()];
    cfg.kernel_integrations = vec![POLICY_EVAL_ADAPTER_KEY.into()];
    let mut core = Core::open(cfg).unwrap();
    let be = Arc::new(CountingBackend(AtomicUsize::new(0)));
    let gw = ComputerGateway::new(core.store.clone(), core.gate.clone(), be.clone())
        .with_integrations(core.integrations.clone());
    assert!(core.kernel_integration_selected(POLICY_EVAL_ADAPTER_KEY));
    let act: ComputerAction =
        from_str(r#"{"action":"desktop.launch","target":"com.apple.TextEdit","args":{}}"#).unwrap();
    const D: Caller<'static> = Caller::Direct {
        thread_id: "t1",
        actor: "u",
    };
    let denied = |r: Result<_>| matches!(r, Err(CoreError::PolicyDenied(_)));
    let res = be.resolve(&act).await.unwrap();
    let inp = PolicyEvalInput {
        config: ComputerUseConfig::default(),
        app_grant: None,
        browser_enabled: true,
        action: &act,
        resolved: &res,
        resolved_target: None,
    };
    let (err, _) = *evaluate_policy_adapter(&inp, CallCancel::default()).unwrap_err();
    let ref_ok = matches!(err, KernelError::Refused(CoreError::PolicyDenied(_)));
    assert!(ref_ok && !err.may_fall_back() && denied(gw.act(D, act.clone()).await));
    let mut cu = ComputerUseConfig {
        enabled: true,
        mode: ComputerMode::GuideOnly,
        ..Default::default()
    };
    core.set_computer_use_config(cu.clone()).unwrap();
    assert!(denied(gw.act(D, act.clone()).await) && be.0.load(Ordering::SeqCst) == 0);
    cu.mode = ComputerMode::Controlled;
    core.set_computer_use_config(cu).unwrap();
    let r = r#"{"kind":"computer","pattern":"*","effect":"allow","engine":null,"note":null}"#;
    core.store.add_rule(&from_str(r).unwrap(), "t").unwrap();
    let g = r#"{"app_id":"com.apple.TextEdit","bundle_or_aumid":"com.apple.TextEdit","display_name":"TextEdit","decision":"always_allow"}"#;
    core.upsert_computer_grant(from_str(g).unwrap()).unwrap();
    let tok = CancelToken::new();
    tok.cancel();
    let opts = CallOptions {
        cancel: Some(&tok),
        ..Default::default()
    };
    let rd = ComputerStateReader::for_device(&core.store);
    let k = &core.kernel;
    let r = k.invoke_with::<ComputerStateReadQuery>(rd, StateReq::Config, opts);
    let c = CallCancel::from_token(&tok);
    let sc = RunScope {
        run_id: "r1".into(),
        thread_id: "t1".into(),
        project_id: "p1".into(),
        engine: "f".into(),
        family: "f".into(),
        write_scope: None,
        mode: PermissionMode::Supervised,
    };
    let run_err = gw.act_with_cancel(Caller::Run(&sc), act.clone(), c).await;
    assert!(matches!(r, Err(KernelError::Cancelled { .. })) && run_err.is_err());
    assert!(gw.act_with_cancel(D, act.clone(), c).await.is_err());
    let audits = core.store.list_audit(Some("t1"), 20).unwrap();
    assert!(be.0.load(Ordering::SeqCst) == 0 && audits.is_empty());
    assert!(gw.act(D, act.clone()).await.unwrap().ok && be.0.load(Ordering::SeqCst) == 1);
    assert!(core.delete_computer_grant("com.apple.TextEdit").unwrap());
    assert!(denied(gw.act(D, act).await) && be.0.load(Ordering::SeqCst) == 1);
    let sec = "type password=hunter2 token=ghp_1234567890abcdef1234567890abcdef1234";
    core.record_user_audit("u", "computer.act", sec, "t2", Value::Null)
        .unwrap();
    let cfg = core.computer_use_config().unwrap();
    let grants = core.list_computer_grants().unwrap();
    let hist = core.list_computer_history(Some("t2"), 10).unwrap();
    assert!(!hist[0].target.contains("hunter2") && !hist[0].target.contains("ghp_1234567890"));
    let obs = core.kernel.observations();
    assert!(obs.len() == 4 && obs[0].outcome == Outcome::Cancelled);
    assert!(obs[1..].iter().all(|o| {
        o.query_key == STATE_QUERY_KEY && o.outcome == Outcome::Ok && o.scope == ScopeKind::Device
    }));
    core.integration_registry()
        .force_legacy(POLICY_EVAL_ADAPTER_KEY);
    core.config.kernel_reads.clear();
    assert!(!core.kernel_integration_selected(POLICY_EVAL_ADAPTER_KEY));
    assert_eq!(core.computer_use_config().unwrap(), cfg);
    assert_eq!(core.list_computer_grants().unwrap(), grants);
    assert_eq!(core.list_computer_history(Some("t2"), 10).unwrap(), hist);
    assert_eq!(core.kernel.observations().len(), 4);
    let mut fresh = IntegrationRegistry::new(KernelIntegrationSelector::default());
    fresh.register(POLICY_EVAL_INTEGRATION).unwrap();
    core.shutdown().await;
    let k = &core.kernel;
    let st = k.read_availability::<ComputerStateReadQuery>().state;
    assert!(!fresh.is_active(POLICY_EVAL_ADAPTER_KEY) && st == AvailabilityState::Stopped);
    assert!(core.integration_registry().is_shutdown());
}
