use std::collections::BTreeMap;

use serde_json::json;

use super::*;
use crate::{
    CoreConfig,
    testing::{TempDir, run_git},
};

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
