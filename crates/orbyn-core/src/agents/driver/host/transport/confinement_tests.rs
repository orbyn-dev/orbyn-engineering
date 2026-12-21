use std::ffi::OsString;

use super::*;
use crate::agents::driver::host::support::{confined_spec, run_spec};

fn vars(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
    pairs
        .iter()
        .map(|(name, value)| (OsString::from(name), OsString::from(value)))
        .collect()
}

#[test]
fn the_allowlist_keeps_a_login_home_and_path_and_adds_the_identity() {
    let identity = vec![("GIT_AUTHOR_NAME".to_owned(), "worker".to_owned())];
    let env = allowlist(
        &vars(&[("HOME", "/Users/p"), ("PATH", "/usr/bin"), ("LANG", "C")]),
        false,
        &identity,
        "thread-9",
    );
    assert_eq!(env["HOME"], "/Users/p");
    assert_eq!(env["LANG"], "C");
    assert!(env["PATH"].contains("/usr/bin"));
    assert_eq!(env["GIT_AUTHOR_NAME"], "worker");
    assert_eq!(env["ORBYN_WORKER_ID"], "thread-9");
}

#[test]
fn the_search_path_keeps_the_folders_the_environment_names() {
    // Windows spells the search path `Path` as often as `PATH`, and a name ignores case
    // there: the widened path starts from what the environment had, under one name.
    let env = allowlist(&vars(&[("Path", "/picked/bin")]), false, &[], "w");
    #[cfg(windows)]
    {
        let search: Vec<&String> = env
            .keys()
            .filter(|name| name.eq_ignore_ascii_case("PATH"))
            .collect();
        assert_eq!(search, ["PATH"], "one search path, not two: {env:?}");
        let entries: Vec<PathBuf> = std::env::split_paths(OsStr::new(&env["PATH"])).collect();
        assert_eq!(
            entries.first(),
            Some(&PathBuf::from("/picked/bin")),
            "{env:?}"
        );
    }
    #[cfg(not(windows))]
    {
        // POSIX compares names exactly: `Path` is a variable of its own, and the search path
        // is the tool folders alone.
        assert_eq!(env["Path"], "/picked/bin");
        assert!(!env["PATH"].contains("/picked/bin"), "{env:?}");
    }
}

#[test]
fn no_credential_and_no_data_folder_reach_a_frame() {
    let env = allowlist(
        &vars(&[
            ("HOME", "/Users/p"),
            ("ANTHROPIC_API_KEY", "sk-secret"),
            ("GITHUB_TOKEN", "ghp-secret"),
            ("AWS_SECRET_ACCESS_KEY", "aws-secret"),
            ("ORBYN_DATA_DIR", "/data"),
            ("ORBYN_VAULT_KEY", "vault"),
            ("DB_PASSWORD", "pw"),
        ]),
        false,
        &[],
        "w",
    );
    let text = serde_json::to_string(&env).unwrap();
    for leaked in [
        "sk-secret",
        "ghp-secret",
        "aws-secret",
        "vault",
        "/data",
        "\"pw\"",
    ] {
        assert!(!text.contains(leaked), "{leaked} leaked into the allowlist");
    }
    assert_eq!(env["HOME"], "/Users/p");
}

#[test]
fn an_unrestricted_run_has_no_confinement_frame() {
    assert_eq!(build(&run_spec(), "cursor").unwrap(), None);
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn a_confined_run_gets_the_tool_prefix_the_environment_and_the_roots() {
    if let Some(reason) = crate::host::confine::unavailable() {
        eprintln!("skipped: restrictions are unavailable here ({reason})");
        return;
    }
    let (_dir, spec) = confined_spec();
    let frame = build(&spec, "cursor").unwrap().unwrap();
    let prefix = frame["argvPrefix"].as_array().unwrap();
    #[cfg(target_os = "macos")]
    assert_eq!(prefix[0], "/usr/bin/sandbox-exec");
    #[cfg(target_os = "linux")]
    assert!(!prefix.is_empty(), "{prefix:?}");
    assert!(
        prefix
            .iter()
            .all(|part| part != "orbyn-confinement-placeholder")
    );
    assert_eq!(frame["env"]["ORBYN_WORKER_ID"], "worker-thread");
    assert_eq!(frame["cwd"], spec.cwd.to_string_lossy().as_ref());
    assert!(
        frame["writeRoots"]
            .as_array()
            .unwrap()
            .iter()
            .any(|root| root == spec.checkout.to_string_lossy().as_ref())
    );
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
#[test]
fn where_nothing_can_restrict_a_confined_run_is_refused_not_started_bare() {
    let (_dir, spec) = confined_spec();
    let error = build(&spec, "cursor").unwrap_err();
    assert!(
        matches!(&error, CoreError::EngineUnavailable(message)
            if Some(message.as_str()) == crate::host::confine::unavailable().as_deref()),
        "refused with the platform's own reason: {error:?}"
    );
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[test]
fn confinement_frame_carries_only_non_secret_forge_paths_and_zero_raw_tokens() {
    if crate::host::confine::unavailable().is_some() {
        return;
    }
    let secret = "gho_synth_red_111111111111";
    let (dir, mut spec) = confined_spec();
    spec.run_dir = dir.path().to_path_buf();
    spec.forge_identity = Some(crate::agents::driver::RunForgeIdentity {
        host: "github.com".into(),
        repository: "org-a/repo-1".into(),
        account: Some("acct-red".into()),
        rule_label: "repository rule".into(),
        origin_id: Some("origin-1".into()),
        status: orbyn_contracts::ForgeIdentityStatus::Ready,
    });
    let resolver = std::sync::Arc::new(|_: &str, _: &str| Ok(secret.to_owned()));
    let frame = orbyn_scm::forge::auth_context::with_sync_token_resolver(resolver, || {
        build(&spec, "cursor")
    })
    .unwrap()
    .unwrap();
    let serialized = serde_json::to_string(&frame).unwrap();
    assert!(
        !serialized.contains(secret),
        "raw token leaked into confinement frame"
    );
    let env = frame["env"].as_object().unwrap();
    assert_eq!(
        env.get("ORBYN_FORGE_ACCOUNT").and_then(|v| v.as_str()),
        Some("acct-red")
    );
    assert_eq!(
        env.get("ORBYN_FORGE_HOST").and_then(|v| v.as_str()),
        Some("github.com")
    );
    assert!(env.contains_key("GH_CONFIG_DIR"));
    assert!(env.contains_key("GIT_CONFIG_GLOBAL"));
    assert!(!env.contains_key("GH_TOKEN"));
    assert!(!env.contains_key("GITHUB_TOKEN"));
}
