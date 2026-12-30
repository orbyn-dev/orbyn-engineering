//! Bounded disposable Git checkout replay runtime for Engineering Time Machine.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use orbyn_contracts::TimeMachineVerifyProfile;
use orbyn_crew::time_machine::{MAX_REPLAY_COMMITS, TimeMachineReport};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::project::workspace::remove_path_no_follow;
use crate::redaction::{Redactor, find_secret};
use crate::util::new_id;

mod adapter;
mod git;
mod replay;
#[cfg(test)]
mod tests;
mod verify;
#[cfg(test)]
mod verify_tests;

pub use adapter::{
    AUTONOMOUS_REPLAY_MAX_COMMITS, AUTONOMOUS_REPLAY_TIMEOUT_MS, DEFAULT_REPLAY_MAX_COMMITS,
    DEFAULT_REPLAY_TIMEOUT_MS, MAX_REPLAY_TIMEOUT_MS, plan_regression_replay_trigger,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DisposableReplayRequest {
    pub target_commit: String,
    pub max_commits: u32,
    pub timeout_secs: u64,
    #[serde(default)]
    pub verify_profile: Option<TimeMachineVerifyProfile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DisposableReplayReport {
    #[serde(flatten)]
    pub summary: TimeMachineReport,
    pub head_commit_id: String,
    pub temp_checkout_path: PathBuf,
    pub replayed_clean_files: Vec<String>,
    pub surviving_tree_paths: Vec<String>,
    pub conflict_hunks: BTreeMap<String, String>,
    pub direct_revert_clean: bool,
    pub direct_revert_conflicts: Vec<String>,
}

pub(crate) struct TempCheckoutDir(PathBuf);

impl TempCheckoutDir {
    pub(crate) fn create() -> Result<Self> {
        let p = std::env::temp_dir().join(format!("orbyn-tm-{}", new_id()));
        std::fs::create_dir_all(&p)?;
        Ok(Self(p))
    }
    pub(crate) fn clone_path(&self) -> PathBuf {
        self.0.join("checkout")
    }
}
impl Drop for TempCheckoutDir {
    fn drop(&mut self) {
        for _ in 0..3 {
            if remove_path_no_follow(&self.0).is_ok() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

pub(super) fn valid_target(raw: &str) -> Result<&str> {
    let t = raw.trim();
    let ok = t
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b));
    let bad = t.is_empty()
        || t.len() > 256
        || t.starts_with(['-', '/'])
        || t.ends_with(['/', '.'])
        || t.ends_with(".lock")
        || t.contains("..")
        || raw.chars().any(char::is_control)
        || !ok;
    let sec =
        find_secret(&serde_json::json!(t)).is_some() || !Redactor::locked().spans(t).is_empty();
    if bad || sec {
        Err(CoreError::Invalid("Invalid target_commit.".into()))
    } else {
        Ok(t)
    }
}

impl Core {
    /// Replays `<target_commit>~1..HEAD` in a disposable clone without mutating source.
    pub async fn replay_alternative_history(
        &self,
        project_id: &str,
        req: DisposableReplayRequest,
        mut cancel: watch::Receiver<bool>,
    ) -> Result<DisposableReplayReport> {
        self.crew_preview_only()?;
        let p = self.store.project(project_id)?;
        if !p.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        if !p.is_git {
            return Err(CoreError::NotGit("Git project required.".into()));
        }
        let t = valid_target(&req.target_commit)?;
        if req.max_commits == 0
            || req.max_commits > MAX_REPLAY_COMMITS as u32
            || req.timeout_secs == 0
        {
            return Err(CoreError::Invalid("Invalid replay limits.".into()));
        }
        let temp = TempCheckoutDir::create()?;
        let dst = temp.clone_path();
        replay::run(
            Path::new(&p.path),
            &dst,
            t,
            "HEAD",
            (
                req.max_commits,
                Duration::from_secs(req.timeout_secs.min(600)),
                req.verify_profile.unwrap_or(TimeMachineVerifyProfile::None),
            ),
            &mut cancel,
        )
        .await
    }
}
