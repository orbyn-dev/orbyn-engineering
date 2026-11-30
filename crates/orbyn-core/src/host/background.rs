//! Background refresh that follows the person's activity profile: provider health
//! and a Git fetch of trusted projects, paced by the stored background settings.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::app::Core;
use crate::source_control::git;

const PROFILE_SETTING: &str = "background_activity_profile";
const PROVIDER_HEALTH_SETTING: &str = "provider_health_refresh_minutes";
const GIT_FETCH_SETTING: &str = "automatic_git_fetch_minutes";

/// The setting's default when it cannot be read.
const DEFAULT_MINUTES: f64 = 5.0;
/// How long one fetch may take before it is dropped.
const FETCH_TIMEOUT: Duration = Duration::from_secs(60);
/// The longest single sleep, so a changed setting or a stop is noticed promptly.
const MAX_SLEEP: Duration = Duration::from_secs(30);
/// Repository settings that could run a program during a fetch.
const SAFE_GIT: [&str; 4] = [
    "-c",
    "core.fsmonitor=false",
    "-c",
    "core.hooksPath=/dev/null",
];

/// How much a background refresh is slowed down or sped up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Profile {
    #[default]
    Balanced,
    Saver,
    Performance,
}

impl Profile {
    /// The stored profile. An unknown or non-string value reads as balanced.
    pub fn from_value(value: &Value) -> Profile {
        match value.as_str() {
            Some("saver") => Profile::Saver,
            Some("performance") => Profile::Performance,
            _ => Profile::Balanced,
        }
    }
}

/// The time between two background passes for `minutes` at `profile`. Minutes are
/// at least one (non-finite reads as five), and the result is whole seconds.
pub fn period(profile: Profile, minutes: f64) -> Duration {
    let minutes = if minutes.is_finite() {
        minutes.max(1.0)
    } else {
        5.0
    };
    let seconds = match profile {
        Profile::Saver => minutes * 180.0,
        Profile::Balanced => minutes * 60.0,
        // A performance refresh is twice as often, but never more than once a minute.
        Profile::Performance => (minutes * 30.0).max(60.0),
    };
    Duration::from_secs(seconds as u64)
}

/// The gate a later desktop-shell change drives for lock, battery and low-power
/// pauses. Nothing sets it yet: every caller uses the default, unpaused gate. It
/// lives with its owner rather than in a global, so only that owner can pause it.
#[derive(Clone, Default)]
pub struct Pause(Arc<AtomicBool>);

impl Pause {
    pub fn is_paused(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    pub fn set(&self, paused: bool) {
        self.0.store(paused, Ordering::SeqCst);
    }
}

impl Core {
    /// Runs the background refreshes until `stop` fires, with nothing pausing them.
    pub async fn run_background_refresh(&self, stop: CancellationToken) {
        self.run_background_refresh_with(stop, Pause::default())
            .await;
    }

    /// Runs the provider-health and Git-fetch refreshes until `stop` fires. Both
    /// wait one full period before their first pass. `pause` skips a pass while set.
    pub async fn run_background_refresh_with(&self, stop: CancellationToken, pause: Pause) {
        tokio::join!(
            self.provider_health_loop(stop.clone(), pause.clone()),
            self.git_fetch_loop(stop, pause),
        );
    }

    async fn provider_health_loop(&self, stop: CancellationToken, pause: Pause) {
        loop {
            if !self.sleep_until_next(PROVIDER_HEALTH_SETTING, &stop).await {
                return;
            }
            if pause.is_paused() {
                continue;
            }
            tokio::select! {
                () = stop.cancelled() => return,
                refreshed = self.engines.statuses(true) => {
                    if let Err(error) = refreshed {
                        tracing::debug!(%error, "could not refresh provider health");
                    }
                }
            }
        }
    }

    async fn git_fetch_loop(&self, stop: CancellationToken, pause: Pause) {
        loop {
            if !self.sleep_until_next(GIT_FETCH_SETTING, &stop).await {
                return;
            }
            if pause.is_paused() {
                continue;
            }
            let projects = match self.store.list_projects() {
                Ok(projects) => projects,
                Err(error) => {
                    tracing::debug!(%error, "could not list projects for a background fetch");
                    continue;
                }
            };
            for project in projects {
                if stop.is_cancelled() {
                    return;
                }
                // The pause can be set while this pass is walking the projects, so
                // check it again before every fetch.
                if pause.is_paused() {
                    continue;
                }
                if !project.trusted {
                    continue;
                }
                let path = Path::new(&project.path);
                if !git::is_git_repo(path) {
                    continue;
                }
                let origin = tokio::select! {
                    () = stop.cancelled() => return,
                    origin = has_origin(path) => origin,
                };
                if !origin {
                    continue;
                }
                tokio::select! {
                    () = stop.cancelled() => return,
                    _ = fetch_origin(path) => {}
                }
            }
        }
    }

    /// Sleeps one freshly computed period, in steps short enough to notice `stop`
    /// and a changed setting. False means `stop` fired.
    async fn sleep_until_next(&self, key: &str, stop: &CancellationToken) -> bool {
        let mut target = self.background_period(key);
        let mut left = target;
        while !left.is_zero() {
            let step = left.min(MAX_SLEEP);
            tokio::select! {
                () = stop.cancelled() => return false,
                () = tokio::time::sleep(step) => {}
            }
            left = left.saturating_sub(step);
            // A changed setting starts a fresh period, so a new cadence does not
            // have to wait out the old one.
            let fresh = self.background_period(key);
            if fresh != target {
                target = fresh;
                left = fresh;
            }
        }
        true
    }

    fn background_period(&self, key: &str) -> Duration {
        period(
            Profile::from_value(&self.background_setting(PROFILE_SETTING)),
            self.background_setting(key)
                .as_f64()
                .unwrap_or(DEFAULT_MINUTES),
        )
    }

    fn background_setting(&self, key: &str) -> Value {
        match self.preference(key, None) {
            Ok(value) => value,
            Err(error) => {
                tracing::debug!(%error, "could not read a background setting");
                Value::Null
            }
        }
    }
}

/// Whether `path` has a remote named `origin`, without running anything from the
/// repository's config.
async fn has_origin(path: &Path) -> bool {
    let mut command = git::command(path);
    command
        .args(SAFE_GIT)
        .args(["remote", "get-url", "origin"])
        .env("GIT_TERMINAL_PROMPT", "0");
    matches!(
        tokio::time::timeout(FETCH_TIMEOUT, command.output()).await,
        Ok(Ok(output)) if output.status.success()
    )
}

/// Fetches `origin` for one project, quietly and without tags. False is logged for
/// the caller's own diagnostics and is never surfaced to a person.
async fn fetch_origin(path: &Path) -> bool {
    let mut command = git::command(path);
    command
        .args(SAFE_GIT)
        .args(["fetch", "--no-tags", "--quiet", "origin"])
        .env("GIT_TERMINAL_PROMPT", "0");
    match tokio::time::timeout(FETCH_TIMEOUT, command.output()).await {
        Ok(Ok(output)) if output.status.success() => true,
        Ok(Ok(output)) => {
            tracing::debug!(status = ?output.status.code(), "a background git fetch failed");
            false
        }
        Ok(Err(error)) => {
            tracing::debug!(%error, "could not run a background git fetch");
            false
        }
        Err(_) => {
            tracing::debug!("a background git fetch timed out");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::TempDir;
    use serde_json::json;

    fn seconds(profile: Profile, minutes: f64) -> u64 {
        period(profile, minutes).as_secs()
    }

    #[test]
    fn the_profile_scales_a_clamped_period_in_whole_seconds() {
        for (minutes, balanced, saver, performance) in [
            (0.0, 60, 180, 60),
            (0.2, 60, 180, 60),
            (f64::NAN, 300, 900, 150),
            (5.0, 300, 900, 150),
            (60.0, 3600, 10800, 1800),
        ] {
            assert_eq!(seconds(Profile::Balanced, minutes), balanced, "{minutes}");
            assert_eq!(seconds(Profile::Saver, minutes), saver, "{minutes}");
            assert_eq!(
                seconds(Profile::Performance, minutes),
                performance,
                "{minutes}"
            );
        }
        assert_eq!(seconds(Profile::Performance, 1.0), 60);
        assert_eq!(seconds(Profile::Balanced, f64::INFINITY), 300);
    }

    #[test]
    fn an_unknown_profile_reads_as_balanced() {
        assert_eq!(Profile::from_value(&json!("balanced")), Profile::Balanced);
        assert_eq!(Profile::from_value(&json!("saver")), Profile::Saver);
        assert_eq!(
            Profile::from_value(&json!("performance")),
            Profile::Performance
        );
        for value in [json!("unknown"), json!(""), json!(5), Value::Null] {
            assert_eq!(Profile::from_value(&value), Profile::Balanced, "{value}");
        }
    }

    #[test]
    fn the_pause_gate_toggles_and_clones_keep_the_same_state() {
        let pause = Pause::default();
        assert!(!pause.is_paused());
        pause.set(true);
        assert!(pause.is_paused());
        assert!(pause.clone().is_paused());
        pause.set(false);
        assert!(!pause.is_paused());
    }

    fn git_available() -> bool {
        std::process::Command::new("git")
            .arg("--version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    fn run_git(cwd: &Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .args(args)
            .current_dir(cwd)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .expect("git is installed");
        assert!(status.success(), "git {args:?}");
    }

    fn configure(repo: &Path) {
        run_git(repo, &["config", "user.name", "Test"]);
        run_git(repo, &["config", "user.email", "test@example.com"]);
        run_git(repo, &["config", "commit.gpgsign", "false"]);
    }

    fn revision(repo: &Path, reference: &str) -> String {
        let output = std::process::Command::new("git")
            .args(["rev-parse", reference])
            .current_dir(repo)
            .output()
            .expect("git is installed");
        assert!(output.status.success(), "git rev-parse {reference}");
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    #[tokio::test]
    async fn fetch_origin_moves_origin_main_and_a_repo_without_a_remote_is_false() {
        if !git_available() {
            return;
        }
        // No tempfile dev-dependency here: TempDir is the workspace's own
        // std::env::temp_dir guard and removes the folder when it drops.
        let dir = TempDir::new();
        run_git(dir.path(), &["init", "--bare", "--quiet", "bare.git"]);
        run_git(dir.path(), &["clone", "--quiet", "bare.git", "clone"]);
        let clone = dir.path().join("clone");
        configure(&clone);
        std::fs::write(clone.join("one.txt"), "one\n").unwrap();
        run_git(&clone, &["add", "one.txt"]);
        run_git(&clone, &["commit", "--quiet", "-m", "one"]);
        run_git(&clone, &["branch", "-M", "main"]);
        run_git(
            &clone,
            &["push", "--quiet", "--set-upstream", "origin", "main"],
        );

        run_git(dir.path(), &["clone", "--quiet", "bare.git", "publisher"]);
        let publisher = dir.path().join("publisher");
        configure(&publisher);
        run_git(
            &publisher,
            &["checkout", "--quiet", "-B", "main", "origin/main"],
        );
        std::fs::write(publisher.join("two.txt"), "two\n").unwrap();
        run_git(&publisher, &["add", "two.txt"]);
        run_git(&publisher, &["commit", "--quiet", "-m", "two"]);
        run_git(&publisher, &["push", "--quiet", "origin", "main"]);

        let pushed = revision(&publisher, "HEAD");
        assert_ne!(revision(&clone, "origin/main"), pushed);
        assert!(fetch_origin(&clone).await);
        assert_eq!(revision(&clone, "origin/main"), pushed);

        let plain = dir.path().join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        run_git(&plain, &["init", "--quiet"]);
        assert!(!fetch_origin(&plain).await);
    }
}
