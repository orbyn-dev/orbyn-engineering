//! Delegation: handing work to a child thread in the parent's folder.

mod approval;

use orbyn_contracts::{DelegateTask, ModelSelection, Thread, Worktree};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::store::{AuditRecord, NewThread};

impl Core {
    /// Hands work to a child thread in the same folder. It reports back through the
    /// parent's queue when it ends.
    pub fn delegate(&self, parent: &str, task: &DelegateTask, actor: &str) -> Result<Thread> {
        self.delegate_then(parent, task, actor, |_| Ok(()))
    }

    /// `delegate`, with `before_start` run on the new thread before its first message is
    /// queued, so a caller can record what it is for before the engine can answer.
    pub(crate) fn delegate_then(
        &self,
        parent: &str,
        task: &DelegateTask,
        actor: &str,
        before_start: impl FnOnce(&Thread) -> Result<()>,
    ) -> Result<Thread> {
        self.delegate_then_selected(parent, task, actor, None, None, before_start)
    }

    pub(crate) fn delegate_then_in_checkout(
        &self,
        parent: &str,
        task: &DelegateTask,
        actor: &str,
        checkout: &str,
        before_start: impl FnOnce(&Thread) -> Result<()>,
    ) -> Result<Thread> {
        self.delegate_then_selected(parent, task, actor, Some(checkout), None, before_start)
    }

    /// Delegates work to a child thread inside a dedicated Git worktree, persisting
    /// `worktree_path`, `worktree_branch`, and `worktree_base` on the child thread row.
    pub(crate) fn delegate_then_in_worktree(
        &self,
        parent: &str,
        task: &DelegateTask,
        actor: &str,
        worktree: &Worktree,
        before_start: impl FnOnce(&Thread) -> Result<()>,
    ) -> Result<Thread> {
        self.delegate_then_selected(
            parent,
            task,
            actor,
            Some(&worktree.path),
            Some(worktree.clone()),
            before_start,
        )
    }

    fn delegate_then_selected(
        &self,
        parent: &str,
        task: &DelegateTask,
        actor: &str,
        checkout: Option<&str>,
        worktree: Option<Worktree>,
        before_start: impl FnOnce(&Thread) -> Result<()>,
    ) -> Result<Thread> {
        let owner = self.store.thread(parent)?;
        if actor == "user" {
            crate::conversation::runs::check_person_thread(&owner)?;
        }
        if !self.store.project(&owner.project_id)?.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        let engine = task.engine.clone().unwrap_or_else(|| owner.engine.clone());
        self.engines.driver(&engine)?;
        // A selection means nothing to another engine, so only the same one inherits.
        let same_engine = engine == owner.engine;
        let inherited = |own: &Option<String>| own.clone().filter(|_| same_engine);
        let audit = AuditRecord {
            actor: actor.to_owned(),
            action: "thread.delegate".into(),
            target: parent.to_owned(),
            decision: None,
            source: "user".into(),
            thread_id: None,
            run_id: None,
            detail: serde_json::Value::Null,
        };
        let child = self.store.create_thread_audited(
            NewThread {
                project_id: owner.project_id.clone(),
                title: task
                    .title
                    .clone()
                    .unwrap_or_else(|| "Delegated task".to_owned()),
                engine,
                model: task.model.clone().or(inherited(&owner.model)),
                cwd: checkout
                    .map(str::to_owned)
                    .unwrap_or_else(|| owner.cwd.clone()),
                worktree: if checkout.is_some() {
                    worktree
                } else {
                    owner.worktree.clone()
                },
                skill_profile: task
                    .skill_profile
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .or_else(|| owner.skill_profile.clone()),
                parent_thread_id: Some(owner.id.clone()),
                relation: Some("subagent".to_owned()),
                scratch: owner.scratch,
            },
            owner.active_run.as_ref().map(|r| r.id.as_str()),
            &audit,
        )?;
        let mut options = if same_engine {
            owner.options.clone()
        } else {
            std::collections::BTreeMap::new()
        };
        options.extend(task.options.clone());
        let wanted = ModelSelection {
            model: None,
            effort: task.effort.clone().or(inherited(&owner.effort)),
            options,
        };
        before_start(&child)?;
        self.runs
            .enqueue_delegated(&child.id, &task.prompt, &wanted)?;
        self.store.thread(&child.id)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use async_trait::async_trait;
    use orbyn_contracts::{
        AuthState, DelegateTask, EngineCapabilities, EngineTier, PermissionMode, Worktree,
    };
    use tokio::sync::mpsc;

    use crate::CoreConfig;
    use crate::agents::driver::{
        EngineDescriptor, EngineDriver, EngineEvent, EngineProbe, ModelCatalog, RunHandle, RunSpec,
    };
    use crate::app::Core;
    use crate::error::{CoreError, Result as CoreResult};
    use crate::store::{NewProject, NewThread};
    use crate::testing::TempDir;

    struct StubDriver;

    #[async_trait]
    impl EngineDriver for StubDriver {
        fn descriptor(&self) -> EngineDescriptor {
            EngineDescriptor {
                id: "stub".into(),
                name: "Stub".into(),
                tier: EngineTier::Acp,
                capabilities: EngineCapabilities {
                    streaming: true,
                    approvals: true,
                    resume: true,
                    mcp: true,
                    sandbox: true,
                    managed: true,
                    skill_delivery: Vec::new(),
                    permission_modes: PermissionMode::ALL.to_vec(),
                    ..Default::default()
                },
            }
        }

        async fn probe(&self) -> EngineProbe {
            EngineProbe {
                path: std::env::current_exe().ok(),
                version: Some("1.0.0".into()),
                auth: Some(AuthState::NotApplicable),
                ..EngineProbe::default()
            }
        }

        async fn models(&self) -> CoreResult<Option<ModelCatalog>> {
            Ok(Some(ModelCatalog::engine(Vec::new())))
        }

        async fn start_run(
            &self,
            _: RunSpec,
            _: mpsc::Sender<EngineEvent>,
        ) -> CoreResult<RunHandle> {
            Err(CoreError::Invalid("stub does not execute runs".into()))
        }
    }

    fn test_core(dir: &TempDir) -> (Arc<Core>, std::path::PathBuf, String) {
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.engines.claude_program = "orbyn-test-no-such-claude".into();
        config.engines.codex_program = "orbyn-test-no-such-codex".into();
        config.engines.known_engine_ids = Some(Vec::new());
        let core = Arc::new(Core::open(config).unwrap());
        core.engines.register(Arc::new(StubDriver));
        let repo_dir = dir.path().join("repo");
        std::fs::create_dir_all(&repo_dir).unwrap();
        let project = core
            .store
            .add_project(NewProject {
                path: repo_dir.to_string_lossy().as_ref(),
                name: "repo",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store.trust_project(&project.id, "test").unwrap();
        (core, repo_dir, project.id)
    }

    #[tokio::test]
    async fn delegate_then_in_worktree_persists_worktree_metadata_in_sqlite() {
        let dir = TempDir::new();
        let (core, repo_dir, project_id) = test_core(&dir);
        let wt_dir = dir.path().join("repo-wt").join("crew-bot-build-abc");
        std::fs::create_dir_all(&wt_dir).unwrap();

        let parent = core
            .store
            .create_thread(NewThread {
                project_id: project_id.clone(),
                title: "chief".into(),
                engine: "stub".into(),
                model: None,
                cwd: repo_dir.to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();

        let wt = Worktree {
            path: wt_dir.to_string_lossy().into_owned(),
            branch: "crew-bot-build-abc".into(),
            base: "deadbeef".into(),
        };
        let task = DelegateTask {
            prompt: "implement fix".into(),
            title: Some("Crew @build".into()),
            engine: Some("stub".into()),
            model: None,
            effort: None,
            options: Default::default(),
            skill_profile: None,
        };

        let child = core
            .delegate_then_in_worktree(&parent.id, &task, "crew", &wt, |_| Ok(()))
            .unwrap();
        let reloaded = core.store.thread(&child.id).unwrap();
        assert_eq!(reloaded.cwd, wt.path);
        assert_eq!(reloaded.worktree.as_ref(), Some(&wt));

        // Plain checkout delegation without Worktree keeps worktree = None.
        let plain_child = core
            .delegate_then_in_checkout(
                &parent.id,
                &task,
                "crew",
                repo_dir.to_string_lossy().as_ref(),
                |_| Ok(()),
            )
            .unwrap();
        assert_eq!(core.store.thread(&plain_child.id).unwrap().worktree, None);

        // Per-bot skill_profile override takes precedence over owner.skill_profile;
        // when absent, child inherits owner.skill_profile.
        let owner_with_profile = core
            .store
            .create_thread(NewThread {
                project_id: project_id.clone(),
                title: "chief-profiled".into(),
                engine: "stub".into(),
                model: None,
                cwd: repo_dir.to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: Some("owner-profile".into()),
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let inherited_child = core
            .delegate_then_in_checkout(
                &owner_with_profile.id,
                &task,
                "crew",
                repo_dir.to_string_lossy().as_ref(),
                |_| Ok(()),
            )
            .unwrap();
        assert_eq!(
            core.store
                .thread(&inherited_child.id)
                .unwrap()
                .skill_profile
                .as_deref(),
            Some("owner-profile")
        );
        let override_task = DelegateTask {
            skill_profile: Some("bot-specialist-profile".into()),
            ..task.clone()
        };
        let override_child = core
            .delegate_then_in_checkout(
                &owner_with_profile.id,
                &override_task,
                "crew",
                repo_dir.to_string_lossy().as_ref(),
                |_| Ok(()),
            )
            .unwrap();
        assert_eq!(
            core.store
                .thread(&override_child.id)
                .unwrap()
                .skill_profile
                .as_deref(),
            Some("bot-specialist-profile")
        );

        core.runs.shutdown().await;
    }

    #[tokio::test]
    async fn delegate_records_audit_and_parent_run_id_atomically() {
        let dir = TempDir::new();
        let (core, repo_dir, project_id) = test_core(&dir);
        let parent = core
            .store
            .create_thread(NewThread {
                project_id,
                title: "parent".into(),
                engine: "stub".into(),
                model: None,
                cwd: repo_dir.to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        let active_run = core
            .store
            .admit_run(crate::store::Admission {
                thread_id: &parent.id,
                prompt: "parent work",
                actor: "user",
            })
            .unwrap();
        let task = DelegateTask {
            prompt: "child work".into(),
            title: Some("Child".into()),
            engine: Some("stub".into()),
            model: None,
            effort: None,
            options: Default::default(),
            skill_profile: None,
        };
        let child = core.delegate(&parent.id, &task, "user").unwrap();
        let parent_run_id: Option<String> = core
            .store
            .reader()
            .query_row(
                "SELECT parent_run_id FROM threads WHERE id = ?1",
                [&child.id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(parent_run_id.as_deref(), Some(active_run.id.as_str()));

        let audits = core
            .store
            .list_audit_by_action("thread.delegate", None, 10)
            .unwrap();
        assert_eq!(audits.len(), 1);
        assert_eq!(audits[0].actor, "user");
        assert_eq!(audits[0].action, "thread.delegate");
        assert_eq!(audits[0].target, parent.id);
        assert_eq!(audits[0].decision, None);
        assert_eq!(audits[0].source, "user");
        assert_eq!(audits[0].thread_id, None);
        assert_eq!(audits[0].run_id, None);
        assert_eq!(audits[0].detail, serde_json::Value::Null);
        core.runs.shutdown().await;
    }
}
