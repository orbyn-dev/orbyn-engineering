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
mod cleanup;
mod git_rules;
use cleanup::{PARTIAL_NOTICE, REPORT_SETTING, tree_size, with_partial_notice};
use git_rules::{git_rule_reason, is_git_rule};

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

const DAY: i64 = 24 * 60 * 60;

impl Core {
    pub fn diagnostics(&self) -> Result<Diagnostics> {
        let (bytes, reclaimable_bytes) = self.store.database_storage()?;
        Ok(Diagnostics {
            version: env!("CARGO_PKG_VERSION").to_owned(),
            pid: std::process::id(),
            active_runs: self.runs.active_count(),
            terminals: self.terminals.count() + self.code_terminals.count(),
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
        self.notify_environment_theme();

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
        let nested_repo = core.config.data_dir.join("workspace/repo/my-user-repo");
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
