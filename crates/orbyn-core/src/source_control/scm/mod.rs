//! Source control on a thread's checkout. Forge work goes through the user's own
//! `gh` or `glab`, so their login stays theirs and Orbyn holds no credential. All
//! of it needs a trusted folder, and commit hooks do run here, as they would for
//! the user. Writes wait for the thread's run to finish.

mod branch;
pub(crate) mod forge_enforcement;
mod forge_identities;
mod forges;
mod list_key;
mod planner;
mod pulls;
pub use planner::Progress;
pub mod read_cache;
mod review;
mod stack;
mod step_watch;
mod watch;
pub(crate) mod writing;

use std::path::Path;
use std::time::Duration;

use orbyn_contracts::{
    BranchInfo, CreateBranch, ExplorerDirty, GitAction, GitActionResult, GitPhase, PullRequest,
    PullRequestDraft, Thread, VcsBranch, VcsStatus,
};
use serde_json::{Value, json};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::source_control::forge::auth_context::with_optional_forge_auth;
use crate::source_control::forge::{create_pull, fetch_pull, forge_of, number_from_url};
use crate::source_control::git::{git, git_hardened, text};
use crate::store::AuditRecord;

const FORGE_TIMEOUT: Duration = Duration::from_secs(120);
const PUSH_TIMEOUT: Duration = Duration::from_secs(300);

pub(crate) use orbyn_scm::git::git_user;

fn phase(name: &str, outcome: Result<Option<String>>) -> GitPhase {
    match outcome {
        Ok(url) => GitPhase {
            name: name.to_owned(),
            ok: true,
            message: None,
            url,
        },
        Err(error) => GitPhase {
            name: name.to_owned(),
            ok: false,
            message: Some(error.public_message()),
            url: None,
        },
    }
}

async fn valid_branch(cwd: &Path, name: &str) -> Result<()> {
    git(cwd, &["check-ref-format", "--branch", name])
        .await
        .map(|_| ())
        .map_err(|_| CoreError::Invalid("That is not a valid branch name.".into()))
}

/// Where a checkout stands against its upstream: the branch or detached HEAD, the tracking ref and the distance. Shared by the
/// VCS `refreshStatus` read and the `vcs-branch` stream, so both say the same thing.
#[derive(Default)]
pub(crate) struct Position {
    pub branch: Option<String>,
    pub detached: bool,
    /// Empty on a branch with no commit yet.
    pub head: String,
    pub upstream: Option<String>,
    pub ahead: u32,
    pub behind: u32,
}

const STATUS_DEADLINE: Duration = Duration::from_secs(if cfg!(test) { 600 } else { 20 });

pub(crate) async fn checkout_position(cwd: &Path) -> Result<Position> {
    Ok(checkout_status_inner(cwd, false).await?.0)
}

pub(crate) async fn checkout_status(cwd: &Path) -> Result<(Position, ExplorerDirty)> {
    tokio::time::timeout(STATUS_DEADLINE, checkout_status_inner(cwd, true))
        .await
        .map_err(|_| CoreError::Git(format!("Git took too long: {STATUS_DEADLINE:?}")))?
}

async fn checkout_status_inner(cwd: &Path, untracked: bool) -> Result<(Position, ExplorerDirty)> {
    let mut args = vec!["status", "--porcelain=v2", "--branch", "-z"];
    if untracked {
        args.push("--untracked-files=normal");
    } else {
        args.extend([
            "--untracked-files=no",
            "--no-renames",
            "--ignore-submodules=all",
        ]);
    }
    Ok(parse_porcelain_v2(&git_hardened(cwd, &args).await?))
}

pub(crate) fn parse_porcelain_v2(output: &[u8]) -> (Position, ExplorerDirty) {
    let (mut pos, mut dirty) = (Position::default(), ExplorerDirty::default());
    let mut fields = output.split(|byte| *byte == 0);
    let num = |s: Option<&str>, p| s.and_then(|v| v.strip_prefix(p)?.parse().ok()).unwrap_or(0);
    while let Some(field) = fields.next() {
        if let Some(rest) = field.strip_prefix(b"# ") {
            match String::from_utf8_lossy(rest).split_once(' ') {
                Some(("branch.oid", o)) if o != "(initial)" => {
                    pos.head = o.chars().take(7).collect()
                }
                Some(("branch.head", "(detached)")) => pos.detached = true,
                Some(("branch.head", h)) => pos.branch = Some(h.to_owned()),
                Some(("branch.upstream", u)) if !u.is_empty() => pos.upstream = Some(u.to_owned()),
                Some(("branch.ab", ab)) => {
                    let mut it = ab.split_whitespace();
                    (pos.ahead, pos.behind) = (num(it.next(), '+'), num(it.next(), '-'));
                }
                _ => {}
            }
            continue;
        }
        match field.first().copied() {
            Some(b'1') => dirty.changed += 1,
            Some(b'2') => {
                dirty.changed += 1;
                fields.next();
            }
            Some(b'u') => dirty.conflicted += 1,
            Some(b'?') => dirty.untracked += 1,
            _ => {}
        }
    }
    (pos, dirty)
}

impl Core {
    fn scm_thread(&self, id: &str) -> Result<Thread> {
        let thread = self.scoped_thread(id)?;
        if !self.store.project(&thread.project_id)?.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        Ok(thread)
    }

    /// As `scm_thread`, with `cwd` at the worktree of `repo_id`. The thread's own project is its primary repository,
    /// the one no `repo_id` names, so a pull request keyed by either is read in the worktree it always was.
    async fn scm_thread_in(&self, id: &str, repo_id: &str) -> Result<Thread> {
        let primary = self.store.thread(id)?.project_id;
        let scope = (primary != repo_id).then(|| repo_id.to_owned());
        crate::in_repo(scope, async { self.scm_thread(id) }).await
    }

    /// Git writes would race an engine in the same folder.
    pub(crate) fn scm_idle(&self, id: &str) -> Result<Thread> {
        let thread = self.scm_thread(id)?;
        if thread.active_run.is_some() {
            return Err(CoreError::ThreadBusy);
        }
        Ok(thread)
    }

    fn scm_audit(&self, actor: &str, action: &str, target: &str, id: Option<&str>) -> Result<()> {
        self.store.append_audit(&AuditRecord {
            actor: actor.to_owned(),
            action: action.to_owned(),
            target: target.to_owned(),
            decision: None,
            source: "user".into(),
            thread_id: id.map(str::to_owned),
            run_id: None,
            detail: Value::Null,
        })?;
        Ok(())
    }

    /// Commits, pushes and opens a pull request, stopping at the first failure.
    /// Each phase is logged, so a client can show progress as it happens.
    pub async fn git_action(
        &self,
        id: &str,
        action: &GitAction,
        actor: &str,
    ) -> Result<GitActionResult> {
        let thread = self.scm_idle(id)?;
        let prepared = self.prepare_git_writing(&thread, action, actor).await?;
        let fresh = self.scm_idle(id)?;
        if fresh.cwd != thread.cwd
            || fresh.engine != thread.engine
            || fresh.project_id != thread.project_id
            || fresh.model != thread.model
        {
            return Err(CoreError::Invalid(
                "The thread changed. Review the action and try again.".into(),
            ));
        }
        let cwd = Path::new(&thread.cwd);
        prepared.check(cwd, Some(&self.config.data_dir)).await?;
        let action = &prepared.action;
        let mut phases = Vec::new();
        if let Some(message) = &action.commit_message {
            if message.trim().is_empty() {
                return Err(CoreError::Invalid("Enter a commit message.".into()));
            }
            let message = if self.orbyn_coauthor_attribution_enabled(Some(&thread.project_id)) {
                crate::source_control::attribution::append_commit_trailer(message)
            } else {
                message.clone()
            };
            self.scm_audit(actor, "git.commit", &message, Some(id))?;
            let outcome = async {
                self.scm_idle(id)?;
                git_user(cwd, &["add", "-A"], FORGE_TIMEOUT).await?;
                prepared.check(cwd, Some(&self.config.data_dir)).await?;
                self.scm_idle(id)?;
                git_user(cwd, &["commit", "-q", "-m", &message], FORGE_TIMEOUT).await?;
                Ok(None)
            }
            .await;
            if !self.record_phase(id, &mut phases, phase("commit", outcome))? {
                return Ok(GitActionResult {
                    phases,
                    notice: prepared.notice.clone(),
                });
            }
        }
        let branch = text(&git(cwd, &["branch", "--show-current"]).await?);
        if action.push {
            let auth = self
                .enforce_checkout_forge_write(cwd, Some(&thread.project_id))
                .await?;
            self.scm_audit(actor, "git.push", &branch, Some(id))?;
            let outcome = with_optional_forge_auth(
                auth,
                git_user(cwd, &["push", "-u", "origin", &branch], PUSH_TIMEOUT),
            )
            .await
            .map(|_| None);
            // A push to a branch that has a pull request moves its commits, files and checks.
            if let Ok(thread) = self.store.thread(id) {
                self.scm_reads.project_all_changed(&thread.project_id);
            }
            if !self.record_phase(id, &mut phases, phase("push", outcome))? {
                return Ok(GitActionResult {
                    phases,
                    notice: prepared.notice.clone(),
                });
            }
        }
        if let Some(draft) = &action.pull_request {
            self.scm_audit(actor, "git.pull_request", &draft.title, Some(id))?;
            let outcome = self
                .open_pull(id, &thread.project_id, cwd, &branch, draft)
                .await
                .map(Some);
            self.record_phase(id, &mut phases, phase("pull_request", outcome))?;
        }
        Ok(GitActionResult {
            phases,
            notice: prepared.notice.clone(),
        })
    }

    async fn open_pull(
        &self,
        id: &str,
        project_id: &str,
        cwd: &Path,
        branch: &str,
        draft: &PullRequestDraft,
    ) -> Result<String> {
        let forge = forge_of(cwd).await?;
        self.ensure_host_enabled(forge)?;
        let auth = self
            .enforce_checkout_forge_write(cwd, Some(project_id))
            .await?;
        let body = if self.orbyn_coauthor_attribution_enabled(Some(project_id)) {
            crate::source_control::attribution::append_body_attribution(&draft.body)
        } else {
            draft.body.clone()
        };
        let url = with_optional_forge_auth(
            auth.clone(),
            create_pull(
                forge,
                cwd,
                branch,
                &draft.title,
                &body,
                draft.base.as_deref(),
            ),
        )
        .await?;
        self.scm_reads.lists_changed();
        // The pull request exists now; a failed lookup must not report otherwise.
        match number_from_url(&url) {
            Some(number) => {
                let pull = with_optional_forge_auth(auth, fetch_pull(forge, cwd, number))
                    .await
                    .unwrap_or(PullRequest {
                        number,
                        title: draft.title.clone(),
                        url: url.clone(),
                        state: "open".into(),
                        head: branch.to_owned(),
                        base: draft.base.clone().unwrap_or_default(),
                        author: None,
                        draft: false,
                        updated_at: None,
                        merged_at: None,
                        labels: Vec::new(),
                        review_state: None,
                        checks_state: None,
                        checks: None,
                    });
                self.store.link_pull(id, &self.pull_repo(id)?, &pull)?;
            }
            None => tracing::warn!("the forge returned no pull request number"),
        }
        Ok(url)
    }

    fn record_phase(&self, id: &str, phases: &mut Vec<GitPhase>, phase: GitPhase) -> Result<bool> {
        let ok = phase.ok;
        self.store
            .note_thread_event(id, "git.phase", json!(phase))?;
        phases.push(phase);
        Ok(ok)
    }

    pub async fn branches(&self, id: &str) -> Result<Vec<BranchInfo>> {
        let thread = self.scm_thread(id)?;
        let cwd = Path::new(&thread.cwd);
        let current = text(&git(cwd, &["branch", "--show-current"]).await?);
        let refs = git(
            cwd,
            &[
                "for-each-ref",
                "--format=%(refname)",
                "refs/heads",
                "refs/remotes",
            ],
        )
        .await?;
        Ok(String::from_utf8_lossy(&refs)
            .lines()
            .filter(|name| !name.ends_with("/HEAD"))
            .filter_map(|name| {
                let (name, remote) = match name.strip_prefix("refs/heads/") {
                    Some(local) => (local, false),
                    None => (name.strip_prefix("refs/remotes/")?, true),
                };
                Some(BranchInfo {
                    current: !remote && name == current,
                    name: name.to_owned(),
                    remote,
                })
            })
            .collect())
    }

    pub async fn create_branch(&self, id: &str, request: &CreateBranch, actor: &str) -> Result<()> {
        let thread = self.scm_idle(id)?;
        let cwd = Path::new(&thread.cwd);
        valid_branch(cwd, &request.name).await?;
        self.scm_audit(actor, "git.branch", &request.name, Some(id))?;
        let mut args = vec!["switch", "-q", "-c", request.name.as_str()];
        if let Some(start) = &request.start {
            if start.starts_with('-') {
                return Err(CoreError::Invalid(
                    "That is not a valid start point.".into(),
                ));
            }
            args.push(start);
        }
        git_user(cwd, &args, FORGE_TIMEOUT).await.map(|_| ())
    }

    /// Git itself refuses a switch that would overwrite local changes.
    pub async fn switch_branch(&self, id: &str, name: &str, actor: &str) -> Result<()> {
        let thread = self.scm_idle(id)?;
        let cwd = Path::new(&thread.cwd);
        valid_branch(cwd, name).await?;
        self.scm_audit(actor, "git.switch", name, Some(id))?;
        git_user(cwd, &["switch", "-q", name], FORGE_TIMEOUT)
            .await
            .map(|_| ())
    }

    /// The checked-out state of the thread's checkout, read now rather than from a
    /// kept answer. The explorer's kept worktree list and letters for the project are
    /// dropped, so the next explorer read is Git's too.
    pub async fn refresh_vcs_status(&self, id: &str) -> Result<VcsStatus> {
        let thread = self.scm_git_thread(id)?;
        let project = self.store.project(&thread.project_id)?;
        self.explorer.forget(&project.id);
        let cwd = Path::new(&thread.cwd);
        let (position, dirty) = checkout_status(cwd).await?;
        Ok(VcsStatus {
            branch: position.branch,
            detached: position.detached,
            head: position.head,
            upstream: position.upstream,
            ahead: position.ahead,
            behind: position.behind,
            changed: dirty.changed,
            untracked: dirty.untracked,
            conflicted: dirty.conflicted,
        })
    }

    /// The checked-out branch state of the thread's checkout, read now rather than from
    /// a kept answer. The explorer's kept worktree list and letters for the project are
    /// dropped, so the next explorer read is Git's too.
    pub async fn refresh_vcs_branch(&self, id: &str) -> Result<VcsBranch> {
        let thread = self.scm_git_thread(id)?;
        let project = self.store.project(&thread.project_id)?;
        self.explorer.forget(&project.id);
        let cwd = Path::new(&thread.cwd);
        let position = checkout_position(cwd).await?;
        Ok(VcsBranch {
            project_id: project.id,
            worktree_id: crate::project::explorer::worktree_id_of(cwd),
            branch: position.branch,
            detached: position.detached,
            head: position.head,
            upstream: position.upstream,
            ahead: position.ahead,
            behind: position.behind,
        })
    }

    /// Creates a branch without leaving the current one: the reference client's
    /// `createRef` is separate from its `switchRef`.
    pub async fn create_ref(&self, id: &str, request: &CreateBranch, actor: &str) -> Result<()> {
        let thread = self.scm_idle_git(id)?;
        let cwd = Path::new(&thread.cwd);
        valid_branch(cwd, &request.name).await?;
        self.scm_audit(actor, "git.ref", &request.name, Some(id))?;
        let mut args = vec!["branch", request.name.as_str()];
        if let Some(start) = &request.start {
            if start.starts_with('-') {
                return Err(CoreError::Invalid(
                    "That is not a valid start point.".into(),
                ));
            }
            args.push(start);
        }
        git_user(cwd, &args, FORGE_TIMEOUT).await.map(|_| ())
    }

    /// Switches the checkout to an existing ref.
    pub async fn switch_ref(&self, id: &str, name: &str, actor: &str) -> Result<()> {
        self.scm_git_thread(id)?;
        self.switch_branch(id, name, actor).await
    }

    /// A thread on a Git checkout: the VCS methods refuse a folder outside Git.
    fn scm_git_thread(&self, id: &str) -> Result<Thread> {
        let thread = self.scm_thread(id)?;
        if !self.store.project(&thread.project_id)?.is_git {
            return Err(CoreError::Invalid(
                "This folder is not a Git checkout.".into(),
            ));
        }
        Ok(thread)
    }

    fn scm_idle_git(&self, id: &str) -> Result<Thread> {
        let thread = self.scm_git_thread(id)?;
        if thread.active_run.is_some() {
            return Err(CoreError::ThreadBusy);
        }
        Ok(thread)
    }
}

fn check_state(state: &str) -> Result<()> {
    if matches!(state, "open" | "closed" | "merged" | "all") {
        Ok(())
    } else {
        Err(CoreError::Invalid("Unknown pull request state.".into()))
    }
}

/// Comment and thread ids go into API paths, so only plain characters pass.
fn check_opaque(id: &str) -> Result<()> {
    let plain = !id.is_empty()
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '='));
    if plain {
        Ok(())
    } else {
        Err(CoreError::Invalid("That id is not valid.".into()))
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod v2_tests {
    #[test]
    fn parse_porcelain_v2_covers_headers_and_entries() {
        let raw = b"# branch.oid (initial)\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -1\x001 .M N... 0 0 0 a a f.rs\x002 R. N... 0 0 0 a a R100 new\0# branch.head fake\0u UU N... 0 0 0 0 a a a c.rs\0? u.txt\0";
        let (p, d) = super::parse_porcelain_v2(raw);
        assert!(p.branch.as_deref() == Some("main") && !p.detached && p.head.is_empty());
        assert!(p.upstream.as_deref() == Some("origin/main") && (p.ahead, p.behind) == (2, 1));
        assert_eq!((d.changed, d.conflicted, d.untracked), (2, 1, 1));
        let (q, _) =
            super::parse_porcelain_v2(b"# branch.oid 0123456789abcdef\0# branch.head (detached)\0");
        assert!(q.branch.is_none() && q.detached && q.head == "0123456");
    }
}
