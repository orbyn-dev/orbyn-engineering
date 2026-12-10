//! Diagnostics, database repair, the telemetry endpoint check, automatic pull and
//! storage cleanup. Cleanup removes a worktree only through `git worktree remove`
//! with no force, so Git itself keeps anything uncommitted, and it never touches a
//! worktree a live thread uses or a folder Orbyn did not make.

use std::path::Path;
use std::time::{Duration, SystemTime};

use orbyn_contracts::{
    CleanupEntry, CleanupGroup, CleanupHeldBy, CleanupPreview, CleanupProject, CleanupReport,
    DatabaseStorage, Diagnostics, OtlpResult, ResetAppResult,
};
use serde_json::{Value, json};

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::settings::preferences::WorktreeRules;
use crate::source_control::git::{git, text};
use crate::store::AuditRecord;
use crate::util::{now, parse_time, unix_now};

const REPAIR_THRESHOLD: u64 = 1024 * 1024 * 1024;
const OTLP_TIMEOUT: Duration = Duration::from_secs(5);

/// A diagnostic tests exactly the entered endpoint, without implicit credentials.
fn otlp_endpoint(value: &str) -> Option<reqwest::Url> {
    if value.trim() != value || value.chars().any(char::is_control) || !value.contains("://") {
        return None;
    }
    let url = reqwest::Url::parse(value).ok()?;
    (matches!(url.scheme(), "http" | "https")
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

const REPORT_SETTING: &str = "storage_cleanup_report";
const DAY: i64 = 24 * 60 * 60;
/// A preview stops measuring one worktree after this many files.
const MEASURE_LIMIT: usize = 200_000;
/// Added after the rule reason when a size could only be measured in part.
const PARTIAL_NOTICE: &str = "; measured only in part";

/// The bytes under `path`, counting files only and following no link, and whether
/// the walk stopped early at `MEASURE_LIMIT` files.
fn tree_size(path: &Path) -> (u64, bool) {
    let mut total = 0;
    let mut seen = 0;
    let mut pending = vec![path.to_path_buf()];
    while let Some(folder) = pending.pop() {
        let Ok(items) = std::fs::read_dir(&folder) else {
            continue;
        };
        for item in items.flatten() {
            seen += 1;
            if seen > MEASURE_LIMIT {
                return (total, true);
            }
            let Ok(kind) = item.file_type() else {
                continue;
            };
            if kind.is_dir() {
                pending.push(item.path());
            } else if kind.is_file() {
                total += item.metadata().map_or(0, |meta| meta.len());
            }
        }
    }
    (total, false)
}

/// The entry kinds a cleanup can touch.
const CLEANUP_KINDS: [&str; 3] = ["worktree", "artifact", "log"];

/// Which entry kinds one pass covers. A missing filter is every kind.
#[derive(Clone, Copy)]
struct Kinds {
    worktree: bool,
    artifact: bool,
    log: bool,
}

impl Kinds {
    const ALL: Self = Self {
        worktree: true,
        artifact: true,
        log: true,
    };

    fn is_all(self) -> bool {
        self.worktree && self.artifact && self.log
    }

    fn parse(kinds: Option<&[String]>) -> Result<Self> {
        let Some(kinds) = kinds else {
            return Ok(Self::ALL);
        };
        let mut chosen = Self {
            worktree: false,
            artifact: false,
            log: false,
        };
        for kind in kinds {
            match kind.as_str() {
                "worktree" => chosen.worktree = true,
                "artifact" => chosen.artifact = true,
                "log" => chosen.log = true,
                _ => {
                    return Err(CoreError::Invalid(format!(
                        "Unknown cleanup kind. Use one or more of: {}.",
                        CLEANUP_KINDS.join(", ")
                    )));
                }
            }
        }
        if !(chosen.worktree || chosen.artifact || chosen.log) {
            return Err(CoreError::Invalid(format!(
                "Name at least one cleanup kind: {}.",
                CLEANUP_KINDS.join(", ")
            )));
        }
        Ok(chosen)
    }
}

fn days(rules: &Value, key: &str) -> Option<i64> {
    rules.get(key).and_then(Value::as_i64)
}

/// Removes files older than `age` days directly inside `folder`.
fn sweep(folder: &Path, kind: &str, age: i64, dry_run: bool, entries: &mut Vec<CleanupEntry>) {
    let Ok(items) = std::fs::read_dir(folder) else {
        return;
    };
    let limit = Duration::from_secs(u64::try_from(age * DAY).unwrap_or(0));
    for item in items.flatten() {
        let old = item
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|at| SystemTime::now().duration_since(at).ok())
            .is_some_and(|elapsed| elapsed >= limit);
        if old && item.file_type().is_ok_and(|kind| kind.is_file()) {
            let removed = !dry_run && std::fs::remove_file(item.path()).is_ok();
            entries.push(CleanupEntry {
                kind: kind.to_owned(),
                path: item.path().to_string_lossy().into_owned(),
                removed,
                reason: format!("Older than {age} days"),
                eligible: true,
                bytes: dry_run.then(|| item.metadata().map_or(0, |meta| meta.len())),
                project: None,
                held_by: None,
            });
        }
    }
}

impl Core {
    pub fn diagnostics(&self) -> Result<Diagnostics> {
        let (bytes, reclaimable_bytes) = self.store.database_storage()?;
        Ok(Diagnostics {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            pid: std::process::id(),
            active_runs: self.runs.active_count(),
            terminals: self.terminals.count(),
            database: DatabaseStorage {
                bytes,
                reclaimable_bytes,
                repair_suggested: reclaimable_bytes >= REPAIR_THRESHOLD,
            },
            processes: crate::operations::diagnostics::service_processes(),
            history: crate::operations::diagnostics::resource_history(),
            events: crate::operations::diagnostics::recent_events(),
        })
    }

    /// Rewrites the database, which needs it to be quiet.
    pub fn repair_database(&self) -> Result<()> {
        if self.runs.active_count() > 0 {
            return Err(CoreError::RunsActive);
        }
        self.store.repair_database()
    }

    /// Erases all Orbyn-owned app data inside `data_dir` (database, managed skills
    /// library outside `workspace/repo/`, caches, logs, traces, artifacts, local
    /// settings/state), then re-opens a clean SQLite database and provisions a fresh
    /// workspace. Never touches external user projects, nested checkouts in
    /// `workspace/repo/` or `repos/`, or targets of symlinks.
    pub async fn reset_app_data(&self) -> Result<ResetAppResult> {
        const CANCEL_SETTLE_BUDGET: Duration = Duration::from_secs(3);
        const CANCEL_POLL: Duration = Duration::from_millis(50);

        struct InstallHold<'a>(&'a crate::project::workspace::Workspace);
        impl Drop for InstallHold<'_> {
            fn drop(&mut self) {
                self.0.release_install();
            }
        }

        let _cleanup = self.cleanup_policy_gate.write().await;

        // Cancel any active runs and wait briefly for them to settle.
        for run in self.store.active_runs()? {
            let _ = self.runs.cancel(&run.id);
        }
        let deadline = std::time::Instant::now() + CANCEL_SETTLE_BUDGET;
        while self.runs.active_count() > 0 || !self.store.active_runs()?.is_empty() {
            if std::time::Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(CANCEL_POLL).await;
        }

        // Fence new runs while resetting. Returns `RunsActive` if a run refused to stop.
        self.workspace.hold_for_install()?;
        let _hold = InstallHold(&self.workspace);

        // Release the trace log handle so `logs/` can be removed cleanly on Windows too.
        self.timings.close_for_reset();

        // Wipe Orbyn-owned entries inside `data_dir` while preserving:
        // - the SQLite DB files (reset in-place by `Store::reset_in_place`)
        // - `workspace` (reset by `Workspace::reset_for_app_reset` with `repo/` preserved)
        // - `repos` (user cloned multi-repo checkouts)
        // - live daemon runtime/lock files (`orbynd.lock`, `service.json`)
        let mut repos_preserved = false;
        let data_dir = &self.config.data_dir;
        if let Ok(entries) = std::fs::read_dir(data_dir) {
            for entry in entries {
                let entry = entry?;
                let name = entry.file_name();
                let name_str = name.to_string_lossy();
                if name_str.starts_with(".reset-keep-repo-") {
                    repos_preserved = true;
                    continue;
                }
                match name_str.as_ref() {
                    "orbyn.sqlite3" | "orbyn.sqlite3-wal" | "orbyn.sqlite3-shm" | "workspace"
                    | "orbynd.lock" | "service.json" | "service.log" => continue,
                    "repos" => {
                        let path = entry.path();
                        if let Ok(meta) = std::fs::symlink_metadata(&path)
                            && meta.file_type().is_dir()
                            && std::fs::read_dir(&path)
                                .ok()
                                .and_then(|mut it| it.next())
                                .is_some()
                        {
                            repos_preserved = true;
                        }
                        continue;
                    }
                    _ => {}
                }
                crate::project::workspace::remove_path_no_follow(&entry.path())?;
            }
        }

        let db_path = data_dir.join("orbyn.sqlite3");
        self.store.reset_in_place(&db_path)?;

        let workspace_preserved = self.workspace.reset_for_app_reset().await?;
        let preserved_repos = workspace_preserved || repos_preserved;

        self.updates.invalidate_status();
        self.explorer.invalidate();
        self.health_reads.invalidate_all();
        self.project_scope_reads.invalidate_all();
        self.tool_reads.invalidate_all();

        Ok(ResetAppResult {
            reset: true,
            preserved_repos,
        })
    }

    /// Sends an empty export. Any HTTP answer proves the URL is reachable, and a
    /// status outside 2xx is reported as what it is.
    pub async fn check_otlp(&self, url: &str) -> OtlpResult {
        let failed = |message: String| OtlpResult {
            ok: false,
            status: None,
            message: Some(message),
        };
        let Some(url) = otlp_endpoint(url) else {
            return failed(
                "Use an absolute http or https URL without credentials or a fragment.".to_owned(),
            );
        };
        let client = match reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
        {
            Ok(client) => client,
            Err(error) => return failed(error.without_url().to_string()),
        };
        match client
            .post(url)
            .header("content-type", "application/json")
            .body("{}")
            .timeout(OTLP_TIMEOUT)
            .send()
            .await
        {
            Ok(response) => OtlpResult {
                ok: response.status().is_success(),
                status: Some(response.status().as_u16()),
                message: None,
            },
            Err(error) => failed(error.without_url().to_string()),
        }
    }

    /// Fast-forwards a clean default branch. Anything else is left alone.
    pub async fn pull_project(
        &self,
        project_id: &str,
        actor: &str,
    ) -> Result<orbyn_contracts::ProjectPull> {
        let project = self.store.project(project_id)?;
        if !project.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        let cwd = Path::new(&project.path);
        if !text(&git(cwd, &["status", "--porcelain"]).await?).is_empty() {
            return Err(CoreError::Invalid(
                "This checkout has local changes.".into(),
            ));
        }
        let branch = text(&git(cwd, &["branch", "--show-current"]).await?);
        if branch.is_empty() {
            return Err(CoreError::Invalid(
                "This checkout is not on a branch.".into(),
            ));
        }
        // The configured upstream, read from the branch's own settings: its remote-tracking ref may be missing, and the
        // pull's fetch is what brings it back.
        let upstream = configured_upstream(cwd, &branch).await;
        if upstream.is_empty() {
            return Err(CoreError::Invalid(
                "This branch has no upstream to pull from.".into(),
            ));
        }
        // A branch with no commit yet has no HEAD to read: the pull creates it.
        let before = git(cwd, &["rev-parse", "--verify", "--quiet", "HEAD"])
            .await
            .ok()
            .map(|raw| text(&raw))
            .filter(|head| !head.is_empty());
        self.store.append_audit(&AuditRecord {
            actor: actor.to_owned(),
            action: "git.pull".into(),
            target: project.path.clone(),
            decision: None,
            source: "user".into(),
            thread_id: None,
            run_id: None,
            detail: Value::Null,
        })?;
        crate::source_control::scm::git_user(
            cwd,
            &["pull", "--ff-only", "-q"],
            Duration::from_secs(120),
        )
        .await?;
        let after = text(&git(cwd, &["rev-parse", "HEAD"]).await?);
        Ok(orbyn_contracts::ProjectPull {
            status: if before.as_deref() == Some(after.as_str()) {
                orbyn_contracts::ProjectPullStatus::UpToDate
            } else {
                orbyn_contracts::ProjectPullStatus::Pulled
            },
            branch,
            upstream,
        })
    }

    /// One pass of automatic pull, for projects that asked. Only a checkout sitting
    /// on the remote's default branch moves, and a failure waits for the next pass.
    pub async fn auto_pull(&self) {
        for project in self.store.list_projects().unwrap_or_default() {
            let wanted = self.preference("auto_pull", Some(&project.id));
            if !project.is_git || !project.trusted || wanted.ok() != Some(json!(true)) {
                continue;
            }
            let cwd = Path::new(&project.path);
            let current = git(cwd, &["branch", "--show-current"])
                .await
                .map(|t| text(&t));
            let default = git(
                cwd,
                &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"],
            )
            .await
            .map(|t| text(&t));
            if let (Ok(current), Ok(default)) = (current, default)
                && default.strip_prefix("origin/") == Some(current.as_str())
                && let Err(error) = self.pull_project(&project.id, "system:auto-pull").await
            {
                tracing::debug!(%error, "automatic pull skipped");
            }
        }
    }

    /// Runs the retention rules on their opt-in cadence, when the last run is old
    /// enough. It never waits for a pass already running: the next tick tries again.
    pub async fn auto_cleanup(&self) {
        if !self.automatic_cleanup_due() {
            return;
        }
        let Ok(_admission) = self.cleanup_policy_gate.try_write() else {
            return;
        };
        // A manual pass may have finished between the check and admission.
        if !self.automatic_cleanup_due() {
            return;
        }
        if let Err(error) = self.cleanup_pass(false, Kinds::ALL).await {
            tracing::debug!(%error, "automatic cleanup failed; the next tick retries");
        }
    }

    /// Whether the opt-in cadence is due. A missing or invalid schedule is never due.
    fn automatic_cleanup_due(&self) -> bool {
        // An invalid stored object must not delete anything, even if it names a cadence.
        let rules = match self.preference("storage_cleanup", None) {
            Ok(rules) => rules,
            Err(error) => {
                tracing::debug!(%error, "automatic cleanup skipped: settings are invalid");
                return false;
            }
        };
        let Some(age) = days(&rules, "auto_every_days").filter(|days| (1..=90).contains(days))
        else {
            return false;
        };
        match self.cleanup_report() {
            Ok(None) => true,
            Ok(Some(report)) => {
                parse_time(&report.ran_at).is_none_or(|ran_at| unix_now() - ran_at >= age * DAY)
            }
            Err(error) => {
                tracing::debug!(%error, "automatic cleanup could not read its report");
                false
            }
        }
    }

    /// Applies the retention rules, or with `dry_run` only says what they would do.
    ///
    /// `kinds` limits the pass to `worktree`, `artifact` and `log` entries; `None` covers all
    /// three. A kind left out is not read or removed, and a filtered real run is returned but not
    /// stored, so it neither replaces the full report nor moves its `ran_at`.
    pub async fn storage_cleanup(
        &self,
        dry_run: bool,
        kinds: Option<&[String]>,
    ) -> Result<CleanupReport> {
        let kinds = Kinds::parse(kinds)?;
        let _admission = self.cleanup_policy_gate.write().await;
        self.cleanup_pass(dry_run, kinds).await
    }

    /// The pass itself; its caller holds the cleanup gate's write side.
    async fn cleanup_pass(&self, dry_run: bool, kinds: Kinds) -> Result<CleanupReport> {
        let worktree_policies = if kinds.worktree {
            self.worktree_retention()?
        } else {
            std::collections::BTreeMap::new()
        };
        let rules = self.preference("storage_cleanup", None)?;
        let mut entries = Vec::new();
        if let Some(age) = days(&rules, "browser_artifacts_after_days").filter(|_| kinds.artifact) {
            let folder = self.config.data_dir.join("browser-artifacts");
            sweep(&folder, "artifact", age, dry_run, &mut entries);
        }
        if let Some(age) = days(&rules, "logs_after_days").filter(|_| kinds.log) {
            let folder = self.config.data_dir.join("logs");
            sweep(&folder, "log", age, dry_run, &mut entries);
        }
        if kinds.worktree {
            self.sweep_worktrees(&worktree_policies, dry_run, &mut entries)
                .await?;
        }
        let report = CleanupReport {
            dry_run,
            ran_at: now(),
            entries,
        };
        // Only a pass over every kind is the stored report; a filtered run is returned alone so
        // it cannot replace the full report or move the `ran_at` that schedules the next pass.
        if !dry_run && kinds.is_all() {
            self.store
                .set_setting(REPORT_SETTING, &serde_json::to_string(&report)?)?;
        }
        Ok(report)
    }

    /// What a cleanup run now would remove, with counts and sizes. It reads and
    /// changes nothing, so it is safe to ask at any time.
    pub async fn storage_preview(&self, kinds: Option<&[String]>) -> Result<CleanupPreview> {
        let entries = self.storage_cleanup(true, kinds).await?.entries;
        let mut groups: Vec<CleanupGroup> = Vec::new();
        for entry in &entries {
            let index = groups
                .iter()
                .position(|group| group.kind == entry.kind)
                .unwrap_or_else(|| {
                    groups.push(CleanupGroup {
                        kind: entry.kind.clone(),
                        count: 0,
                        bytes: 0,
                        held: 0,
                        held_in_use: 0,
                    });
                    groups.len() - 1
                });
            if entry.eligible {
                groups[index].count += 1;
                groups[index].bytes += entry.bytes.unwrap_or(0);
            } else {
                groups[index].held += 1;
                if entry.held_by == Some(CleanupHeldBy::Thread) {
                    groups[index].held_in_use += 1;
                }
            }
        }
        Ok(CleanupPreview {
            count: groups.iter().map(|group| group.count).sum(),
            bytes: groups.iter().map(|group| group.bytes).sum(),
            partial: entries
                .iter()
                .any(|entry| entry.reason.ends_with(PARTIAL_NOTICE)),
            groups,
            entries,
        })
    }

    pub fn cleanup_report(&self) -> Result<Option<CleanupReport>> {
        Ok(self
            .store
            .setting(REPORT_SETTING)?
            .and_then(|text| serde_json::from_str(&text).ok()))
    }

    /// Whether a live thread, other than the one that owns the worktree, or a run on it, uses the
    /// folder. A selected subfolder can be a different project while its live thread still owns
    /// files in this same physical worktree.
    fn worktree_in_use(&self, root: &Path, owner_thread: &str) -> Result<bool> {
        for owner in self.store.list_projects()? {
            for other in self.store.list_all_threads(&owner.id)? {
                let live = other.active_run.is_some()
                    || (other.id != owner_thread
                        && other
                            .lifecycle
                            .as_ref()
                            .is_none_or(|l| l.settled_at.is_none()));
                if live
                    && crate::util::canonicalize(Path::new(&other.cwd))
                        .is_ok_and(|cwd| cwd.starts_with(root))
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    async fn sweep_worktrees(
        &self,
        policies: &std::collections::BTreeMap<String, WorktreeRules>,
        dry_run: bool,
        entries: &mut Vec<CleanupEntry>,
    ) -> Result<()> {
        for project in self.store.list_projects()? {
            let rules = policies.get(&project.id).copied().unwrap_or_default();
            if !rules.any() {
                continue;
            }
            for thread in self.store.list_all_threads(&project.id)? {
                let Some(worktree) = &thread.worktree else {
                    continue;
                };
                let settled = thread
                    .lifecycle
                    .as_ref()
                    .and_then(|l| l.settled_at.as_deref())
                    .and_then(parse_time);
                let Some(settled) = settled else { continue };
                if !Path::new(&worktree.path).exists() {
                    continue;
                }
                let waited =
                    |age: Option<i64>| age.is_some_and(|age| unix_now() - settled >= age * DAY);
                // The settled rule needs no Git state. The two Git rules read the worktree itself.
                let reason = if waited(rules.settled) {
                    Some(format!(
                        "Settled over {} days ago",
                        rules.settled.unwrap_or_default()
                    ))
                } else if waited(rules.merged) || waited(rules.unchanged) {
                    git_rule_reason(
                        &rules,
                        &worktree.path,
                        &worktree.base,
                        &project.path,
                        settled,
                    )
                    .await
                } else {
                    None
                };
                let Some(reason) = reason else { continue };
                let from_git = is_git_rule(&reason);
                let root = crate::util::canonicalize(Path::new(&worktree.path))?;
                let shared = self.worktree_in_use(&root, &thread.id)?;
                let mut entry = CleanupEntry {
                    kind: "worktree".to_owned(),
                    path: worktree.path.clone(),
                    removed: false,
                    reason,
                    eligible: !shared,
                    bytes: None,
                    project: Some(CleanupProject {
                        id: project.id.clone(),
                        name: project.name.clone(),
                    }),
                    held_by: shared.then_some(CleanupHeldBy::Thread),
                };
                let mut partial = false;
                if shared {
                    "Another active thread uses it".clone_into(&mut entry.reason);
                } else if dry_run {
                    // Git refuses to remove a worktree with uncommitted work, and a
                    // run would leave it, so the preview does not count it.
                    let dirty = git(Path::new(&worktree.path), &["status", "--porcelain"])
                        .await
                        .map_or(true, |out| !text(&out).is_empty());
                    if dirty {
                        entry.eligible = false;
                        entry.held_by = Some(CleanupHeldBy::Changes);
                        "Has uncommitted work, which Git keeps".clone_into(&mut entry.reason);
                    } else {
                        let (bytes, cut) = tree_size(Path::new(&worktree.path));
                        entry.bytes = Some(bytes);
                        partial = cut;
                    }
                    if partial {
                        entry.reason = with_partial_notice(&entry.reason);
                    }
                } else if from_git
                    && git_rule_reason(
                        &rules,
                        &worktree.path,
                        &worktree.base,
                        &project.path,
                        settled,
                    )
                    .await
                    .is_none()
                {
                    // The state read a moment ago no longer holds: leave the folder.
                    entry.eligible = false;
                    entry.held_by = Some(CleanupHeldBy::Changes);
                    "Changed while it was being checked".clone_into(&mut entry.reason);
                } else {
                    // No run can start in this folder from here until the remove ends, and the
                    // scan above is repeated once the fence is up: an admission already under
                    // way has written its run by then.
                    let _fence = self.workspace.fence_removal(&root);
                    if self.worktree_in_use(&root, &thread.id)? {
                        entry.eligible = false;
                        entry.held_by = Some(CleanupHeldBy::Thread);
                        "Another active thread uses it".clone_into(&mut entry.reason);
                    } else {
                        let removed = git(
                            Path::new(&project.path),
                            &["worktree", "remove", &worktree.path],
                        )
                        .await;
                        match removed {
                            Ok(_) => entry.removed = true,
                            Err(error) => entry.reason = error.public_message(),
                        }
                    }
                }
                entries.push(entry);
            }
        }
        Ok(())
    }
}

/// The rule's own reason, kept, with the note that its size is only partly known.
fn with_partial_notice(reason: &str) -> String {
    format!("{reason}{PARTIAL_NOTICE}")
}

/// Where a worktree stands, read from Git alone (no network, no forge).
enum TreeState {
    /// Its tip is still the commit it was cut from: it has no work of its own.
    Unchanged,
    /// It has work, and its tip is an ancestor of the branch the project's own folder has checked
    /// out. A squash or rebase merge leaves the tip outside that branch, so it is not this.
    Merged(String),
    Neither,
}

async fn tree_state(path: &str, base: &str, project: &str) -> TreeState {
    // A name that could be read as an option is never passed to Git.
    if base.is_empty() || base.starts_with('-') {
        return TreeState::Neither;
    }
    let tree = Path::new(path);
    let rev = |name: String| async move {
        git(tree, &["rev-parse", "--verify", "--quiet", &name])
            .await
            .map(|out| text(&out).trim().to_owned())
            .ok()
    };
    let (Some(head), Some(cut)) = (
        rev("HEAD^{commit}".into()).await,
        rev(format!("{base}^{{commit}}")).await,
    ) else {
        return TreeState::Neither;
    };
    if head == cut {
        return TreeState::Unchanged;
    }
    // The full ref, never `--short`: a tag named like the branch makes the short form `heads/main`.
    let Ok(head_ref) = git(Path::new(project), &["symbolic-ref", "HEAD"]).await else {
        return TreeState::Neither;
    };
    let head_ref = text(&head_ref).trim().to_owned();
    let Some(branch) = head_ref
        .strip_prefix("refs/heads/")
        .filter(|name| !name.is_empty())
    else {
        return TreeState::Neither;
    };
    match git(tree, &["merge-base", "--is-ancestor", "HEAD", &head_ref]).await {
        Ok(_) => TreeState::Merged(branch.to_owned()),
        Err(_) => TreeState::Neither,
    }
}

/// Whether a reason came from one of the Git-state rules rather than the settled age.
fn is_git_rule(reason: &str) -> bool {
    reason.starts_with("Merged into ") || reason == "Unchanged since it was made"
}

/// The reason a Git-state rule lets this worktree go, when one does and its age has passed.
async fn git_rule_reason(
    rules: &WorktreeRules,
    path: &str,
    base: &str,
    project: &str,
    settled: i64,
) -> Option<String> {
    let old_enough = |age: Option<i64>| age.is_some_and(|age| unix_now() - settled >= age * DAY);
    match tree_state(path, base, project).await {
        TreeState::Merged(branch) if old_enough(rules.merged) => {
            Some(format!("Merged into {branch}"))
        }
        TreeState::Unchanged if old_enough(rules.unchanged) => {
            Some("Unchanged since it was made".to_owned())
        }
        _ => None,
    }
}

/// One git config value of this checkout, empty when it is not set.
async fn config_value(cwd: &Path, key: &str) -> String {
    git(cwd, &["config", "--get", key])
        .await
        .map(|raw| text(&raw))
        .unwrap_or_default()
}

/// The name the branch's upstream goes by, empty when the branch has none. Git's own answer wins while the remote-tracking
/// ref exists; otherwise it comes from the branch's settings: a branch with no remote has none, and
/// the remote's fetch mapping says where its branches land (`refs/heads/*` into `refs/remotes/company/*` makes `company/main`).
async fn configured_upstream(cwd: &Path, branch: &str) -> String {
    if let Ok(raw) = git(
        cwd,
        &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"],
    )
    .await
    {
        let name = text(&raw);
        if !name.is_empty() {
            return name;
        }
    }
    let merge = config_value(cwd, &format!("branch.{branch}.merge")).await;
    if merge.is_empty() {
        return String::new();
    }
    let remote = config_value(cwd, &format!("branch.{branch}.remote")).await;
    if remote == "." {
        return merge
            .strip_prefix("refs/heads/")
            .unwrap_or(&merge)
            .to_owned();
    }
    if remote.is_empty() {
        // `git pull` itself refuses a branch with a merge setting and no remote, so there is nothing to name.
        return String::new();
    }
    let fetch = git(
        cwd,
        &["config", "--get-all", &format!("remote.{remote}.fetch")],
    )
    .await
    .map(|raw| text(&raw))
    .unwrap_or_default();
    let tracked = fetch.lines().find_map(|spec| map_refspec(spec, &merge));
    match tracked {
        Some(target) => target
            .strip_prefix("refs/remotes/")
            .unwrap_or(&target)
            .to_owned(),
        None => format!(
            "{remote}/{}",
            merge.strip_prefix("refs/heads/").unwrap_or(&merge)
        ),
    }
}

/// Where a fetch refspec such as `+refs/heads/*:refs/remotes/company/*` puts one remote ref; `None` when it does not match.
fn map_refspec(spec: &str, reference: &str) -> Option<String> {
    let (source, destination) = spec.trim_start_matches('+').split_once(':')?;
    match (source.split_once('*'), destination.split_once('*')) {
        (Some((head, tail)), Some((to_head, to_tail))) => {
            let middle = reference.strip_prefix(head)?.strip_suffix(tail)?;
            Some(format!("{to_head}{middle}{to_tail}"))
        }
        (None, None) if source == reference && !destination.is_empty() => {
            Some(destination.to_owned())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_fetch_refspec_maps_a_remote_branch_to_its_tracking_ref() {
        use super::map_refspec;
        assert_eq!(
            map_refspec("+refs/heads/*:refs/remotes/company/*", "refs/heads/main").as_deref(),
            Some("refs/remotes/company/main")
        );
        assert_eq!(
            map_refspec("refs/heads/main:refs/remotes/o/trunk", "refs/heads/main").as_deref(),
            Some("refs/remotes/o/trunk")
        );
        assert_eq!(
            map_refspec("+refs/tags/*:refs/tags/*", "refs/heads/main"),
            None
        );
    }

    use super::*;
    use crate::CoreConfig;
    use crate::testing::TempDir;

    #[test]
    fn codeql_10_otlp_endpoint_keeps_local_and_lan_collectors_supported() {
        for endpoint in [
            "http://localhost:4318/v1/traces",
            "http://127.0.0.1:4318/v1/traces",
            "http://[::1]:4318/v1/traces",
            "http://192.168.1.10:4318/v1/traces",
            "https://collector.lan/v1/traces?signal=test",
        ] {
            assert!(otlp_endpoint(endpoint).is_some(), "{endpoint}");
        }
        for endpoint in [
            "http:collector.lan",
            "http://",
            "file:///collector",
            "http://collector.lan/\n",
        ] {
            assert!(otlp_endpoint(endpoint).is_none(), "{endpoint:?}");
        }
    }

    #[tokio::test]
    async fn a_kind_filter_limits_the_pass_and_refuses_unknown_names() {
        let dir = TempDir::new();
        let core = Core::open(CoreConfig::new(
            dir.path().join("data"),
            "http://127.0.0.1:1".into(),
        ))
        .unwrap();
        let logs = dir.path().join("data/logs");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(logs.join("a.log"), "1").unwrap();
        core.set_preferences(
            None,
            &std::collections::BTreeMap::from([(
                "storage_cleanup".to_owned(),
                json!({ "logs_after_days": 0 }),
            )]),
        )
        .unwrap();
        let only = |kind: &str| Some(vec![kind.to_owned()]);

        let report = core
            .storage_cleanup(false, only("worktree").as_deref())
            .await
            .unwrap();
        assert!(report.entries.is_empty());
        assert!(logs.join("a.log").exists(), "a log is not a worktree");

        for bad in [Some(vec!["thread".to_owned()]), Some(vec![])] {
            assert!(matches!(
                core.storage_cleanup(false, bad.as_deref()).await,
                Err(CoreError::Invalid(_))
            ));
        }

        core.storage_cleanup(false, only("log").as_deref())
            .await
            .unwrap();
        assert!(!logs.join("a.log").exists());
    }

    #[test]
    fn a_tree_is_measured_by_its_files_in_every_folder() {
        let dir = TempDir::new();
        std::fs::write(dir.path().join("a"), "12345").unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("sub/b"), "123").unwrap();
        assert_eq!(tree_size(dir.path()), (8, false));
    }

    #[tokio::test]
    async fn the_preview_counts_and_sizes_what_a_run_would_remove_and_removes_nothing() {
        let dir = TempDir::new();
        let core = Core::open(CoreConfig::new(
            dir.path().join("data"),
            "http://127.0.0.1:1".into(),
        ))
        .unwrap();
        let logs = dir.path().join("data/logs");
        std::fs::create_dir_all(&logs).unwrap();
        std::fs::write(logs.join("a.log"), "1234").unwrap();
        std::fs::write(logs.join("b.log"), "123456").unwrap();
        core.set_preferences(
            None,
            &std::collections::BTreeMap::from([(
                "storage_cleanup".to_owned(),
                json!({ "logs_after_days": 0 }),
            )]),
        )
        .unwrap();

        let preview = core.storage_preview(None).await.unwrap();

        assert_eq!(preview.bytes, 10);
        assert!(
            preview
                .entries
                .iter()
                .any(|entry| entry.path.ends_with("b.log") && entry.bytes == Some(6))
        );
        assert_eq!(preview.groups[0].kind, "log");
        assert!(!preview.partial);
        assert!(logs.join("a.log").exists() && logs.join("b.log").exists());
        assert!(
            core.cleanup_report().unwrap().is_none(),
            "no report is kept"
        );
    }

    #[test]
    fn a_partial_measurement_keeps_the_rule_reason() {
        let reason = with_partial_notice("Merged into main");
        assert!(reason.starts_with("Merged into main"));
        assert!(reason.ends_with(PARTIAL_NOTICE));
    }

    fn cleanup_core(dir: &TempDir) -> Core {
        Core::open(CoreConfig::new(
            dir.path().join("data"),
            "http://127.0.0.1:1".into(),
        ))
        .unwrap()
    }

    fn set_cleanup_rules(core: &Core, rules: Value) {
        core.set_preferences(
            None,
            &std::collections::BTreeMap::from([("storage_cleanup".to_owned(), rules)]),
        )
        .unwrap();
    }

    fn log_file(core: &Core, name: &str) -> std::path::PathBuf {
        let logs = core.config.data_dir.join("logs");
        std::fs::create_dir_all(&logs).unwrap();
        let file = logs.join(name);
        std::fs::write(&file, "old").unwrap();
        file
    }

    #[tokio::test]
    async fn automatic_cleanup_does_nothing_until_its_cadence_is_chosen() {
        let dir = TempDir::new();
        let core = cleanup_core(&dir);
        set_cleanup_rules(&core, json!({ "logs_after_days": 0 }));
        let file = log_file(&core, "keep.log");

        core.auto_cleanup().await;

        assert!(file.exists(), "cleanup stays off by default");
        assert!(core.cleanup_report().unwrap().is_none());
    }

    #[tokio::test]
    async fn a_due_automatic_cleanup_runs_once_and_keeps_its_report() {
        let dir = TempDir::new();
        let core = cleanup_core(&dir);
        set_cleanup_rules(&core, json!({ "logs_after_days": 0, "auto_every_days": 1 }));
        let file = log_file(&core, "first.log");

        core.auto_cleanup().await;

        let report = core.cleanup_report().unwrap().expect("the run is recorded");
        assert!(!report.dry_run);
        assert!(
            report
                .entries
                .iter()
                .any(|entry| entry.path.ends_with("first.log") && entry.removed)
        );
        assert!(!file.exists());
        // The fresh report makes the next pass wait for the next day.
        let later = log_file(&core, "later.log");
        core.auto_cleanup().await;
        assert!(later.exists(), "a run that just happened is not due again");
    }

    #[tokio::test]
    async fn a_recent_report_keeps_the_next_automatic_cleanup_from_running() {
        let dir = TempDir::new();
        let core = cleanup_core(&dir);
        set_cleanup_rules(&core, json!({ "logs_after_days": 0, "auto_every_days": 1 }));
        core.storage_cleanup(false, None).await.unwrap();
        let file = log_file(&core, "later.log");

        core.auto_cleanup().await;

        assert!(file.exists());
    }

    #[tokio::test]
    async fn a_report_older_than_the_cadence_makes_cleanup_due() {
        let dir = TempDir::new();
        let core = cleanup_core(&dir);
        set_cleanup_rules(&core, json!({ "logs_after_days": 0, "auto_every_days": 1 }));
        let ran_at = crate::util::format_unix(unix_now() - 2 * DAY);
        core.store
            .set_setting(
                REPORT_SETTING,
                &json!({ "dry_run": false, "ran_at": ran_at, "entries": [] }).to_string(),
            )
            .unwrap();
        let file = log_file(&core, "due.log");

        core.auto_cleanup().await;

        assert!(!file.exists(), "a two-day-old report is due");
        assert_ne!(core.cleanup_report().unwrap().unwrap().ran_at, ran_at);
    }

    #[tokio::test]
    async fn an_invalid_cadence_never_starts_automatic_cleanup() {
        let dir = TempDir::new();
        let core = cleanup_core(&dir);
        // A value an older or edited store could hold, past the write validation.
        core.store
            .set_setting(
                "pref:storage_cleanup",
                r#"{"logs_after_days":0,"auto_every_days":0}"#,
            )
            .unwrap();
        let file = log_file(&core, "keep.log");

        core.auto_cleanup().await;

        assert!(file.exists(), "an invalid cadence leaves every file alone");
        assert!(core.cleanup_report().unwrap().is_none());
    }

    #[tokio::test]
    async fn a_held_pass_makes_automatic_cleanup_skip_without_error() {
        let dir = TempDir::new();
        let core = cleanup_core(&dir);
        set_cleanup_rules(&core, json!({ "logs_after_days": 0, "auto_every_days": 1 }));
        let file = log_file(&core, "held.log");
        let held = core.cleanup_policy_gate.write().await;

        core.auto_cleanup().await;

        assert!(file.exists(), "the running pass owns admission");
        assert!(core.cleanup_report().unwrap().is_none());
        drop(held);
        core.auto_cleanup().await;
        assert!(!file.exists(), "the next pass runs once the gate is free");
    }

    #[tokio::test]
    async fn reset_app_data_wipes_app_state_preserves_repos_and_never_follows_symlinks() {
        let dir = TempDir::new();
        let core = cleanup_core(&dir);
        core.workspace.provision().await.unwrap();

        // Register an external project directory outside data_dir.
        let external_repo = dir.path().join("external-user-repo");
        std::fs::create_dir_all(&external_repo).unwrap();
        std::fs::write(external_repo.join("README.md"), "precious user code").unwrap();
        core.store
            .add_project(crate::store::NewProject {
                path: external_repo.to_str().unwrap(),
                name: "external-user-repo",
                is_git: true,
                managed: false,
                scratch: false,
            })
            .unwrap();
        core.store
            .set_setting("pref:branch_name_prefix", r#""custom""#)
            .unwrap();

        // Add app-owned files/dirs inside data_dir that must be wiped.
        let cache_dir = core.config.data_dir.join("model-cache");
        std::fs::create_dir_all(&cache_dir).unwrap();
        std::fs::write(cache_dir.join("cached.json"), "{}").unwrap();
        let log_path = log_file(&core, "old.log");

        // Add a nested user repo inside data_dir/workspace/repo/my-user-repo.
        let nested_repo = core
            .config
            .data_dir
            .join("workspace")
            .join("repo")
            .join("my-user-repo");
        std::fs::create_dir_all(&nested_repo).unwrap();
        std::fs::write(nested_repo.join("keep.txt"), "nested user work").unwrap();

        // Add a symlink inside data_dir pointing to an external user folder.
        let external_target = dir.path().join("external-symlink-target");
        std::fs::create_dir_all(&external_target).unwrap();
        std::fs::write(external_target.join("precious.txt"), "do not delete").unwrap();
        let link_in_data = core.config.data_dir.join("external-link");
        #[cfg(unix)]
        let symlink_created = std::os::unix::fs::symlink(&external_target, &link_in_data).is_ok();
        #[cfg(windows)]
        let symlink_created =
            std::os::windows::fs::symlink_dir(&external_target, &link_in_data).is_ok();

        let result = core.reset_app_data().await.unwrap();
        assert!(result.reset);
        assert!(result.preserved_repos);

        // Database was reset in-place and is immediately usable.
        assert!(core.store.list_projects().unwrap().is_empty());
        assert!(
            core.store
                .setting("pref:branch_name_prefix")
                .unwrap()
                .is_none()
        );

        // App caches and logs were wiped.
        assert!(!cache_dir.exists());
        assert!(!log_path.exists());

        // External project directory is untouched.
        assert_eq!(
            std::fs::read_to_string(external_repo.join("README.md")).unwrap(),
            "precious user code"
        );

        // Nested workspace/repo user checkout is preserved in the fresh workspace.
        assert_eq!(
            std::fs::read_to_string(nested_repo.join("keep.txt")).unwrap(),
            "nested user work"
        );
        // Workspace itself is valid and has no `.workspace-broken-*` leftovers.
        assert!(core.workspace.root().is_ok());
        for entry in std::fs::read_dir(&core.config.data_dir).unwrap().flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            assert!(
                !name.starts_with(".workspace-broken-"),
                "unexpected broken workspace leftover: {name}"
            );
            assert!(
                !name.starts_with(".reset-keep-repo-"),
                "unexpected reset temp leftover: {name}"
            );
        }

        // Symlink was unlinked without touching its external target.
        if symlink_created {
            assert!(std::fs::symlink_metadata(&link_in_data).is_err());
            assert_eq!(
                std::fs::read_to_string(external_target.join("precious.txt")).unwrap(),
                "do not delete"
            );
        }

        core.shutdown().await;
    }
}
