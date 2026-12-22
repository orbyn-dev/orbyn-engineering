use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use orbyn_contracts::{
    ActionKind, AppConsentDecision, ComputerAction, ComputerMode, ComputerStatus,
    ComputerUseConfig, CreatePolicyRule, PolicyEffect, UpsertAppConsentGrantRequest,
};
use serde_json::{Value, json};

use super::policy::{
    checked_app_id, extract_app_id, is_guide_only_action, redact_args, redact_target,
};
use super::{
    Caller, ComputerBackend, ComputerCommand, ComputerConfig, ComputerGateway, LocalBackend,
    ResolvedAction,
};
use crate::error::{CoreError, Result};
use crate::governance::approvals::{ApprovalGate, RunScope};
use crate::store::{Admission, NewProject, NewThread, Store};
use crate::testing::TempDir;

struct SpyBackend {
    calls: AtomicUsize,
}

#[async_trait]
impl ComputerBackend for SpyBackend {
    async fn resolve(&self, action: &ComputerAction) -> Result<ResolvedAction> {
        let kind = if action.action.starts_with("browser.") {
            ActionKind::Browser
        } else {
            ActionKind::Computer
        };
        let suffix = action
            .action
            .strip_prefix("desktop.")
            .unwrap_or(&action.action);
        let target = format!("{suffix} {}", action.target).trim().to_owned();
        Ok(ResolvedAction {
            kind,
            target: target.clone(),
            summary: format!("Spy: {target}"),
            command: ComputerCommand::Desktop {
                command: suffix.to_owned(),
                args: Vec::new(),
            },
        })
    }

    async fn perform(&self, _: &ResolvedAction) -> Result<Value> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(json!("ok"))
    }

    fn status(&self) -> ComputerStatus {
        unreachable!("not used")
    }
}

struct Harness {
    store: Arc<Store>,
    backend: Arc<SpyBackend>,
    gateway: Arc<ComputerGateway>,
    gate: Arc<ApprovalGate>,
    scope: RunScope,
    _dir: TempDir,
}

impl Harness {
    async fn act(
        &self,
        action: &str,
        target: &str,
        args: Value,
    ) -> Result<orbyn_contracts::ComputerResult> {
        self.gateway
            .act(Caller::Run(&self.scope), req(action, target, args))
            .await
    }

    fn spawn(
        &self,
        action: &str,
        target: &str,
        args: Value,
    ) -> tokio::task::JoinHandle<Result<orbyn_contracts::ComputerResult>> {
        let (gw, scope, act) = (
            self.gateway.clone(),
            self.scope.clone(),
            req(action, target, args),
        );
        tokio::spawn(async move { gw.act(Caller::Run(&scope), act).await })
    }

    async fn pending(&self, n: usize) -> Vec<orbyn_contracts::Approval> {
        loop {
            let rows = self
                .store
                .pending_for_thread(&self.scope.thread_id)
                .unwrap();
            if rows.len() >= n {
                return rows;
            }
            tokio::task::yield_now().await;
        }
    }

    fn calls(&self) -> usize {
        self.backend.calls.load(Ordering::SeqCst)
    }

    fn grant(&self, id: &str, b: &str, d: AppConsentDecision) {
        let r = UpsertAppConsentGrantRequest {
            app_id: id.into(),
            bundle_or_aumid: b.into(),
            display_name: id.into(),
            icon_data_url: None,
            decision: d,
        };
        self.store.upsert_computer_app_grant(&r).unwrap();
    }

    fn audit(&self, idx: usize) -> orbyn_contracts::AuditEvent {
        self.store
            .list_audit(Some(&self.scope.thread_id), 2)
            .unwrap()
            .swap_remove(idx)
    }

    async fn deny(&self, action: &str, target: &str, args: Value, reason: &str) {
        let err = self.act(action, target, args).await.unwrap_err();
        assert!(matches!(err, CoreError::PolicyDenied(_)), "{action}");
        let audit = self.audit(0);
        assert_eq!(audit.action, "computer.act");
        assert_eq!(audit.decision, Some(PolicyEffect::Deny));
        assert_eq!(audit.detail["reason"], reason);
    }
}

fn req(a: &str, t: &str, args: Value) -> ComputerAction {
    ComputerAction {
        action: a.into(),
        target: t.into(),
        args,
    }
}

fn setup(mode: ComputerMode, allow_rule: bool) -> Harness {
    let dir = TempDir::new();
    let store = Arc::new(Store::open(&dir.path().join("db"), "e").unwrap());
    let p = store
        .add_project(NewProject {
            path: "/r",
            name: "r",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    store.trust_project(&p.id, "t").unwrap();
    let t = store
        .create_thread(NewThread {
            project_id: p.id.clone(),
            title: "t".into(),
            engine: "fake".into(),
            model: None,
            cwd: "/r".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let r = store
        .admit_run(Admission {
            thread_id: &t.id,
            prompt: "p",
            actor: "t",
        })
        .unwrap();
    store.mark_starting(&r.id).unwrap();
    store.mark_running(&r.id).unwrap();
    let backend = Arc::new(SpyBackend {
        calls: AtomicUsize::new(0),
    });
    let gate = Arc::new(ApprovalGate::new(store.clone(), Duration::from_secs(5)));
    let gateway = Arc::new(ComputerGateway::new(
        store.clone(),
        gate.clone(),
        backend.clone(),
    ));
    if allow_rule {
        let rule = CreatePolicyRule {
            effect: PolicyEffect::Allow,
            kind: ActionKind::Computer,
            pattern: "*".into(),
            engine: None,
            note: None,
        };
        store.add_rule(&rule, "t").unwrap();
    }
    let cfg = ComputerUseConfig {
        enabled: mode != ComputerMode::Off,
        mode,
        ..Default::default()
    };
    store.save_computer_use_config(&cfg).unwrap();
    Harness {
        _dir: dir,
        store,
        backend,
        gateway,
        gate,
        scope: RunScope {
            run_id: r.id,
            thread_id: t.id,
            project_id: p.id,
            engine: "fake".into(),
            family: "fake".into(),
            write_scope: None,
            mode: orbyn_contracts::PermissionMode::Supervised,
        },
    }
}

#[tokio::test]
async fn desktop_actions_are_refused_when_computer_use_is_disabled() {
    let h = setup(ComputerMode::Off, true);
    assert!(matches!(
        h.act("desktop.list-apps", "", Value::Null).await,
        Err(CoreError::PolicyDenied(_))
    ));
    assert_eq!(h.calls(), 0);
}

#[tokio::test]
async fn guide_only_allows_read_and_overlay_and_refuses_input_actions() {
    let allowed = [
        "desktop.list-apps",
        "desktop.observe-window",
        "overlay.annotate",
        "overlay.clear",
        "browser.text",
        "browser.screenshot",
    ];
    let refused = [
        "desktop.click",
        "desktop.type",
        "browser.navigate",
        "browser.click",
    ];
    assert!(allowed.iter().all(|a| is_guide_only_action(a)));
    assert!(refused.iter().all(|a| !is_guide_only_action(a)));

    let h = setup(ComputerMode::GuideOnly, true);
    for (action, args) in [
        ("desktop.list-apps", Value::Null),
        ("desktop.observe-window", json!({ "app_id": "Safari" })),
        (
            "overlay.annotate",
            json!({ "command": { "kind": "clear" } }),
        ),
        ("overlay.clear", Value::Null),
    ] {
        assert!(h.act(action, "", args).await.unwrap().ok, "{action}");
    }
    assert_eq!(h.calls(), 4);

    for refused in ["desktop.click", "desktop.type"] {
        let res = h.act(refused, "@s1:e1", json!(["hello"])).await;
        assert!(matches!(res, Err(CoreError::PolicyDenied(_))), "{refused}");
    }
    assert_eq!(h.calls(), 4);
}

#[tokio::test]
async fn controlled_mode_enforces_deny_always_allow_and_consumes_allow_once() {
    use AppConsentDecision as D;
    let h = setup(ComputerMode::Controlled, true);

    h.grant("notes", "com.apple.Notes", D::Deny);
    let pw = json!({ "password": "secret-pw" });
    let denied = h
        .act("desktop.launch", "com.apple.Notes", pw)
        .await
        .unwrap_err();
    assert!(matches!(denied, CoreError::PolicyDenied(msg) if msg.contains("notes")));
    assert_eq!(h.calls(), 0);

    let audit = h.audit(0);
    assert_eq!(audit.action, "computer.act");
    assert_eq!(audit.decision, Some(PolicyEffect::Deny));
    assert_eq!(audit.detail["app_consent"], "deny");
    assert_eq!(audit.detail["reason"], "app_consent_denied");
    assert_eq!(audit.detail["args"]["password"], "[REDACTED]");

    h.grant("safari", "com.apple.Safari", D::AlwaysAllow);
    h.act("desktop.focus-window", "safari", Value::Null)
        .await
        .unwrap();
    assert!(h.store.get_computer_app_grant("safari").unwrap().is_some());
    assert_eq!(h.audit(1).detail["app_consent"], "always_allow");

    h.grant("terminal", "com.apple.Terminal", D::AllowOnce);
    let term = json!({ "app_id": "com.apple.Terminal" });
    h.act("desktop.observe-window", "", term.clone())
        .await
        .unwrap();
    assert!(
        h.store
            .get_computer_app_grant("terminal")
            .unwrap()
            .is_none()
    );
    assert_eq!(h.audit(1).detail["app_consent"], "allow_once");

    h.act("desktop.observe-window", "", term).await.unwrap();
    assert_eq!(h.audit(1).detail["app_consent"], "ask");
}

#[tokio::test]
async fn browser_plugin_disabled_refuses_browser_actions() {
    let h = setup(ComputerMode::Off, false);
    h.store
        .upsert_plugin_state("browser", false, &json!({}))
        .unwrap();
    assert!(matches!(
        h.act("browser.text", "", Value::Null).await,
        Err(CoreError::PolicyDenied(_))
    ));
    assert_eq!(h.calls(), 0);
}

#[tokio::test]
async fn password_and_secret_redaction_never_leaks_to_approval_or_audit() {
    let args = redact_args(
        "desktop.type",
        &json!({ "text": "pw", "password": "pw2", "nested": { "apiKey": "abc", "note": "keep" } }),
    );
    assert_eq!(
        args,
        json!({ "text": "[REDACTED]", "password": "[REDACTED]", "nested": { "apiKey": "[REDACTED]", "note": "keep" } })
    );
    assert_eq!(
        redact_args("desktop.type", &json!(["secret"])),
        json!(["[REDACTED]"])
    );
    for raw in [
        "https://x.test?ok=1&password=hunter2&pin=1234",
        "password=abc pin=1234 ok=1",
    ] {
        let out = redact_target("browser.navigate", raw);
        assert!(
            !out.contains("hunter2")
                && !out.contains("abc")
                && !out.contains("1234")
                && out.contains("ok=1"),
            "{out}"
        );
    }

    let h = setup(ComputerMode::Controlled, false);
    let task = h.spawn(
        "browser.navigate",
        "https://x.test?password=PlainTextPassword1",
        json!({ "password": "PlainTextPassword2" }),
    );

    let approval = h.pending(1).await.pop().unwrap();
    let serialized = serde_json::to_string(&approval).unwrap();
    assert!(
        !serialized.contains("PlainTextPassword1") && !serialized.contains("PlainTextPassword2")
    );

    h.gate.decide(&approval.id, true, false, "person").unwrap();
    task.await.unwrap().unwrap();

    let audit_json =
        serde_json::to_string(&h.store.list_audit(Some(&h.scope.thread_id), 10).unwrap()).unwrap();
    assert!(
        !audit_json.contains("PlainTextPassword1") && !audit_json.contains("PlainTextPassword2")
    );
}

#[tokio::test]
async fn extract_app_id_and_local_overlay_resolution() {
    let safari = json!({ "app_id": "com.apple.Safari" });
    assert_eq!(
        extract_app_id(&req("desktop.click", "@s1:e1", safari)),
        Some("com.apple.Safari".into())
    );
    assert_eq!(
        extract_app_id(&req("desktop.launch", "com.apple.Notes", Value::Null)),
        Some("com.apple.Notes".into())
    );
    assert_eq!(
        extract_app_id(&req("desktop.click", "@s1:e1", Value::Null)),
        None
    );

    let backend = LocalBackend::new(ComputerConfig::default());
    let clear = json!({ "command": { "kind": "clear" } });
    let resolved = backend
        .resolve(&req("overlay.annotate", "", clear))
        .await
        .unwrap();
    assert_eq!(resolved.kind, ActionKind::Computer);
    assert!(matches!(
        backend.perform(&resolved).await,
        Err(CoreError::Computer(message)) if message.contains("overlay dispatch is unavailable")
    ));

    let ws = backend
        .resolve(&req("desktop.launch", "   ", json!(["com.apple.Safari"])))
        .await
        .unwrap();
    assert_eq!(
        ws.command,
        ComputerCommand::NativeDesktop {
            command: "launch".into(),
            target: String::new(),
            args: json!(["com.apple.Safari"]),
        }
    );
}

#[tokio::test]
async fn desktop_type_plain_target_redacts_ask_and_audit() {
    let sec = "PlainSecretWithoutEquals";
    assert_eq!(
        redact_target("desktop.type", &format!("type {sec}")),
        "type [REDACTED]"
    );
    assert_eq!(redact_target("desktop.type", sec), "[REDACTED]");
    let v = json!({ "TEXT": "a", "Authorization": "b", "Passcode": "c" });
    let exp =
        json!({ "TEXT": "[REDACTED]", "Authorization": "[REDACTED]", "Passcode": "[REDACTED]" });
    assert_eq!(redact_args("desktop.type", &v), exp);
    assert_eq!(
        redact_args(
            "desktop.type",
            &json!({ "app_id": "com.apple.Safari", "argv": [482910] })
        ),
        json!({ "app_id": "com.apple.Safari", "argv": ["[REDACTED]"] })
    );

    let h = setup(ComputerMode::Controlled, false);
    h.grant(
        "notes",
        "com.example.Notes",
        AppConsentDecision::AlwaysAllow,
    );
    let task = h.spawn(
        "desktop.type",
        "@s1:e2",
        json!({ "app_id": "com.example.Notes", "argv": [sec, "PlainArg"] }),
    );
    let rows = h.pending(1).await;
    let ask = &rows[0];
    assert_eq!(ask.detail["target"], "type [REDACTED]");
    let ask_s = serde_json::to_string(ask).unwrap();
    assert!(!ask_s.contains(sec) && !ask_s.contains("PlainArg"));

    h.gate.decide(&ask.id, true, false, "person").unwrap();
    assert_eq!(task.await.unwrap().unwrap().target, "type [REDACTED]");
    let audits = h.store.list_audit(Some(&h.scope.thread_id), 10).unwrap();
    let has = |a: &str| {
        audits
            .iter()
            .any(|r| r.action == a && r.target == "type [REDACTED]")
    };
    assert!(has("computer.act") && has("computer.result"));
    let audit_s = serde_json::to_string(&audits).unwrap();
    assert!(!audit_s.contains(sec) && !audit_s.contains("PlainArg"));
}

#[tokio::test]
async fn mismatched_target_and_metadata_app_id_is_refused() {
    use AppConsentDecision as D;
    let r = req(
        "desktop.resize-window",
        "",
        json!(["com.allowed.App", "800"]),
    );
    assert_eq!(checked_app_id(&r).unwrap(), Some("com.allowed.App".into()));
    let bad = json!({ "app_id": "com.allowed.App" });
    assert!(checked_app_id(&req("desktop.launch", "com.denied.App", bad.clone())).is_err());
    let bad_argv = json!({ "app_id": "com.allowed.App", "argv": ["com.denied.App"] });
    assert!(checked_app_id(&req("desktop.launch", "   ", bad_argv.clone())).is_err());
    let obs_args = json!({ "app_id": "com.apple.Safari", "window_id": "win-42" });
    assert_eq!(
        checked_app_id(&req("desktop.observe-window", "win-42", obs_args.clone())).unwrap(),
        Some("com.apple.Safari".into())
    );

    let h = setup(ComputerMode::Controlled, true);
    h.grant("allowed", "com.allowed.App", D::AlwaysAllow);
    h.grant("denied", "com.denied.App", D::Deny);
    h.grant("safari", "com.apple.Safari", D::AlwaysAllow);

    for (t, a) in [("com.denied.App", bad), ("   ", bad_argv)] {
        assert!(matches!(
            h.act("desktop.launch", t, a).await,
            Err(CoreError::Invalid(_))
        ));
    }
    assert_eq!(h.calls(), 0);

    let ok_meta = json!({ "app_id": "com.allowed.app" });
    h.act("desktop.launch", "COM.ALLOWED.APP", ok_meta)
        .await
        .unwrap();
    h.act("desktop.observe-window", "win-42", obs_args)
        .await
        .unwrap();
    assert_eq!(h.calls(), 2);
}

#[tokio::test]
async fn allow_once_double_consume_and_revocation_during_wait_fail_closed() {
    use AppConsentDecision as D;
    let h = setup(ComputerMode::Controlled, false);
    h.grant("once", "com.once.App", D::AllowOnce);
    assert!(!h.store.consume_allow_once_grant("com.once.App").unwrap());
    assert!(h.store.consume_allow_once_grant("once").unwrap());
    assert!(!h.store.consume_allow_once_grant("once").unwrap());

    h.grant("once", "com.once.App", D::AllowOnce);
    let t1 = h.spawn("desktop.launch", "com.once.App", Value::Null);
    let t2 = h.spawn("desktop.launch", "com.once.App", Value::Null);
    for p in h.pending(2).await {
        h.gate.decide(&p.id, true, false, "person").unwrap();
    }
    let out = [t1.await.unwrap(), t2.await.unwrap()];
    assert_eq!(out.iter().filter(|r| r.is_ok()).count(), 1);
    assert_eq!(
        out.iter()
            .filter(|r| matches!(r, Err(CoreError::PolicyDenied(_))))
            .count(),
        1
    );
    assert_eq!(h.calls(), 1);

    h.grant("rev", "com.rev.App", D::AlwaysAllow);
    let t3 = h.spawn("desktop.launch", "com.rev.App", Value::Null);
    let p3 = h.pending(1).await.pop().unwrap();
    h.grant("rev", "com.rev.App", D::Deny);
    h.gate.decide(&p3.id, true, false, "person").unwrap();
    assert!(matches!(t3.await.unwrap(), Err(CoreError::PolicyDenied(_))));
    assert_eq!(h.calls(), 1);
}

#[tokio::test]
async fn protected_targets_and_unconsented_mutating_actions_are_hard_denied() {
    let h = setup(ComputerMode::Controlled, true);
    h.grant("s", "com.apple.Safari", AppConsentDecision::AlwaysAllow);
    let p = "protected_target_blocked";
    let app = |id: &str| json!({ "app_id": id });
    let argv = |v: &str| json!({ "app_id": "com.apple.Safari", "argv": [v] });
    let (sf, sa, uc) = (
        app("com.apple.Safari"),
        app("com.apple.SecurityAgent"),
        app("com.example.Unconsented"),
    );
    for (act, t, args, reason) in [
        ("desktop.launch", "com.apple.Passwords", Value::Null, p),
        ("desktop.observe-window", "", sa, p),
        ("desktop.launch", "CredentialUIBroker.exe", Value::Null, p),
        ("desktop.launch", "1Password", Value::Null, p),
        ("desktop.click", "AXSecureTextField", sf, p),
        ("desktop.click", "", argv("AXSecureTextField"), p),
        ("desktop.type", "", argv("AXSecureTextField"), p),
        ("desktop.type", "@s1:e1", argv("1Password"), p),
        ("desktop.type", "password=secret", argv("secret"), p),
        ("desktop.click", "@s1:e1", Value::Null, "app_id_required"),
        ("desktop.click", "@s1:e1", uc, "app_consent_missing"),
        (
            "desktop.observe-window",
            "",
            app("com.apple.localauthentication.uiagent"),
            p,
        ),
    ] {
        h.deny(act, t, args, reason).await;
    }
    assert_eq!(h.calls(), 0);
}

#[path = "consent_tests.rs"]
mod consent_tests;
