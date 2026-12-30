//! Process-wide configuration and data-directory defaults for [`crate::app::Core`].

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::agents::engines::EngineConfig;

/// A wait of this length covers an unattended person without a run hanging forever.
pub const DEFAULT_APPROVAL_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// Where the service keeps its data unless told otherwise, so the CLI finds it too.
pub fn default_data_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("ORBYN_DATA_DIR") {
        return Some(PathBuf::from(dir));
    }
    let home = || {
        std::env::var_os("HOME")
            .or_else(|| std::env::var_os("USERPROFILE"))
            .map(PathBuf::from)
    };
    #[cfg(target_os = "macos")]
    let dir = home().map(|home| home.join("Library/Application Support/Orbyn"));
    #[cfg(windows)]
    let dir = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .or_else(home)
        .map(|base| base.join("Orbyn"));
    #[cfg(not(any(target_os = "macos", windows)))]
    let dir = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| home().map(|home| home.join(".local/share")))
        .map(|base| base.join("orbyn"));
    dir
}

/// Removes the data folder's `service.json` only while it still names this process.
///
/// An app update starts the replacement app (and its service) while the old service is still
/// shutting down. The old service must not delete the handle the replacement service just wrote:
/// the CLI and the update harness find a running service only through this file. A handle that
/// names another process, or that cannot be read as a service handle, is left alone; a handle
/// left by a crash reads as nothing running.
pub fn remove_service_handle_if_owned(handle: &Path) -> bool {
    let ours = std::fs::read_to_string(handle)
        .ok()
        .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
        .and_then(|value| value.get("pid").and_then(serde_json::Value::as_u64))
        .is_some_and(|pid| pid == u64::from(std::process::id()));
    ours && std::fs::remove_file(handle).is_ok()
}

#[derive(Clone, Debug)]
pub struct CoreConfig {
    pub data_dir: PathBuf,
    /// Loopback origin the per-run MCP URL is built from.
    pub base_url: String,
    /// Where the clone that replaces the shipped snapshot comes from.
    pub workspace_url: String,
    /// The folder of the library snapshot that ships with the app.
    pub library_bundle: Option<PathBuf>,
    /// Release manifest for a server with no desktop shell.
    pub update_manifest: Option<String>,
    /// Whether the packaged desktop app has an update channel; None uses this build's
    /// ORBYN_UPDATE_PUBKEY and ORBYN_UPDATE_ENDPOINT. Tests set it explicitly.
    pub update_channel: Option<bool>,
    pub engines: EngineConfig,
    pub approval_timeout: Duration,
    pub desktop_program: Option<String>,
    pub browser_path: Option<PathBuf>,
    /// Where the ACP registry is read from.
    pub acp_registry_url: String,
    pub browser_headless: bool,
    /// Forces `--in-process-gpu`, which the headless shell gets by itself.
    pub browser_in_process_gpu: bool,
    /// Whether the account may do anything. Ships `Off`.
    pub account_gate: crate::account::AccountGate,
    /// What the account talks to. Ships `None`; the development stand-in exists in
    /// debug builds only.
    pub account_backend: crate::account::AccountBackendKind,
    /// Whether the Crew tools exist. Ships `true` (`ORBYN_CREW_PREVIEW=0` or `=false` opts out).
    pub crew_preview: bool,
    /// Order 4 Slice F1: opt-in CI-recheck wake suppression. Ships `false`
    /// (`ORBYN_CREW_WAKE_SUPPRESSION=1` or `=true` opts in); independent of Crew Preview,
    /// observation and execution policy. Off keeps every wake on today's path.
    pub crew_wake_suppression: bool,
    /// Stable Kernel query keys that use the registered implementation. The compiled default
    /// selects both pilot reads (`crew.briefing.read.v1`, `thread.plan.read.v1`); `*` selects every
    /// registered pilot read; an empty list keeps the original implementations. `ORBYN_KERNEL_READS`
    /// at service start (`legacy`/`0`/`false`/`off` clears it; `registered`/`1`/`true`/`on`/`*` selects all;
    /// a comma list selects exact keys) is the trusted local recovery control, not a user setting.
    pub kernel_reads: Vec<String>,
    /// Explicit `ORBYN_KERNEL_CONTEXT` turn-context selection (`Some(true)` appends ordered
    /// contributor assembly, `Some(false)` keeps legacy context even under a `*` read wildcard).
    /// `None` preserves the read selection: a wildcard or `context.assemble.v1` enables it.
    pub kernel_context: Option<bool>,
    /// Debug builds only: whether the test seam `POST /api/crew/dev/seed-proposal` is registered
    /// (`ORBYN_DEV_SEED_PROPOSALS` at service start). A release build has no field and no route.
    #[cfg(debug_assertions)]
    pub dev_seed_proposals: bool,
    /// Debug builds only: whether the test seam `POST /api/crew/dev/seed-merges` is registered
    /// (`ORBYN_DEV_SEED_MERGES` at service start). A release build has no field and no route.
    #[cfg(debug_assertions)]
    pub dev_seed_merges: bool,
    /// Debug builds only: the length in seconds of a watch's window in place of `every_hours` hours
    /// (`ORBYN_CREW_WATCH_WINDOW_SECS` at service start), so a real-service test need not wait up to an
    /// hour. A release build has no field and ignores the variable.
    #[cfg(debug_assertions)]
    pub crew_watch_window_secs: Option<i64>,
    /// Debug builds only: a local listener that the optional agent-device install downloads from,
    /// so a route test can hold one install open. A release build has no field and no flag.
    #[cfg(debug_assertions)]
    pub dev_agent_device_install_url: Option<String>,
    /// Whether the Code Mode tools (`orbyn_code_search`, `orbyn_code_describe`, `orbyn_code_run`) exist. Ships `true` (`ORBYN_CODE_MODE=0` or `=false` opts out).
    pub code_mode: bool,
    /// Whether the issue routes exist (docs/issues.md). Ships `true` (`ORBYN_ISSUES=0` or `=false` opts out); when off, every issue route answers 404.
    pub issues: bool,
    /// Whether on-demand issue matching routes exist (docs/issues.md). Ships `true` (`ORBYN_ISSUE_MATCHING=0` or `=false` opts out); when off, match routes answer 404 while normal issue flows stay working.
    pub issue_matching: bool,
    /// Whether the multi-repository routes exist (docs/multi-repo.md). Ships `true` (`ORBYN_MULTI_REPO=0` or `=false` opts out); when off, every one answers 404.
    pub multi_repo: bool,
    /// Whether the cross-repository compatibility matrix routes exist (docs/multi-repo.md).
    /// Ships `true` (`ORBYN_REPO_COMPATIBILITY=0` or `=false` opts out); requires `multi_repo`.
    pub repo_compatibility: bool,
    /// How engines map to tiers for the Crew router. `None` is the built-in map (Claude and Codex); an engine
    /// outside the map is a builder only. Settings will fill this in a later slice; tests use it for fake engines.
    pub crew_tiers: Option<crate::crew::RouterConfig>,
    /// Person-owned CI names for forge merging. Empty disables forge merge effects.
    pub crew_merge_required_checks: Vec<String>,
    /// Explicit in-service watch schedule, never publication/merging. None is off; 60s..24h only.
    pub crew_merge_watch_interval: Option<Duration>,
    /// The background listeners' periodic pass (schedule windows due and CI heads watched), behind the Crew Preview
    /// flag. None is off: no pass runs, not even at startup; 60s..24h only.
    pub crew_background_watch_interval: Option<Duration>,
    /// Debug and test builds only: overrides `crew_background_watch_interval` down to milliseconds
    /// (`ORBYN_DEV_BACKGROUND_WATCH_INTERVAL_MS` at service start), so real-service watch tests can
    /// poll in seconds instead of waiting 60s. Release builds have neither field nor env var.
    #[cfg(any(test, debug_assertions))]
    pub dev_background_watch_interval: Option<Duration>,
    /// The approved Counterexamples runner executable, configured by the person or a test.
    /// `None` means execution is unavailable: a run reports blocked and nothing can pass.
    pub counterexamples_runner: Option<crate::crew::counterexamples::CounterexampleRunnerConfig>,
    /// Whether a crew worker's process starts under the restriction (and is refused where
    /// none exists). Ships `true`; only tests of crew logic with fake engines turn it off.
    pub crew_confine_workers: bool,
    /// Whether a writing crew worker runs in its own worktree instead of the lead's checkout
    /// (issue #436). Ships `true`: a writing worker gets `<repo>-wt/crew-<member>` on branch
    /// `crew-<member>` and the protected-file and index-flag baselines are recorded from it.
    pub crew_writer_worktrees: bool,
    /// How long a running worker may go without meaningful progress before the session view
    /// reports it quiet (a configurable review point; never a cancellation). Ships 5 minutes.
    pub crew_quiet_secs: i64,
    /// How long without meaningful progress before a worker may be stuck. Ships 15 minutes.
    pub crew_stall_secs: i64,
    /// How often the lifecycle asks whether automatic cleanup is due. Ships one hour; only a
    /// debug build's `ORBYN_AUTO_CLEANUP_CHECK_MS` shortens it, so a real-service test need not wait.
    pub auto_cleanup_check: Duration,
    /// Where provider config ownership reads and writes Codex and Claude profile files.
    /// `None` uses the person's real home and the provider environment variables; a test
    /// points it at a temporary folder so it never touches real configuration.
    pub provider_home: Option<PathBuf>,
}

impl CoreConfig {
    pub fn new(data_dir: PathBuf, base_url: String) -> Self {
        Self {
            data_dir,
            base_url,
            workspace_url: crate::project::workspace::DEFAULT_LIBRARY_URL.to_owned(),
            library_bundle: None,
            update_manifest: None,
            update_channel: None,
            engines: EngineConfig::default(),
            approval_timeout: DEFAULT_APPROVAL_TIMEOUT,
            desktop_program: None,
            browser_path: None,
            acp_registry_url: crate::agents::acp_registry::REGISTRY_URL.to_owned(),
            browser_headless: false,
            browser_in_process_gpu: false,
            account_gate: crate::account::AccountGate::default(),
            account_backend: crate::account::AccountBackendKind::default(),
            crew_preview: true,
            crew_wake_suppression: false,
            kernel_reads: vec![
                "crew.briefing.read.v1".to_owned(),
                "thread.plan.read.v1".to_owned(),
            ],
            kernel_context: None,
            #[cfg(debug_assertions)]
            dev_seed_proposals: false,
            #[cfg(debug_assertions)]
            dev_seed_merges: false,
            #[cfg(debug_assertions)]
            crew_watch_window_secs: None,
            #[cfg(debug_assertions)]
            dev_agent_device_install_url: None,
            code_mode: true,
            issues: true,
            issue_matching: true,
            multi_repo: true,
            repo_compatibility: true,
            crew_tiers: None,
            crew_merge_required_checks: Vec::new(),
            crew_merge_watch_interval: None,
            crew_background_watch_interval: None,
            #[cfg(any(test, debug_assertions))]
            dev_background_watch_interval: None,
            counterexamples_runner: None,
            crew_confine_workers: true,
            crew_writer_worktrees: true,
            crew_quiet_secs: 5 * 60,
            crew_stall_secs: 15 * 60,
            auto_cleanup_check: Duration::from_secs(60 * 60),
            provider_home: None,
        }
    }

    /// Effective background listener interval: production `60s..=24h` config, or in debug/test
    /// builds the optional `dev_background_watch_interval` override.
    pub fn effective_background_watch_interval(&self) -> Option<Duration> {
        #[cfg(any(test, debug_assertions))]
        if let Some(dev) = self.dev_background_watch_interval {
            return Some(dev);
        }
        self.crew_background_watch_interval
    }
}

#[cfg(test)]
mod tests {
    use super::remove_service_handle_if_owned;
    use crate::testing::TempDir;

    fn handle(dir: &TempDir, body: &str) -> std::path::PathBuf {
        let path = dir.path().join("service.json");
        std::fs::write(&path, body).unwrap();
        path
    }

    #[test]
    fn removes_only_the_handle_that_names_this_process() {
        let dir = TempDir::new();
        let own = handle(
            &dir,
            &format!(
                "{{\"url\":\"http://127.0.0.1:1\",\"pid\":{}}}",
                std::process::id()
            ),
        );
        assert!(remove_service_handle_if_owned(&own));
        assert!(!own.exists());

        // The replacement service's handle outlives the old service's shutdown.
        let other = handle(&dir, "{\"url\":\"http://127.0.0.1:2\",\"pid\":999999}");
        assert!(!remove_service_handle_if_owned(&other));
        assert!(other.exists());

        let malformed = handle(&dir, "{not json");
        assert!(!remove_service_handle_if_owned(&malformed));
        assert!(malformed.exists());

        let missing = dir.path().join("absent.json");
        assert!(!remove_service_handle_if_owned(&missing));
    }
}
