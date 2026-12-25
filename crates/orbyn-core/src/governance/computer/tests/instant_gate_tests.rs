use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use orbyn_contracts::{
    ActionKind, ComputerAction, ComputerMode, ComputerStatus, ComputerUseConfig, CreatePolicyRule,
    PermissionMode, PolicyEffect,
};
use serde_json::Value;

use super::instant::InstantPlatform;
use super::{ComputerBackend, ComputerGateway, ResolvedAction};
use crate::error::{CoreError, Result};
use crate::governance::approvals::{ApprovalGate, RunScope};
use crate::store::{Admission, NewProject, NewThread, Store};
use crate::testing::TempDir;

struct SpyBackend {
    active_window_calls: AtomicUsize,
}

#[async_trait]
impl ComputerBackend for SpyBackend {
    async fn resolve(&self, _action: &ComputerAction) -> Result<ResolvedAction> {
        panic!("resolve must not run when capability/mode gate blocks");
    }

    async fn perform(&self, _action: &ResolvedAction) -> Result<Value> {
        panic!("perform must not run when capability/mode gate blocks");
    }

    async fn active_window_target(&self) -> Result<Option<(String, u64)>> {
        self.active_window_calls.fetch_add(1, Ordering::SeqCst);
        Ok(Some(("com.apple.Safari".into(), 42)))
    }

    fn status(&self) -> ComputerStatus {
        unreachable!("not used")
    }
}

#[tokio::test]
async fn try_execute_instant_gates_mode_before_querying_active_window() {
    for mode in [ComputerMode::Off, ComputerMode::GuideOnly] {
        let dir = TempDir::new();
        let store = Arc::new(Store::open(&dir.path().join("db"), "enc").unwrap());
        let project = store
            .add_project(NewProject {
                path: "/p",
                name: "p",
                is_git: false,
                managed: false,
                scratch: false,
            })
            .unwrap();
        store.trust_project(&project.id, "t").unwrap();
        let thread = store
            .create_thread(NewThread {
                project_id: project.id.clone(),
                title: "t".into(),
                engine: "fake".into(),
                model: None,
                cwd: "/p".into(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let run = store
            .admit_run(Admission {
                thread_id: &thread.id,
                prompt: "p",
                actor: "t",
            })
            .unwrap();
        store.mark_starting(&run.id).unwrap();
        store.mark_running(&run.id).unwrap();
        store
            .add_rule(
                &CreatePolicyRule {
                    effect: PolicyEffect::Allow,
                    kind: ActionKind::Computer,
                    pattern: "*".into(),
                    engine: None,
                    note: None,
                },
                "t",
            )
            .unwrap();
        store
            .save_computer_use_config(&ComputerUseConfig {
                enabled: mode != ComputerMode::Off,
                mode,
                pointer_pause: true,
                double_esc_abort: true,
            })
            .unwrap();

        let spy = Arc::new(SpyBackend {
            active_window_calls: AtomicUsize::new(0),
        });
        let gate = Arc::new(ApprovalGate::new(store.clone(), Duration::from_secs(5)));
        let gateway = ComputerGateway::new(store, gate, spy.clone());
        let scope = RunScope {
            run_id: run.id,
            thread_id: thread.id,
            project_id: project.id,
            engine: "fake".into(),
            family: "fake".into(),
            write_scope: None,
            mode: PermissionMode::Supervised,
        };

        let err = gateway
            .try_execute_instant_at(
                &scope,
                "scroll down",
                InstantPlatform::MacOs,
                Instant::now(),
            )
            .await
            .unwrap_err();
        assert!(
            matches!(err, CoreError::PolicyDenied(_)),
            "expected PolicyDenied in mode {mode:?}, got {err:?}"
        );
        assert_eq!(
            spy.active_window_calls.load(Ordering::SeqCst),
            0,
            "active_window_target must not be queried before capability/mode gate in mode {mode:?}"
        );
    }
}
