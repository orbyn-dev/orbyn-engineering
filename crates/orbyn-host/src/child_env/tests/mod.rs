use std::ffi::OsString;
use std::process::Command;

use super::plan::{apply, name_of, terminal_plan};
use super::*;

mod login_path;
mod plan_tests;

pub(super) fn vars(list: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
    list.iter()
        .map(|(name, value)| ((*name).into(), (*value).into()))
        .collect()
}

pub(super) fn removed(changes: &EnvPlan) -> Vec<String> {
    changes.remove.iter().map(|name| name_of(name)).collect()
}

// ---- account material never reaches a child (account-threat-model control 2) ----

/// A value nobody could guess and no source file holds.
fn canary(label: &str) -> String {
    format!("{label}-{}", ulid::Ulid::generate())
}

/// Every reserved name and prefix, as a name a person could have set, with the spellings a case-blind
/// system (Windows) or a careless script would give it.
fn reserved() -> Vec<String> {
    let mut names = Vec::new();
    for base in [
        "ORBYN_ACCOUNT_PASSWORD",
        "ORBYN_ACCOUNT_",
        "ORBYN_ACCOUNT_SESSION_TOKEN",
        "ORBYN_DEVICE_KEYS",
        "ORBYN_DEVICE_",
        "ORBYN_KEYSTORE_URL",
        "ORBYN_KEYSTORE_",
        "ORBYN_VAULT_KEY",
        "ORBYN_SESSION_TOKEN",
        "ORBYN_SERVICE_TOKEN",
        "ORBYN_PASSWORD",
        "ORBYN_AUTH_SETUP",
    ] {
        names.push(base.to_owned());
        names.push(base.to_ascii_lowercase());
        let mixed: String = base
            .chars()
            .enumerate()
            .map(|(i, c)| {
                if i % 2 == 0 {
                    c
                } else {
                    c.to_ascii_lowercase()
                }
            })
            .collect();
        names.push(mixed);
    }
    names
}

/// What must stay: a person's own variables, names that only look like a reserved one, and the
/// ones Orbyn itself passes on.
const KEPT: &[&str] = &[
    "HOME",
    "ORBYN_DATA_DIR",
    "ORBYN_ENGINE_URL",
    "ORBYN_ACCOUNTS",
    "ORBYN_ACCOUNT",
    "ORBYN_DEVICE",
    "ORBYN_DEVICES_SEEN",
    "ORBYN_KEYSTORES",
    "MY_ORBYN_ACCOUNT_NAME",
    "PRE_ORBYN_DEVICE_ID",
    "ORBYN_VAULT",
    "ORBYN_TOKEN_COUNT",
];

#[test]
fn every_reserved_name_and_prefix_is_removed_for_a_tool_an_engine_and_a_terminal() {
    let mut inherited: Vec<(OsString, OsString)> = reserved()
        .into_iter()
        .map(|name| (name.into(), canary("reserved").into()))
        .collect();
    inherited.extend(
        KEPT.iter()
            .map(|name| ((*name).into(), canary("kept").into())),
    );
    for (kind, changes) in [
        ("tool", plan(&inherited, false, false)),
        ("engine", plan(&inherited, true, false)),
        ("engine, saved login", plan(&inherited, true, true)),
        ("terminal", terminal_plan(&inherited, false, false)),
        ("engine terminal", terminal_plan(&inherited, true, false)),
    ] {
        let gone = removed(&changes);
        for name in reserved() {
            assert!(gone.contains(&name), "{kind}: {name} stays");
        }
        for name in KEPT {
            assert!(!gone.contains(&(*name).to_owned()), "{kind}: {name} goes");
        }
        // Nothing is set from a reserved name either.
        assert!(
            changes
                .set
                .iter()
                .all(|(name, _)| !is_account_name(&name_of(name))),
            "{kind}"
        );
    }
}

#[test]
fn a_name_is_reserved_without_regard_to_case_and_only_by_prefix_or_exact_name() {
    for name in reserved() {
        assert!(is_account_name(&name), "{name}");
    }
    for name in KEPT {
        assert!(!is_account_name(name), "{name}");
    }
    // The prefixes are whole words: one more or fewer character is not reserved.
    for name in [
        "ORBYN_ACCOUN_X",
        "ORBYN_ACCOUNT",
        "ORBYN_DEVIC_X",
        "ORBYN_KEYSTOR_X",
        "",
    ] {
        assert!(!is_account_name(name), "{name:?}");
    }
}

#[test]
fn the_scrub_leaves_every_existing_rule_as_it_was() {
    // A reserved name beside the host-session and login names: each rule still applies by itself.
    let inherited = vars(&[
        ("CLAUDECODE", "1"),
        ("CLAUDE_CODE_SESSION_ID", "s"),
        ("OPENAI_API_KEY", "k"),
        ("ORBYN_ACCOUNT_PASSWORD", "p"),
        ("HOME", "/h"),
    ]);
    let gone = removed(&plan(&inherited, true, true));
    assert_eq!(
        gone,
        [
            "CLAUDECODE",
            "CLAUDE_CODE_SESSION_ID",
            "OPENAI_API_KEY",
            "ORBYN_ACCOUNT_PASSWORD"
        ]
    );
}

/// Set on the helper process only, so the helper test knows it is the one to run.
const HELPER: &str = "ORBYN_TEST_CHILD_ENV_HELPER";
const KEEP_NAME: &str = "ORBYN_TEST_KEEP";

/// A real program that prints its environment, for the platform.
fn env_printer() -> Command {
    if cfg!(windows) {
        let mut command = Command::new("cmd");
        command.args(["/D", "/C", "set"]);
        command
    } else {
        Command::new("/usr/bin/env")
    }
}

/// Runs only inside the process the next test starts: it spawns real children through the
/// gate, as a tool and as an engine, and prints what each of them sees.
#[test]
fn helper_prints_what_real_children_inherit() {
    if std::env::var_os(HELPER).is_none() {
        return;
    }
    for (kind, engine) in [("tool", false), ("engine", true)] {
        let mut command = env_printer();
        apply(&mut command, engine);
        let output = command.output().expect("the printer ran");
        assert!(output.status.success());
        println!("BEGIN {kind}");
        println!("{}", String::from_utf8_lossy(&output.stdout));
        println!("END {kind}");
    }
}

#[test]
fn a_real_child_prints_its_environment_and_it_holds_no_account_name_or_value() {
    let secret = canary("account-secret");
    let kept = canary("kept");
    let mut helper = Command::new(std::env::current_exe().unwrap());
    helper
        .args([
            "--exact",
            "child_env::tests::helper_prints_what_real_children_inherit",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(HELPER, "1")
        .env(KEEP_NAME, &kept);
    // The helper process starts with every reserved name set, as an Orbyn started from a shell
    // that had them (a person's profile, a CI job) would.
    for name in reserved() {
        helper.env(name, &secret);
    }
    let output = helper.output().expect("the helper ran");
    let text = String::from_utf8_lossy(&output.stdout).into_owned();
    assert!(output.status.success(), "{text}");
    for kind in ["tool", "engine"] {
        let begin = text
            .find(&format!("BEGIN {kind}"))
            .expect("the helper printed");
        let end = text
            .find(&format!("END {kind}"))
            .expect("the helper finished");
        let printed = &text[begin..end];
        // It really is the environment: a variable that must pass is there.
        assert!(
            printed.contains(&format!("{KEEP_NAME}={kept}")),
            "{kind}: {printed}"
        );
        // And nothing of the account is, by name or by value.
        assert!(!printed.contains(&secret), "{kind}: a value leaked");
        for line in printed.lines() {
            let name = line.split('=').next().unwrap_or_default();
            assert!(!is_account_name(name), "{kind}: {name}");
        }
    }
}
