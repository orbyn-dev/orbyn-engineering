use std::ffi::{OsStr, OsString};
use std::path::PathBuf;

use super::super::install::newest_version;
#[cfg(windows)]
use super::super::plan::{MODULE_ANALYSIS_CACHE, terminal_module_cache};
use super::super::plan::{drops_host_endpoint, terminal_plan};
use super::super::*;
use super::{removed, vars};

#[test]
fn a_nested_session_loses_its_host_variables_and_keeps_what_a_person_set() {
    let inherited = vars(&[
        ("CLAUDECODE", "1"),
        ("CLAUDE_CODE_SIMPLE", "1"),
        ("CLAUDE_CODE_SESSION_ID", "s"),
        ("CLAUDE_CONFIG_DIR", "/mine"),
        ("CLAUDE_CODE_USE_BEDROCK", "1"),
        ("HOME", "/h"),
    ]);
    let gone = removed(&plan(&inherited, false, false));
    assert_eq!(
        gone,
        ["CLAUDECODE", "CLAUDE_CODE_SIMPLE", "CLAUDE_CODE_SESSION_ID"]
    );
}

#[test]
fn a_host_session_endpoint_and_dev_login_switches_never_reach_an_engine() {
    // Under the marker the endpoint is the host's. Dev login switches go from any engine child.
    let nested = vars(&[
        ("CLAUDECODE", "1"),
        ("ANTHROPIC_BASE_URL", "http://127.0.0.1:9"),
        ("USE_LOCAL_OAUTH", "1"),
        ("USE_STAGING_OAUTH", "1"),
    ]);
    let gone = removed(&plan(&nested, true, false));
    for name in ["ANTHROPIC_BASE_URL", "USE_LOCAL_OAUTH", "USE_STAGING_OAUTH"] {
        assert!(gone.contains(&name.to_owned()), "{name} stays: {gone:?}");
    }
    // Not nested: the endpoint is the person's own, and a tool child keeps every switch.
    let plain = vars(&[
        ("ANTHROPIC_BASE_URL", "http://proxy"),
        ("USE_LOCAL_OAUTH", "1"),
    ]);
    assert_eq!(removed(&plan(&plain, true, false)), ["USE_LOCAL_OAUTH"]);
    assert_eq!(plan(&plain, false, false), EnvPlan::default());
}

#[test]
fn a_gateway_url_survives_when_its_key_or_token_is_set_beside_it() {
    for credential in ["ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_API_KEY"] {
        let inherited = vars(&[
            ("CLAUDECODE", "1"),
            ("ANTHROPIC_BASE_URL", "https://litellm.example"),
            (credential, "k"),
        ]);
        let gone = removed(&plan(&inherited, true, false));
        assert!(
            !gone.contains(&"ANTHROPIC_BASE_URL".to_owned()),
            "{credential}: {gone:?}"
        );
    }
}

#[test]
fn the_host_endpoint_never_leaves_git_forge_tools_or_a_terminal() {
    let nested = vars(&[
        ("CLAUDECODE", "1"),
        ("ANTHROPIC_BASE_URL", "http://127.0.0.1:9"),
    ]);
    let gone = removed(&plan(&nested, false, false));
    assert!(!gone.contains(&"ANTHROPIC_BASE_URL".to_owned()), "{gone:?}");
}

#[test]
fn the_endpoint_rule_is_one_decision_for_the_plan_and_the_login_report() {
    assert!(drops_host_endpoint(true, |_| false));
    assert!(!drops_host_endpoint(false, |_| false));
    assert!(!drops_host_endpoint(true, |name| name == "ANTHROPIC_API_KEY"));
    assert!(!drops_host_endpoint(true, |name| {
        name == "ANTHROPIC_AUTH_TOKEN"
    }));
}

#[test]
fn without_the_marker_claude_settings_are_left_alone() {
    let inherited = vars(&[
        ("CLAUDE_CODE_MAX_OUTPUT_TOKENS", "1"),
        ("ANTHROPIC_API_KEY", "k"),
    ]);
    assert_eq!(plan(&inherited, true, false), EnvPlan::default());
}

#[test]
fn a_codex_session_marker_never_reaches_a_child() {
    let gone = removed(&plan(&vars(&[("CODEX_SANDBOX", "seatbelt")]), false, false));
    assert_eq!(gone, ["CODEX_SANDBOX"]);
}

#[test]
fn an_appimage_is_removed_only_from_what_it_added() {
    let data_dirs = std::env::join_paths(["/tmp/.mount/share", "/usr/share"]).unwrap();
    let inherited = vars(&[
        ("APPIMAGE", "/a/app.AppImage"),
        ("APPDIR", "/tmp/.mount"),
        ("ARGV0", "app"),
        ("LD_LIBRARY_PATH", "/tmp/.mount/usr/lib"),
        ("XDG_DATA_DIRS", data_dirs.to_str().unwrap()),
    ]);
    let changes = plan(&inherited, false, false);
    let gone = removed(&changes);
    assert!(gone.contains(&"ARGV0".to_owned()), "{gone:?}");
    assert!(gone.contains(&"LD_LIBRARY_PATH".to_owned()), "{gone:?}");
    assert_eq!(
        changes.set,
        vec![("XDG_DATA_DIRS".into(), "/usr/share".into())]
    );
}

#[test]
fn argv0_alone_is_not_an_appimage() {
    let inherited = vars(&[("ARGV0", "zsh"), ("APPDIR", "/x")]);
    assert_eq!(plan(&inherited, false, false), EnvPlan::default());
}

#[test]
fn saved_login_applies_to_engines_only_and_only_when_asked() {
    let inherited = vars(&[
        ("ANTHROPIC_API_KEY", "k"),
        ("OPENAI_BASE_URL", "https://x"),
        ("PATH", "/bin"),
    ]);
    assert_eq!(plan(&inherited, true, false), EnvPlan::default());
    assert_eq!(plan(&inherited, false, true), EnvPlan::default());
    assert_eq!(
        removed(&plan(&inherited, true, true)),
        ["ANTHROPIC_API_KEY", "OPENAI_BASE_URL"]
    );
}

#[test]
fn an_origin_never_carries_a_path_or_user_info() {
    assert_eq!(
        url_origin("https://me:secret@proxy.example:8443/v1/key").as_deref(),
        Some("https://proxy.example:8443")
    );
    assert_eq!(url_origin("not a url"), None);
}

#[test]
fn existing_path_entries_keep_their_order_and_come_first() {
    let path = std::env::join_paths(["/first", "/second"]).unwrap();
    let wide = widened(Some(&path));
    let entries: Vec<PathBuf> = std::env::split_paths(&wide).collect();
    assert_eq!(
        entries[..2],
        [PathBuf::from("/first"), PathBuf::from("/second")]
    );
    let unique: std::collections::HashSet<_> = entries.iter().collect();
    assert_eq!(unique.len(), entries.len());
}

/// The search path a plan sets, whatever spelling this platform gives its name.
fn planned_path(changes: &EnvPlan) -> &OsStr {
    changes
        .set
        .iter()
        .find(|(name, _)| name.to_string_lossy().eq_ignore_ascii_case("PATH"))
        .map(|(_, value)| value.as_os_str())
        .expect("the plan sets a search path")
}

#[test]
fn the_terminal_path_keeps_the_folders_the_environment_already_has() {
    // The terminal starts from the person's own search path. On Windows it is usually
    // spelled `Path`, and an exact lookup lost every entry, System32 among them, so a
    // plain `ping` in that terminal was not recognised.
    let inherited: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    let changes = terminal_plan(&inherited, false, false);
    let entries: Vec<PathBuf> = std::env::split_paths(planned_path(&changes)).collect();
    let base: Vec<PathBuf> =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect();
    assert!(!base.is_empty(), "the test process has no PATH");
    assert!(
        entries.len() >= base.len(),
        "the terminal kept {} of the {} folders it inherited: {entries:?}",
        entries.len(),
        base.len()
    );
    assert_eq!(&entries[..base.len()], base.as_slice());
    #[cfg(windows)]
    {
        let system32 =
            PathBuf::from(std::env::var_os("SystemRoot").expect("SystemRoot")).join("System32");
        assert!(
            entries.iter().any(|entry| entry
                .to_string_lossy()
                .eq_ignore_ascii_case(&system32.to_string_lossy())),
            "a terminal with no System32 cannot find ping: {entries:?}"
        );
    }
}

#[test]
fn a_search_path_named_in_mixed_case_is_the_path_only_where_names_ignore_case() {
    // Windows names ignore case, so `Path` is `PATH` there; POSIX compares the bytes.
    let dir = orbyn_util::testing::TempDir::new();
    let marker = dir.path();
    let inherited = vec![(
        OsString::from("Path"),
        std::env::join_paths([marker]).unwrap(),
    )];
    let changes = terminal_plan(&inherited, false, false);
    let entries: Vec<PathBuf> = std::env::split_paths(planned_path(&changes)).collect();
    #[cfg(windows)]
    assert_eq!(
        entries.first().map(PathBuf::as_path),
        Some(marker),
        "Windows ignores case in a name, so `Path` is the search path: {entries:?}"
    );
    #[cfg(not(windows))]
    assert!(
        !entries.contains(&marker.to_path_buf()),
        "POSIX compares names exactly, so `Path` is not the search path: {entries:?}"
    );
}

#[test]
fn a_variable_name_matches_without_regard_to_case_only_where_the_platform_does() {
    // Windows resolves `claudecode` as `CLAUDECODE`, so the host-session rule sees it.
    let inherited = vars(&[("claudecode", "1"), ("claude_code_simple", "1")]);
    let gone = removed(&plan(&inherited, false, false));
    #[cfg(windows)]
    assert_eq!(gone, ["claudecode", "claude_code_simple"]);
    #[cfg(not(windows))]
    assert!(gone.is_empty(), "{gone:?}");
}

#[test]
fn install_folders_follow_the_platform() {
    let install = Install {
        home: Some("/h".into()),
        app_data: Some("/roaming".into()),
        local_app_data: Some("/local".into()),
        system_root: Some("/win".into()),
        npm_prefix: Some("/prefix".into()),
        node_versions: vec!["/h/.nvm/versions/node/v22.1.0/bin".into()],
        ..Install::default()
    };
    let unix = tool_dirs(&install, false);
    assert!(unix.contains(&PathBuf::from("/opt/homebrew/bin")));
    assert!(unix.contains(&PathBuf::from("/home/linuxbrew/.linuxbrew/bin")));
    assert!(unix.contains(&PathBuf::from("/h/.cargo/bin")));
    assert!(unix.contains(&PathBuf::from("/h/.opencode/bin")));
    assert!(unix.contains(&PathBuf::from("/h/.mise/shims")));
    assert!(unix.contains(&PathBuf::from("/h/.antigravity/antigravity/bin")));
    assert!(unix.contains(&PathBuf::from("/h/.agy/bin")));
    assert!(unix.contains(&PathBuf::from("/h/.kiro/bin")));
    assert!(unix.contains(&PathBuf::from("/h/.fx/bin")));
    assert!(unix.contains(&PathBuf::from("/h/.grok/bin")));
    assert!(unix.contains(&PathBuf::from("/h/.orbyn/runtimes/bin")));
    assert!(unix.contains(&PathBuf::from("/prefix/bin")));
    assert!(unix.contains(&PathBuf::from("/h/.nvm/versions/node/v22.1.0/bin")));
    let windows = tool_dirs(&install, true);
    assert_eq!(windows[0], PathBuf::from("/roaming/npm"));
    assert!(windows.contains(&PathBuf::from("/local/pnpm")));
    assert!(windows.contains(&PathBuf::from("/local/Programs/OpenAI/Codex/bin")));
    assert!(windows.contains(&PathBuf::from("/local/agy/bin")));
    assert!(windows.contains(&PathBuf::from("/h/.opencode/bin")));
    assert!(windows.contains(&PathBuf::from("/h/.kiro/bin")));
    assert!(windows.contains(&PathBuf::from("/h/.mise/shims")));
    assert!(windows.contains(&PathBuf::from("/h/.orbyn/runtimes/bin")));
    assert!(!windows.contains(&PathBuf::from("/opt/homebrew/bin")));
}

#[test]
fn provider_user_bins_append_after_explicit_path_and_deduplicate() {
    let dir = orbyn_util::testing::TempDir::new();
    let home = dir.path();
    let opencode_bin = home.join(".opencode").join("bin");
    let mise_shims = home.join(".mise").join("shims");
    let runtimes_bin = home.join(".orbyn").join("runtimes").join("bin");
    let explicit = home.join("explicit");
    for folder in [&opencode_bin, &mise_shims, &runtimes_bin, &explicit] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let install = Install {
        home: Some(home.to_path_buf()),
        ..Install::default()
    };
    let existing: Vec<PathBuf> = tool_dirs(&install, cfg!(windows))
        .into_iter()
        .filter(|entry| entry.is_dir())
        .collect();
    let explicit_path = std::env::join_paths([&explicit, &mise_shims]).unwrap();
    let widened_entries: Vec<PathBuf> =
        std::env::split_paths(&widened_with(Some(&explicit_path), None, &existing)).collect();
    assert_eq!(widened_entries[0], explicit);
    assert_eq!(widened_entries[1], mise_shims);
    assert!(widened_entries.contains(&opencode_bin));
    assert!(widened_entries.contains(&runtimes_bin));
    assert_eq!(
        widened_entries
            .iter()
            .filter(|entry| **entry == mise_shims)
            .count(),
        1,
        "duplicate PATH entries must be deduplicated"
    );
    let opencode_pos = widened_entries
        .iter()
        .position(|entry| entry == &opencode_bin)
        .unwrap();
    let runtimes_pos = widened_entries
        .iter()
        .position(|entry| entry == &runtimes_bin)
        .unwrap();
    assert!(opencode_pos > 1 && runtimes_pos > 1);
}

#[test]
fn a_newer_version_wins_by_number_and_other_folders_are_ignored() {
    let dir = orbyn_util::testing::TempDir::new();
    for name in ["v9.11.0", "v22.1.0", "v22.10.0", "latest"] {
        std::fs::create_dir_all(dir.path().join(name)).unwrap();
    }
    assert_eq!(
        newest_version(dir.path()).unwrap().file_name().unwrap(),
        "v22.10.0"
    );
}

#[test]
fn the_npm_prefix_line_is_found_and_a_variable_is_left_to_npm() {
    assert_eq!(npm_prefix("a=b\nprefix = \"/opt/n\"\n"), Some("/opt/n"));
    assert_eq!(npm_prefix("prefix=${HOME}/n\n"), None);
    assert_eq!(npm_prefix("registry=x\n"), None);
}

#[cfg(windows)]
#[test]
fn a_terminal_points_the_powershell_module_cache_out_of_the_checkout() {
    let inherited = vars(&[
        ("LOCALAPPDATA", r"C:\Users\team\AppData\Local"),
        ("TEMP", r"C:\Temp"),
    ]);
    let cache = terminal_plan(&inherited, false, false)
        .set
        .into_iter()
        .find(|(name, _)| name == MODULE_ANALYSIS_CACHE)
        .map(|(_, value)| PathBuf::from(value))
        .expect("the terminal env carries the module analysis cache path");
    assert_eq!(
        cache,
        PathBuf::from(r"C:\Users\team\AppData\Local\Orbyn\powershell\ModuleAnalysisCache")
    );
    assert!(cache.is_absolute(), "{}", cache.display());
    assert!(
        !cache.starts_with(std::env::current_dir().unwrap()),
        "{} is inside the checkout",
        cache.display()
    );
}

#[cfg(windows)]
#[test]
fn a_terminal_keeps_an_absolute_module_cache_the_person_set() {
    let mine = vars(&[("PSModuleAnalysisCachePath", r"C:\mine\ModuleAnalysisCache")]);
    assert!(
        terminal_plan(&mine, false, false)
            .set
            .iter()
            .all(|(name, _)| name != MODULE_ANALYSIS_CACHE)
    );
    let relative = vars(&[("PSModuleAnalysisCachePath", r"Microsoft\Windows\PowerShell")]);
    let cache = terminal_plan(&relative, false, false)
        .set
        .into_iter()
        .find(|(name, _)| name == MODULE_ANALYSIS_CACHE)
        .map(|(_, value)| PathBuf::from(value))
        .expect("a relative setting is replaced");
    assert!(cache.is_absolute(), "{}", cache.display());
    assert!(
        cache.ends_with(r"powershell\ModuleAnalysisCache"),
        "{}",
        cache.display()
    );
}

#[cfg(windows)]
#[test]
fn a_terminal_reads_the_module_cache_names_without_regard_to_case() {
    // Windows keeps the spelling a variable was set with, so the person's setting can
    // arrive lower-cased and must still keep its precedence.
    let mine = vars(&[("psmoduleanalysiscachepath", r"C:\mine\ModuleAnalysisCache")]);
    assert!(
        terminal_plan(&mine, false, false)
            .set
            .iter()
            .all(|(name, _)| name != MODULE_ANALYSIS_CACHE),
        "a lower-cased absolute setting is kept"
    );
    let relative = vars(&[("psmoduleanalysiscachepath", r"Microsoft\Windows\PowerShell")]);
    let replaced = terminal_plan(&relative, false, false)
        .set
        .into_iter()
        .find(|(name, _)| name == MODULE_ANALYSIS_CACHE)
        .map(|(_, value)| PathBuf::from(value))
        .expect("a lower-cased relative setting is replaced");
    assert!(replaced.is_absolute(), "{}", replaced.display());
    // The fallback bases are read the same way, so another spelling still bases the
    // default path where it says, and ORBYN_DATA_DIR keeps its precedence.
    let bases = vars(&[
        ("localappdata", r"C:\Users\team\AppData\Local"),
        ("USERPROFILE", r"C:\Users\team"),
    ]);
    assert_eq!(
        terminal_module_cache(&bases),
        Some(PathBuf::from(
            r"C:\Users\team\AppData\Local\Orbyn\powershell\ModuleAnalysisCache"
        ))
    );
    let with_data = vars(&[
        ("orbyn_data_dir", r"D:\Orbyn\data"),
        ("LocalAppData", r"C:\Users\team\AppData\Local"),
    ]);
    assert_eq!(
        terminal_module_cache(&with_data),
        Some(PathBuf::from(
            r"D:\Orbyn\data\powershell\ModuleAnalysisCache"
        ))
    );
}
