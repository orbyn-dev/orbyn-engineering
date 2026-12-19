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
mod repair;
mod sync;
use cleanup::{PARTIAL_NOTICE, REPORT_SETTING, tree_size, with_partial_notice};
use git_rules::{git_rule_reason, is_git_rule};
use repair::otlp_endpoint;
use sync::map_refspec;

const DAY: i64 = 24 * 60 * 60;

impl Core {}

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
