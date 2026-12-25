use std::time::Duration;

use orbyn_contracts::{
    ComputerUseConfig, DatabaseStorage, Diagnostics, OtlpResult, ResetAppResult, VoiceConfig,
};

use crate::app::Core;
use crate::error::{CoreError, Result};

const REPAIR_THRESHOLD: u64 = 1024 * 1024 * 1024;
const OTLP_TIMEOUT: Duration = Duration::from_secs(5);

/// A diagnostic tests exactly the entered endpoint, without implicit credentials.
pub(super) fn otlp_endpoint(value: &str) -> Option<reqwest::Url> {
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

    /// Read-only dry-run of eligible old tool-call payloads older than `retention_days`.
    pub fn preview_storage_hygiene(
        &self,
        retention_days: u32,
    ) -> Result<orbyn_store::ToolCallHygieneReport> {
        let now_iso = crate::util::now();
        self.store
            .preview_tool_call_hygiene(retention_days, &now_iso)
    }

    /// Prunes old tool-call payloads older than `retention_days` on settled threads,
    /// or previews without deleting when `dry_run` is true.
    pub fn prune_storage_hygiene(
        &self,
        retention_days: u32,
        dry_run: bool,
    ) -> Result<orbyn_store::ToolCallHygieneReport> {
        let now_iso = crate::util::now();
        if dry_run {
            self.store
                .preview_tool_call_hygiene(retention_days, &now_iso)
        } else {
            self.store.prune_old_tool_calls(retention_days, &now_iso)
        }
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

        // Stop any active Streaming Voice capture before cancelling runs so live transcripts
        // cannot admit new turns while resetting.
        let _ = self.voice.cancel();
        self.voice.stop_tts();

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

        // Persist disabled voice and Computer Use configs so concurrent API calls cannot
        // restart capture or start new computer actions before `reset_in_place`, then stop
        // any live voice session and wait for in-flight computer actions to finish.
        self.store.save_voice_config(&VoiceConfig::default())?;
        let _ = self.voice.cancel();
        self.voice.stop_tts();
        self.set_computer_use_config(ComputerUseConfig::default())?;
        self.computer.wait_for_idle().await;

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
        self.vault.clear_cached_key();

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
}
