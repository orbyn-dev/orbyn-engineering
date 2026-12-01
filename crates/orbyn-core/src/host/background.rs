//! Background refresh that follows the person's activity profile: provider health
//! and a Git fetch of trusted projects, paced by the stored background settings.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use orbyn_contracts::{BackgroundPause, BackgroundPauseRule, Project, ShellStatus};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::shell::PowerState;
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
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;

    use super::*;
    use crate::{CoreConfig, testing::TempDir};

    fn seconds(profile: Profile, minutes: f64) -> Option<u64> {
        period(profile, minutes).map(|duration| duration.as_secs())
    }

    #[test]
    fn the_profile_scales_a_clamped_period_in_whole_seconds() {
        for (minutes, balanced, saver, performance) in [
            (0.2, Some(60), Some(180), Some(60)),
            (f64::NAN, Some(300), Some(900), Some(150)),
            (5.0, Some(300), Some(900), Some(150)),
            (60.0, Some(3600), Some(10800), Some(1800)),
        ] {
            assert_eq!(seconds(Profile::Balanced, minutes), balanced, "{minutes}");
            assert_eq!(seconds(Profile::Saver, minutes), saver, "{minutes}");
            assert_eq!(
                seconds(Profile::Performance, minutes),
                performance,
                "{minutes}"
            );
        }
        for profile in [Profile::Balanced, Profile::Saver, Profile::Performance] {
            assert_eq!(seconds(profile, 0.0), None, "zero turns the job off");
            assert_eq!(seconds(profile, -5.0), None, "negative turns the job off");
        }
        assert_eq!(seconds(Profile::Performance, 1.0), Some(60));
        assert_eq!(seconds(Profile::Balanced, f64::INFINITY), Some(300));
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
    fn the_pause_truth_table_covers_every_profile_and_power_state() {
        // Balanced, Saver, Performance. Every profile pauses on lock; only Saver
        // also pauses on battery or in low power.
        let table = [
            (
                PowerState {
                    locked: false,
                    on_battery: false,
                    low_power: false,
                },
                [false, false, false],
            ),
            (
                PowerState {
                    locked: false,
                    on_battery: true,
                    low_power: false,
                },
                [false, true, false],
            ),
            (
                PowerState {
                    locked: false,
                    on_battery: false,
                    low_power: true,
                },
                [false, true, false],
            ),
            (
                PowerState {
                    locked: false,
                    on_battery: true,
                    low_power: true,
                },
                [false, true, false],
            ),
            (
                PowerState {
                    locked: true,
                    on_battery: false,
                    low_power: false,
                },
                [true, true, true],
            ),
            (
                PowerState {
                    locked: true,
                    on_battery: true,
                    low_power: false,
                },
                [true, true, true],
            ),
            (
                PowerState {
                    locked: true,
                    on_battery: false,
                    low_power: true,
                },
                [true, true, true],
            ),
            (
                PowerState {
                    locked: true,
                    on_battery: true,
                    low_power: true,
                },
                [true, true, true],
            ),
        ];
        for (power, expected) in table {
            for (profile, want) in [Profile::Balanced, Profile::Saver, Profile::Performance]
                .into_iter()
                .zip(expected)
            {
                assert_eq!(paused(profile, power), want, "{profile:?} {power:?}");
            }
        }
    }

    #[test]
    fn each_pause_rule_is_named_and_lock_comes_first() {
        let unlocked = PowerState::default();
        assert_eq!(pause_rule(Profile::Saver, unlocked), None);
        assert_eq!(
            pause_rule(
                Profile::Balanced,
                PowerState {
                    locked: true,
                    ..unlocked
                }
            ),
            Some(BackgroundPauseRule::ScreenLocked)
        );
        assert_eq!(
            pause_rule(
                Profile::Saver,
                PowerState {
                    on_battery: true,
                    ..unlocked
                }
            ),
            Some(BackgroundPauseRule::OnBattery)
        );
        assert_eq!(
            pause_rule(
                Profile::Saver,
                PowerState {
                    low_power: true,
                    ..unlocked
                }
            ),
            Some(BackgroundPauseRule::LowPower)
        );
        // Battery comes before low power, and the screen lock wins over both.
        assert_eq!(
            pause_rule(
                Profile::Saver,
                PowerState {
                    on_battery: true,
                    low_power: true,
                    ..unlocked
                }
            ),
            Some(BackgroundPauseRule::OnBattery)
        );
        assert_eq!(
            pause_rule(
                Profile::Saver,
                PowerState {
                    locked: true,
                    on_battery: true,
                    low_power: true,
                }
            ),
            Some(BackgroundPauseRule::ScreenLocked)
        );
    }

    #[test]
    fn balanced_and_performance_never_pause_on_battery_or_low_power() {
        for profile in [Profile::Balanced, Profile::Performance] {
            for power in [
                PowerState {
                    on_battery: true,
                    ..PowerState::default()
                },
                PowerState {
                    low_power: true,
                    ..PowerState::default()
                },
                PowerState {
                    on_battery: true,
                    low_power: true,
                    ..PowerState::default()
                },
            ] {
                assert_eq!(pause_rule(profile, power), None, "{profile:?} {power:?}");
                assert!(!paused(profile, power), "{profile:?} {power:?}");
            }
        }
    }

    #[test]
    fn a_profile_names_itself_as_it_is_stored() {
        assert_eq!(Profile::Balanced.as_str(), "balanced");
        assert_eq!(Profile::Saver.as_str(), "saver");
        assert_eq!(Profile::Performance.as_str(), "performance");
    }

    #[test]
    fn shell_status_reports_the_stored_profile_and_the_power_rule() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();

        assert_eq!(core.shell_status().background, BackgroundPause::default());

        core.set_preferences(
            None,
            &BTreeMap::from([("background_activity_profile".into(), json!("saver"))]),
        )
        .unwrap();
        assert!(core.shell.on_line(r#"{"type":"power","on_battery":true}"#));
        assert_eq!(
            core.shell_status().background,
            BackgroundPause {
                paused: true,
                rule: Some(BackgroundPauseRule::OnBattery),
                profile: "saver".into(),
            }
        );

        assert!(
            core.shell
                .on_line(r#"{"type":"power","locked":true,"on_battery":true}"#)
        );
        assert_eq!(
            core.shell_status().background.rule,
            Some(BackgroundPauseRule::ScreenLocked)
        );

        assert!(core.shell.on_line(r#"{"type":"power"}"#));
        let background = core.shell_status().background;
        assert!(!background.paused);
        assert_eq!(background.rule, None);
        assert_eq!(background.profile, "saver");
    }

    #[test]
    fn an_off_period_skips_the_pass() {
        assert!(!should_run(Wait::Off));
        assert!(!should_run(Wait::Stop));
        assert!(should_run(Wait::Due));
    }

    #[test]
    fn the_fetch_argv_and_environment_are_exact() {
        assert_eq!(
            fetch_args(),
            vec![
                "-c",
                "protocol.ext.allow=never",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.hooksPath=/dev/null",
                "fetch",
                "--no-tags",
                "--no-recurse-submodules",
                "--quiet",
                "origin",
            ]
        );
        let args = fetch_args();
        assert!(args.contains(&"protocol.ext.allow=never"));
        assert!(args.contains(&"--no-recurse-submodules"));
        assert_eq!(args.last().copied(), Some("origin"));
        assert_eq!(
            fetch_env(),
            [("GIT_TERMINAL_PROMPT", "0"), ("GCM_INTERACTIVE", "never"),]
        );
        assert!(!fetch_env().iter().any(|(key, _)| *key == "GIT_ASKPASS"));
        assert!(!fetch_env().iter().any(|(key, _)| *key == "GIT_SSH_COMMAND"));
    }

    #[test]
    fn fetch_notes_never_carry_the_remote_or_stderr() {
        assert_eq!(fetch_note(&FetchOutcome::Done), "background git fetch done");
        assert_eq!(
            fetch_note(&FetchOutcome::Failed(Some(128))),
            "background git fetch failed with exit code 128"
        );
        assert_eq!(
            fetch_note(&FetchOutcome::Failed(None)),
            "background git fetch failed without an exit code"
        );
        assert_eq!(
            fetch_note(&FetchOutcome::TimedOut),
            "background git fetch timed out"
        );
        assert_eq!(
            fetch_note(&FetchOutcome::NotRun),
            "background git fetch could not run"
        );
        for outcome in [
            FetchOutcome::Done,
            FetchOutcome::Failed(Some(128)),
            FetchOutcome::Failed(None),
            FetchOutcome::TimedOut,
            FetchOutcome::NotRun,
        ] {
            let note = fetch_note(&outcome).to_lowercase();
            for secret in ["http", "token", "@"] {
                assert!(!note.contains(secret), "{outcome:?}: {note}");
            }
        }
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

    fn make_repo(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::create_dir_all(&path).unwrap();
        run_git(&path, &["init", "--quiet"]);
        path
    }

    fn project(path: &Path, trusted: bool) -> Project {
        serde_json::from_value(json!({
            "id": "p",
            "name": "p",
            "path": path.to_string_lossy().to_string(),
            "trusted": trusted,
            "is_git": true,
            "created_at": "2024-01-01T00:00:00Z",
        }))
        .unwrap()
    }

    #[test]
    fn only_trusted_git_repositories_are_fetch_targets() {
        if !git_available() {
            return;
        }
        let dir = TempDir::new();
        let trusted = make_repo(dir.path(), "trusted");
        let untrusted = make_repo(dir.path(), "untrusted");
        let plain = dir.path().join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        let projects = [
            project(&untrusted, false),
            project(&trusted, true),
            project(&plain, true),
        ];
        assert_eq!(fetch_targets(&projects), vec![trusted]);
    }

    #[test]
    fn the_fetch_timeout_is_bounded_and_target_order_is_stable() {
        assert!(FETCH_TIMEOUT <= Duration::from_secs(60));
        if !git_available() {
            return;
        }
        let dir = TempDir::new();
        let first = make_repo(dir.path(), "first");
        let second = make_repo(dir.path(), "second");
        let projects = [project(&second, true), project(&first, true)];
        assert_eq!(fetch_targets(&projects), vec![second, first]);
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
    async fn fetch_origin_moves_origin_main_and_a_repo_without_a_remote_fails() {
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
        assert_eq!(fetch_origin(&clone).await, FetchOutcome::Done);
        assert_eq!(revision(&clone, "origin/main"), pushed);

        let plain = dir.path().join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        run_git(&plain, &["init", "--quiet"]);
        let outcome = fetch_origin(&plain).await;
        assert!(matches!(outcome, FetchOutcome::Failed(_)), "{outcome:?}");
    }
}
