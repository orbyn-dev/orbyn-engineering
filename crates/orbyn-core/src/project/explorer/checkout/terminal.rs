//! Person-owned PTYs. No thread, thread transcript, command-block store or engine session.
use super::{CodeCheckout, CoreError, Result, sha256_hex};
use crate::app::Core;
use crate::host::terminal::{
    PtySession, PtySpec, TerminalLabel, TerminalManager, default_shell, validate_title,
};
use crate::store::AuditRecord;
use crate::util::new_id;
use orbyn_contracts::{OpenTerminal, TerminalInfo};
use serde_json::json;
use std::sync::Arc;

struct OpenTarget {
    project_id: String,
    worktree_id: String,
    repo: Option<String>,
    revision: String,
}

/// Tears down a newly spawned PTY if post-spawn verification is cancelled before commit.
struct CommitGuard {
    manager: Arc<TerminalManager>,
    owner: String,
    id: String,
    armed: bool,
}

impl CommitGuard {
    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for CommitGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let manager = self.manager.clone();
        let owner = std::mem::take(&mut self.owner);
        let id = std::mem::take(&mut self.id);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn_blocking(move || {
                let _ = manager.close_one(&owner, &id);
            });
        } else {
            let _ = manager.close_one(&owner, &id);
        }
    }
}

async fn commit_opened_terminal(
    core: &Arc<Core>,
    target: OpenTarget,
    mut guard: CommitGuard,
    info: TerminalInfo,
) -> Result<TerminalInfo> {
    let verified = async {
        let permit = core.explorer.writer.clone().lock_owned().await;
        let checkout = core
            .code_checkout(
                &target.project_id,
                &target.worktree_id,
                target.repo,
                &target.revision,
            )
            .await?;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            checkout.core.workspace.admit_with(|| checkout.writable())
        })
        .await
        .map_err(|_| CoreError::Internal("The checkout operation stopped.".into()))?
    }
    .await;
    if let Err(error) = verified {
        let manager = guard.manager.clone();
        let owner = guard.owner.clone();
        let id = guard.id.clone();
        guard.disarm();
        let _ = tokio::task::spawn_blocking(move || manager.close_one(&owner, &id)).await;
        return Err(error);
    }
    guard.disarm();
    core.explorer.changed(&target.project_id);
    Ok(info)
}

impl CodeCheckout {
    fn owner(&self) -> String {
        let project = &self.target.project.id;
        let repo = self.repo.as_ref().unwrap_or(project);
        format!(
            "{}{}:{}:{}",
            Self::project_prefix(project),
            self.target.id,
            sha256_hex(repo.as_bytes()),
            self.revision
        )
    }

    pub(crate) fn project_prefix(project: &str) -> String {
        format!("checkout:{}:", sha256_hex(project.as_bytes()))
    }

    pub(crate) fn repo_matcher(project: &str, repo: &str) -> impl Fn(&str) -> bool {
        let prefix = Self::project_prefix(project);
        let repo_hash = sha256_hex(repo.as_bytes());
        move |owner| {
            let Some(rest) = owner.strip_prefix(&prefix) else {
                return false;
            };
            let mut parts = rest.split(':');
            let (_worktree, hash, revision, extra) =
                (parts.next(), parts.next(), parts.next(), parts.next());
            hash == Some(repo_hash.as_str()) && revision.is_some() && extra.is_none()
        }
    }

    pub fn list_terminals(&self) -> Vec<TerminalInfo> {
        self.core.code_terminals.list(&self.owner())
    }

    pub async fn open_terminal(self, request: OpenTerminal, actor: &str) -> Result<TerminalInfo> {
        let OpenTerminal {
            title,
            split_of,
            direction,
            cols,
            rows,
        } = request;
        let title = title.as_deref().map(validate_title).transpose()?;
        let terminal_id = new_id();
        let target = OpenTarget {
            project_id: self.target.project.id.clone(),
            worktree_id: self.target.id.clone(),
            repo: self.repo.clone(),
            revision: self.revision.clone(),
        };
        let core = self.core.clone();
        let audit = AuditRecord {
            actor: actor.to_owned(),
            action: "code.terminal.open".into(),
            target: target.project_id.clone(),
            decision: None,
            source: "user".into(),
            thread_id: None,
            run_id: None,
            detail: json!({"worktree_id": target.worktree_id, "repo_id": target.repo}),
        };

        // Pre-spawn gate: validate checkout, write audit, check capacity & split target,
        // then release both global locks before spawning the OS PTY.
        let (owner, group, cwd) = {
            let permit = core.explorer.writer.clone().lock_owned().await;
            let checkout = core
                .code_checkout(
                    &target.project_id,
                    &target.worktree_id,
                    target.repo.clone(),
                    &target.revision,
                )
                .await?;
            let tid = terminal_id.clone();
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                let core = &checkout.core;
                core.store.append_audit(&audit)?;
                core.workspace.admit_with(|| {
                    checkout.writable()?;
                    let owner = checkout.owner();
                    let manager = &core.code_terminals;
                    manager.check_capacity(&owner, &tid)?;
                    let group = split_of
                        .as_ref()
                        .map(|id| {
                            manager
                                .group_of(&owner, id)
                                .ok_or_else(|| CoreError::NotFound("terminal".into()))
                        })
                        .transpose()?;
                    Ok((owner, group, checkout.guard.root().to_owned()))
                })
            })
            .await
            .map_err(|_| CoreError::Internal("The checkout operation stopped.".into()))??
        };

        // Spawn the OS shell outside `explorer.writer` and `workspace.admit_with`.
        let manager = core.code_terminals.clone();
        let spawn_owner = owner.clone();
        let spawn_id = terminal_id.clone();
        let info = tokio::task::spawn_blocking(move || {
            manager.open_named(
                &spawn_owner,
                &spawn_id,
                TerminalLabel {
                    title,
                    group,
                    direction,
                    script: None,
                },
                PtySpec {
                    program: default_shell(),
                    args: Vec::new(),
                    cwd,
                    cols: cols.unwrap_or(120).clamp(1, 1000),
                    rows: rows.unwrap_or(32).clamp(1, 1000),
                    engine: false,
                },
            )
        })
        .await
        .map_err(|_| CoreError::Internal("The terminal could not be started.".into()))??;

        let guard = CommitGuard {
            manager: core.code_terminals.clone(),
            owner,
            id: terminal_id,
            armed: true,
        };
        commit_opened_terminal(&core, target, guard, info).await
    }

    pub fn rename_terminal(&self, id: &str, title: &str) -> Result<TerminalInfo> {
        self.core.code_terminals.rename(&self.owner(), id, title)
    }

    pub fn close_terminal(&self, id: &str) -> Result<()> {
        self.core.code_terminals.close_one(&self.owner(), id)
    }

    pub fn terminal(&self, id: &str) -> Result<Arc<PtySession>> {
        self.core
            .code_terminals
            .named(&self.owner(), id)
            .ok_or_else(|| CoreError::NotFound("terminal".into()))
    }

    /// The socket outlives its upgrade request. Recheck before forwarding input.
    pub fn allow_terminal_input(&self) -> Result<()> {
        self.writable()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CoreConfig;
    use crate::testing::{TempDir, library, run_git};
    use orbyn_contracts::{AddRepoFolder, WorkspaceSetup};
    use std::path::{Path, PathBuf};

    fn git_repo(path: &Path) -> PathBuf {
        std::fs::create_dir_all(path).unwrap();
        run_git(path, &["init", "-q", "-b", "main"]);
        run_git(path, &["config", "user.email", "t@example.com"]);
        run_git(path, &["config", "user.name", "T"]);
        run_git(path, &["config", "gc.auto", "0"]);
        std::fs::write(path.join("a.txt"), "one\n").unwrap();
        run_git(path, &["add", "."]);
        run_git(path, &["commit", "-q", "-m", "first"]);
        crate::util::canonicalize(path).unwrap()
    }

    async fn multi_repo_fixture(dir: &TempDir) -> (Arc<Core>, String, String, PathBuf) {
        let root = library(&dir.path().join("library"));
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        config.multi_repo = true;
        let core = Arc::new(Core::open(config).unwrap());
        core.workspace
            .setup(WorkspaceSetup {
                url: None,
                adopt_path: Some(root.to_string_lossy().into_owned()),
            })
            .await
            .unwrap();
        let primary_path = git_repo(&dir.path().join("work/primary"));
        let linked_path = git_repo(&dir.path().join("work/linked"));
        let project = core
            .add_project(&primary_path.to_string_lossy())
            .await
            .unwrap();
        core.store.trust_project(&project.id, "test").unwrap();
        let linked = core
            .add_repo_folder(
                &project.id,
                AddRepoFolder {
                    path: linked_path.to_string_lossy().into_owned(),
                },
            )
            .await
            .unwrap();
        core.trust_repo(&project.id, &linked.id).await.unwrap();
        (core, project.id, linked.id, primary_path)
    }

    async fn open_checkout(
        core: &Arc<Core>,
        project_id: &str,
        repo: Option<String>,
    ) -> CodeCheckout {
        // Listing worktrees launches a status refresh that can announce the same
        // explorer change these tests attribute to a terminal operation.
        let project = crate::in_repo(repo.clone(), async { core.explorer_project(project_id) })
            .await
            .unwrap();
        let path = crate::util::canonicalize(Path::new(&project.path)).unwrap();
        let id = crate::project::explorer::worktree_id_of(&path);
        let revision = super::super::revision(&path).unwrap();
        core.code_checkout(project_id, &id, repo, &revision)
            .await
            .unwrap()
    }

    fn terminal_req(title: &str) -> OpenTerminal {
        OpenTerminal {
            title: Some(title.into()),
            split_of: None,
            direction: None,
            cols: None,
            rows: None,
        }
    }

    #[test]
    fn repo_matcher_scopes_cleanup_to_removed_repo_only() {
        let project = "proj-1";
        let removed = "repo-removed";
        let other_repo = "repo-other";
        let matcher = CodeCheckout::repo_matcher(project, removed);
        let owner = |p: &str, wt: &str, r: &str, rev: &str| {
            format!(
                "{}{}:{}:{}",
                CodeCheckout::project_prefix(p),
                wt,
                sha256_hex(r.as_bytes()),
                rev
            )
        };
        assert!(matcher(&owner(
            project,
            "wt-0000000000000001",
            removed,
            "rev1"
        )));
        assert!(matcher(&owner(
            project,
            "wt-0000000000000002",
            removed,
            "rev2"
        )));
        assert!(!matcher(&owner(
            project,
            "wt-0000000000000001",
            project,
            "rev1"
        )));
        assert!(!matcher(&owner(
            project,
            "wt-0000000000000001",
            other_repo,
            "rev1"
        )));
        assert!(!matcher(&owner(
            "proj-2",
            "wt-0000000000000001",
            removed,
            "rev1"
        )));
        assert!(!matcher("checkout:malformed"));
        assert!(!matcher(&format!(
            "{}:extra",
            owner(project, "wt-0000000000000001", removed, "rev1")
        )));
    }

    #[tokio::test]
    async fn remove_repo_closes_only_removed_repo_code_terminals() {
        let dir = TempDir::new();
        let (core, project_id, linked_id, _) = multi_repo_fixture(&dir).await;

        let primary_term = open_checkout(&core, &project_id, None)
            .await
            .open_terminal(terminal_req("Primary"), "test")
            .await
            .unwrap();
        let linked_term = open_checkout(&core, &project_id, Some(linked_id.clone()))
            .await
            .open_terminal(terminal_req("Linked"), "test")
            .await
            .unwrap();
        assert!(
            core.code_terminals
                .named(&primary_term.thread_id, &primary_term.id)
                .is_some()
        );
        assert!(
            core.code_terminals
                .named(&linked_term.thread_id, &linked_term.id)
                .is_some()
        );

        core.remove_repo(&project_id, &linked_id).unwrap();

        assert!(
            core.code_terminals
                .named(&linked_term.thread_id, &linked_term.id)
                .is_none(),
            "removing a linked repository must close its Code terminals"
        );
        assert!(
            core.code_terminals
                .named(&primary_term.thread_id, &primary_term.id)
                .is_some(),
            "primary repository Code terminals must stay open"
        );
        core.code_terminals.close_all();
    }

    #[tokio::test]
    async fn open_terminal_rejects_invalid_title_and_concurrent_changes_without_leak_or_notify() {
        let dir = TempDir::new();
        let (core, project_id, linked_id, primary_path) = multi_repo_fixture(&dir).await;
        let mut events = core.shell.watch();

        // 1. Invalid title fails before touching locks/DB or emitting explorer.changed.
        let invalid_checkout = open_checkout(&core, &project_id, None).await;
        while events.events.try_recv().is_ok() {}
        let bad = invalid_checkout
            .open_terminal(terminal_req("bad\x1btitle"), "test")
            .await;
        assert!(matches!(bad, Err(CoreError::Invalid(_))));
        assert_eq!(core.code_terminals.count(), 0);
        assert!(events.events.try_recv().is_err());

        // 2. Post-spawn TOCTOU: if an agent run locks the checkout while the PTY spawns,
        //    commit_opened_terminal tears down the spawned PTY and never broadcasts changed.
        let checkout = open_checkout(&core, &project_id, None).await;
        let owner = checkout.owner();
        let spawned = core
            .code_terminals
            .open_named(
                &owner,
                "race-lock",
                TerminalLabel::default(),
                PtySpec {
                    program: default_shell(),
                    args: Vec::new(),
                    cwd: primary_path.clone(),
                    cols: 80,
                    rows: 24,
                    engine: false,
                },
            )
            .unwrap();
        let thread = core
            .store
            .create_thread(crate::store::NewThread {
                project_id: project_id.clone(),
                title: "t".into(),
                engine: "codex".into(),
                model: None,
                cwd: primary_path.to_string_lossy().into_owned(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            })
            .unwrap();
        core.store
            .admit_run(crate::store::Admission {
                thread_id: &thread.id,
                prompt: "go",
                actor: "test",
            })
            .unwrap();
        let target = OpenTarget {
            project_id: checkout.target.project.id.clone(),
            worktree_id: checkout.target.id.clone(),
            repo: checkout.repo.clone(),
            revision: checkout.revision.clone(),
        };
        let guard = CommitGuard {
            manager: core.code_terminals.clone(),
            owner: owner.clone(),
            id: "race-lock".into(),
            armed: true,
        };
        while events.events.try_recv().is_ok() {}
        let locked = commit_opened_terminal(&core, target, guard, spawned).await;
        assert!(matches!(locked, Err(CoreError::PolicyDenied(_))));
        assert!(core.code_terminals.named(&owner, "race-lock").is_none());
        assert!(events.events.try_recv().is_err());

        // 3. Concurrent repo removal before open_terminal fails cleanly with no leak or notify.
        let stale_linked = open_checkout(&core, &project_id, Some(linked_id.clone())).await;
        core.remove_repo(&project_id, &linked_id).unwrap();
        while events.events.try_recv().is_ok() {}
        let removed = stale_linked
            .open_terminal(terminal_req("Shell"), "test")
            .await;
        assert!(matches!(removed, Err(CoreError::NotFound(_))));
        assert_eq!(core.code_terminals.count(), 0);
        assert!(events.events.try_recv().is_err());

        core.code_terminals.close_all();
    }
}
