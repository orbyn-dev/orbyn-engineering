//! Background refresh that follows the person's activity profile: provider health
//! and a Git fetch of trusted projects, paced by the stored background settings.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use orbyn_contracts::{BackgroundPause, BackgroundPauseRule, Project, ShellStatus};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use crate::app::Core;
use crate::host::shell::PowerState;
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
/// Repository settings that could run a program or use a transport helper.
const SAFE_GIT: [&str; 6] = [
    "-c",
    "protocol.ext.allow=never",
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

    /// The name the stored setting uses for this profile.
    pub fn as_str(self) -> &'static str {
        match self {
            Profile::Balanced => "balanced",
            Profile::Saver => "saver",
            Profile::Performance => "performance",
        }
    }
}

/// The time between two background passes for `minutes` at `profile`. Zero or a
/// negative finite number turns the job off; non-finite minutes read as five; values
/// between zero and one clamp to one. The result is whole seconds.
pub fn period(profile: Profile, minutes: f64) -> Option<Duration> {
    let minutes = if !minutes.is_finite() {
        5.0
    } else if minutes <= 0.0 {
        return None;
    } else {
        minutes.max(1.0)
    };
    let seconds = match profile {
        Profile::Saver => minutes * 180.0,
        Profile::Balanced => minutes * 60.0,
        // A performance refresh is twice as often, but never more than once a minute.
        Profile::Performance => (minutes * 30.0).max(60.0),
    };
    Some(Duration::from_secs(seconds as u64))
}

/// The rule that pauses background work now, or none when it may run. The screen lock
/// comes first because it pauses every profile; only Saver also pauses on battery or
/// in low power, because those are the conditions its slower cadence exists for.
pub fn pause_rule(profile: Profile, power: PowerState) -> Option<BackgroundPauseRule> {
    if power.locked {
        Some(BackgroundPauseRule::ScreenLocked)
    } else if profile == Profile::Saver && power.on_battery {
        Some(BackgroundPauseRule::OnBattery)
    } else if profile == Profile::Saver && power.low_power {
        Some(BackgroundPauseRule::LowPower)
    } else {
        None
    }
}

/// Whether background work steps aside for the machine's power state. Every profile
/// pauses while the screen is locked; only Saver also pauses on battery or in low
/// power, because those are the conditions its slower cadence exists for.
pub fn paused(profile: Profile, power: PowerState) -> bool {
    pause_rule(profile, power).is_some()
}

/// Why a background loop is about to do another pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Wait {
    Stop,
    Off,
    Due,
}

/// Only a due pass runs work; an off period skips it and a stop ends the loop.
fn should_run(wait: Wait) -> bool {
    wait == Wait::Due
}

/// What one project's fetch did. It carries no output, so a remote URL or any
/// stderr text can never reach a log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FetchOutcome {
    Done,
    Failed(Option<i32>),
    TimedOut,
    NotRun,
}

/// The one safe sentence a failed background fetch logs: a fixed phrase and, for a
/// failed command, its exit code.
fn fetch_note(outcome: &FetchOutcome) -> String {
    match outcome {
        FetchOutcome::Done => "background git fetch done".into(),
        FetchOutcome::Failed(Some(code)) => {
            format!("background git fetch failed with exit code {code}")
        }
        FetchOutcome::Failed(None) => "background git fetch failed without an exit code".into(),
        FetchOutcome::TimedOut => "background git fetch timed out".into(),
        FetchOutcome::NotRun => "background git fetch could not run".into(),
    }
}

/// The exact hardened arguments of one background fetch.
pub(super) fn fetch_args() -> Vec<&'static str> {
    let mut args = SAFE_GIT.to_vec();
    args.extend([
        "fetch",
        "--no-tags",
        "--no-recurse-submodules",
        "--quiet",
        "origin",
    ]);
    args
}

/// The exact environment of one background fetch: no prompt, no interactive
/// credential manager, and no GIT_ASKPASS or GIT_SSH_COMMAND override.
pub(super) fn fetch_env() -> [(&'static str, &'static str); 2] {
    [("GIT_TERMINAL_PROMPT", "0"), ("GCM_INTERACTIVE", "never")]
}

/// The trusted Git repositories among `projects`, in their given order. Whether an
/// origin remote exists is asked separately, because that needs a process.
fn fetch_targets(projects: &[Project]) -> Vec<PathBuf> {
    projects
        .iter()
        .filter(|project| project.trusted)
        .map(|project| PathBuf::from(&project.path))
        .filter(|path| git::is_git_repo(path))
        .collect()
}

impl Core {
    /// Runs the provider-health and Git-fetch refreshes until `stop` fires. Both
    /// wait one full period before their first pass, skip a pass while the shell
    /// reports a pause, and a period of zero leaves that job off.
    pub async fn run_background_refresh(&self, stop: CancellationToken) {
        tokio::join!(
            self.provider_health_loop(stop.clone()),
            self.git_fetch_loop(stop),
        );
    }

    /// The state at this moment: the profile can change between passes, and so can
    /// the shell's report of the screen and the power source.
    fn background_paused(&self) -> bool {
        paused(
            Profile::from_value(&self.background_setting(PROFILE_SETTING)),
            self.shell.power(),
        )
    }

    /// What a window shows about background work right now: the stored profile and
    /// whether it pauses, and by which rule.
    pub fn shell_status(&self) -> ShellStatus {
        let profile = Profile::from_value(&self.background_setting(PROFILE_SETTING));
        let rule = pause_rule(profile, self.shell.power());
        let mut status = self.shell.status();
        status.background = BackgroundPause {
            paused: rule.is_some(),
            rule,
            profile: profile.as_str().to_owned(),
        };
        status
    }

    async fn provider_health_loop(&self, stop: CancellationToken) {
        loop {
            let wait = self.sleep_until_next(PROVIDER_HEALTH_SETTING, &stop).await;
            if wait == Wait::Stop {
                return;
            }
            if !should_run(wait) {
                continue;
            }
            if self.background_paused() {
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

    /// Fetches run one at a time: each `fetch_origin` is awaited before the next
    /// target starts.
    async fn git_fetch_loop(&self, stop: CancellationToken) {
        loop {
            let wait = self.sleep_until_next(GIT_FETCH_SETTING, &stop).await;
            if wait == Wait::Stop {
                return;
            }
            if !should_run(wait) {
                continue;
            }
            if self.background_paused() {
                continue;
            }
            let projects = match self.store.list_projects() {
                Ok(projects) => projects,
                Err(error) => {
                    tracing::debug!(%error, "could not list projects for a background fetch");
                    continue;
                }
            };
            for path in fetch_targets(&projects) {
                if stop.is_cancelled() {
                    return;
                }
                // The screen or power source can change while this pass is walking
                // the projects, so check again before every fetch.
                if self.background_paused() {
                    continue;
                }
                let origin = tokio::select! {
                    () = stop.cancelled() => return,
                    origin = has_origin(&path) => origin,
                };
                if !origin {
                    continue;
                }
                let outcome = tokio::select! {
                    () = stop.cancelled() => return,
                    outcome = fetch_origin(&path) => outcome,
                };
                if outcome != FetchOutcome::Done {
                    tracing::debug!("{}", fetch_note(&outcome));
                }
            }
        }
    }

    /// Sleeps one freshly computed period, in steps short enough to notice `stop`
    /// and a changed setting. `Wait::Off` means the job is off; `Wait::Stop` means
    /// the loop must end.
    async fn sleep_until_next(&self, key: &str, stop: &CancellationToken) -> Wait {
        let mut target = self.background_period(key);
        let mut left = target.unwrap_or(MAX_SLEEP);
        loop {
            let step = left.min(MAX_SLEEP);
            tokio::select! {
                () = stop.cancelled() => return Wait::Stop,
                () = tokio::time::sleep(step) => {}
            }
            left = left.saturating_sub(step);
            // A changed setting starts a fresh period, so a new cadence does not
            // have to wait out the old one.
            let fresh = self.background_period(key);
            match (target, fresh) {
                (None, _) | (Some(_), None) => return Wait::Off,
                (Some(old), Some(new)) if old != new => {
                    target = Some(new);
                    left = new;
                }
                (Some(_), Some(_)) => {}
            }
            if left.is_zero() {
                return Wait::Due;
            }
        }
    }

    fn background_period(&self, key: &str) -> Option<Duration> {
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
        .envs(fetch_env())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    matches!(
        tokio::time::timeout(FETCH_TIMEOUT, command.status()).await,
        Ok(Ok(status)) if status.success()
    )
}

/// Fetches `origin` for one project, quietly and without tags. The outcome carries
/// no captured output, so stderr is never read.
async fn fetch_origin(path: &Path) -> FetchOutcome {
    let mut command = git::command(path);
    command
        .args(fetch_args())
        .envs(fetch_env())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    match tokio::time::timeout(FETCH_TIMEOUT, command.status()).await {
        Ok(Ok(status)) if status.success() => FetchOutcome::Done,
        Ok(Ok(status)) => FetchOutcome::Failed(status.code()),
        Ok(Err(_)) => FetchOutcome::NotRun,
        Err(_) => FetchOutcome::TimedOut,
    }
}

#[cfg(test)]
mod tests;
