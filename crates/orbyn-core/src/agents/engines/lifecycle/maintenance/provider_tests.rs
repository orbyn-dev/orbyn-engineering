use std::collections::HashMap;
use std::path::Path;

use orbyn_contracts::InstallerKind;

use super::ownership::{
    HomebrewKind, LatestVersionSource, MiseInstallRecord, MiseToolSpec,
    homebrew_ownership_from_path, is_mise_command_path, is_mise_wrapper_script,
    parse_macports_provides, resolve_mise_from_records,
};
use super::providers::{
    OpenCodeGeneration, opencode_native_home, read_claude_update_channel_from,
    resolve_antigravity_from, resolve_opencode_from,
};
use super::providers_extra::{muse_channel, resolve_fx_from, resolve_muse_from, resolve_pi_from};
use super::{CLAUDE, InstallRoots, is_nix_store_path, plan_from_paths};

#[test]
fn claude_excludes_plain_unix_local_bin_wrapper_and_accepts_native_layouts() {
    let roots = InstallRoots::default();
    // Plain Unix ~/.local/bin/claude wrapper (real == command) must stay Unknown.
    assert_eq!(
        plan_from_paths(
            Path::new("/Users/dev/.local/bin/claude"),
            Path::new("/Users/dev/.local/bin/claude"),
            &CLAUDE,
            &roots,
        )
        .0,
        InstallerKind::Unknown
    );
    // Symlink resolving into ~/.local/share/claude/versions/* is SelfManaged.
    assert_eq!(
        plan_from_paths(
            Path::new("/Users/dev/.local/share/claude/versions/2.1.5"),
            Path::new("/Users/dev/.local/bin/claude"),
            &CLAUDE,
            &roots,
        )
        .0,
        InstallerKind::SelfManaged
    );
    // Custom XDG_DATA_HOME .../claude/versions/* is SelfManaged.
    assert_eq!(
        plan_from_paths(
            Path::new("/opt/xdg/claude/versions/2.1.5"),
            Path::new("/Users/dev/.local/bin/claude"),
            &CLAUDE,
            &roots,
        )
        .0,
        InstallerKind::SelfManaged
    );
    // Windows ~/.local/bin/claude.exe is SelfManaged.
    assert_eq!(
        plan_from_paths(
            Path::new(r"C:\Users\dev\.local\bin\claude.exe"),
            Path::new(r"C:\Users\dev\.local\bin\claude.exe"),
            &CLAUDE,
            &roots,
        )
        .0,
        InstallerKind::SelfManaged
    );
}

#[test]
fn claude_auto_updates_channel_precedence_and_drop_ins() {
    let tmp = crate::testing::TempDir::new();
    let user_dir = tmp.path().join("user");
    let managed_dir = tmp.path().join("managed");
    let drop_in = managed_dir.join("managed-settings.d");
    std::fs::create_dir_all(&user_dir).unwrap();
    std::fs::create_dir_all(&drop_in).unwrap();

    // Default is "latest" when nothing exists.
    assert_eq!(
        read_claude_update_channel_from(&user_dir, &managed_dir),
        "latest"
    );

    // User settings sets "stable".
    std::fs::write(
        user_dir.join("settings.json"),
        r#"{"autoUpdatesChannel":"stable"}"#,
    )
    .unwrap();
    assert_eq!(
        read_claude_update_channel_from(&user_dir, &managed_dir),
        "stable"
    );

    // Managed settings overrides user settings back to "latest".
    std::fs::write(
        managed_dir.join("managed-settings.json"),
        r#"{"autoUpdatesChannel":"latest"}"#,
    )
    .unwrap();
    assert_eq!(
        read_claude_update_channel_from(&user_dir, &managed_dir),
        "latest"
    );

    // Sorted drop-ins override managed-settings.json; hidden and invalid files ignored.
    std::fs::write(
        drop_in.join("10-first.json"),
        r#"{"autoUpdatesChannel":"stable"}"#,
    )
    .unwrap();
    std::fs::write(
        drop_in.join("20-invalid.json"),
        r#"{"autoUpdatesChannel":"nightly"}"#,
    )
    .unwrap();
    std::fs::write(
        drop_in.join(".99-hidden.json"),
        r#"{"autoUpdatesChannel":"latest"}"#,
    )
    .unwrap();
    assert_eq!(
        read_claude_update_channel_from(&user_dir, &managed_dir),
        "stable"
    );

    std::fs::write(
        drop_in.join("30-final.json"),
        r#"{"autoUpdatesChannel":"latest"}"#,
    )
    .unwrap();
    assert_eq!(
        read_claude_update_channel_from(&user_dir, &managed_dir),
        "latest"
    );
}

#[test]
fn antigravity_standalone_writable_and_env_clear() {
    let tmp = crate::testing::TempDir::new();
    let home = tmp.path().join("home");
    let bin_dir = home.join(".local/bin");
    std::fs::create_dir_all(&bin_dir).unwrap();
    let agy = bin_dir.join("agy");
    std::fs::write(&agy, b"\x7fELFbinary").unwrap();

    // Official Unix standalone + writable -> SelfManaged, clears AGY_CLI_DISABLE_AUTO_UPDATE.
    let ok = resolve_antigravity_from(&agy, &agy, false, &home, &home, None, None, |_| true);
    assert_eq!(ok.installer, InstallerKind::SelfManaged);
    assert_eq!(ok.plan.as_ref().unwrap().args, vec!["update"]);
    assert_eq!(
        ok.env_overrides,
        vec![("AGY_CLI_DISABLE_AUTO_UPDATE".into(), None)]
    );

    // Non-writable -> manual-only.
    let ro = resolve_antigravity_from(&agy, &agy, false, &home, &home, None, None, |_| false);
    assert_eq!(ro.installer, InstallerKind::Unknown);
    assert!(ro.plan.is_none());

    // Shebang launcher script -> manual-only.
    std::fs::write(&agy, b"#!/bin/sh\nexec /other/agy \"$@\"\n").unwrap();
    let launcher = resolve_antigravity_from(&agy, &agy, false, &home, &home, None, None, |_| true);
    assert!(launcher.plan.is_none());

    // Nix and Homebrew -> manual-only.
    let nix = Path::new("/nix/store/abc-agy/bin/agy");
    assert!(
        resolve_antigravity_from(nix, nix, false, &home, &home, None, None, |_| true)
            .plan
            .is_none()
    );
    let brew = Path::new("/opt/homebrew/Cellar/agy/1.0/bin/agy");
    assert!(
        resolve_antigravity_from(brew, brew, false, &home, &home, None, None, |_| true)
            .plan
            .is_none()
    );

    // Windows official standalone %LOCALAPPDATA%\agy\bin\agy.exe -> SelfManaged.
    let lad = Path::new(r"C:\Users\dev\AppData\Local");
    let win_agy = Path::new(r"C:\Users\dev\AppData\Local\agy\bin\agy.exe");
    let win_ok = resolve_antigravity_from(
        win_agy,
        win_agy,
        true,
        Path::new(r"C:\Users\dev"),
        Path::new(r"C:\Users\dev"),
        Some(lad),
        Some(lad),
        |_| true,
    );
    assert_eq!(win_ok.installer, InstallerKind::SelfManaged);
    assert_eq!(
        win_ok.env_overrides,
        vec![("AGY_CLI_DISABLE_AUTO_UPDATE".into(), None)]
    );
}

#[test]
fn opencode_generation_lock_and_native_curl_home() {
    assert_eq!(
        OpenCodeGeneration::from_version(Some("1.9.4")),
        OpenCodeGeneration::V1
    );
    assert_eq!(
        OpenCodeGeneration::from_version(Some("v2.0.0")),
        OpenCodeGeneration::V2
    );
    assert_eq!(
        OpenCodeGeneration::from_version(None),
        OpenCodeGeneration::V1
    );

    // v1 vs v2 npm package lock.
    let roots = InstallRoots {
        npm: Some("/usr/local/lib/node_modules".into()),
        ..Default::default()
    };
    let v1 = resolve_opencode_from(
        Path::new("/usr/local/lib/node_modules/opencode-ai/bin/opencode"),
        Path::new("/usr/local/bin/opencode"),
        OpenCodeGeneration::V1,
        &roots,
    );
    assert_eq!(v1.installer, InstallerKind::Npm);
    assert_eq!(
        v1.plan.as_ref().unwrap().display(),
        "npm install -g opencode-ai@latest"
    );

    let v2 = resolve_opencode_from(
        Path::new("/usr/local/lib/node_modules/@opencode/cli/bin/opencode"),
        Path::new("/usr/local/bin/opencode"),
        OpenCodeGeneration::V2,
        &roots,
    );
    assert_eq!(v2.installer, InstallerKind::Npm);
    assert_eq!(
        v2.plan.as_ref().unwrap().display(),
        "npm install -g @opencode/cli@latest"
    );

    // Native curl install sets `upgrade --method curl` and `HOME` to install prefix.
    let native = resolve_opencode_from(
        Path::new("/Users/dev/.opencode/bin/opencode"),
        Path::new("/Users/dev/.opencode/bin/opencode"),
        OpenCodeGeneration::V2,
        &InstallRoots::default(),
    );
    assert_eq!(native.installer, InstallerKind::SelfManaged);
    assert_eq!(
        native.plan.as_ref().unwrap().args,
        vec!["upgrade", "--method", "curl"]
    );
    assert_eq!(
        native.env_overrides,
        vec![("HOME".into(), Some("/Users/dev".into()))]
    );
    assert_eq!(
        opencode_native_home(r"C:\Users\dev\.opencode\bin\opencode.exe").as_deref(),
        Some("C:/Users/dev")
    );
    assert_eq!(
        opencode_native_home("/.opencode/bin/opencode").as_deref(),
        Some("/")
    );

    // mise v1 stays manual-only while mise v2 upgrades.
    let record = MiseInstallRecord {
        install_path: "/home/u/.local/share/mise/installs/opencode/2.0.0".into(),
        active: true,
        requested_version: Some("latest".into()),
    };
    let shim = Path::new("/home/u/.local/share/mise/shims/opencode");
    let mise_bin = Path::new("/usr/bin/mise");
    let which = Path::new("/home/u/.local/share/mise/installs/opencode/2.0.0/bin/opencode");

    let mise_v1 = resolve_mise_from_records(
        shim,
        mise_bin,
        "/usr/bin/mise",
        MiseToolSpec {
            tool: "opencode",
            upgrade: false,
        },
        Some(which),
        std::slice::from_ref(&record),
        None,
    )
    .unwrap();
    assert!(mise_v1.plan.is_none());

    let mise_v2 = resolve_mise_from_records(
        shim,
        mise_bin,
        "/usr/bin/mise",
        MiseToolSpec {
            tool: "opencode",
            upgrade: true,
        },
        Some(which),
        std::slice::from_ref(&record),
        None,
    )
    .unwrap();
    assert_eq!(
        mise_v2.plan.as_ref().unwrap().display(),
        "/usr/bin/mise upgrade opencode"
    );
}

#[test]
fn fx_darwin_gate_brew_nix_macports_and_native() {
    let bin = Path::new("/usr/local/bin/fx");
    // Darwin < 24 -> manual-only.
    let old_mac = resolve_fx_from(bin, bin, "darwin", Some(23), false, None, None);
    assert!(old_mac.plan.is_none());
    assert!(old_mac.latest_source.is_none());

    // Darwin >= 24 -> native `fx upgrade` + FxReleases.
    let new_mac = resolve_fx_from(bin, bin, "darwin", Some(24), false, None, None);
    assert_eq!(new_mac.installer, InstallerKind::SelfManaged);
    assert_eq!(new_mac.plan.as_ref().unwrap().args, vec!["upgrade"]);
    assert_eq!(new_mac.latest_source, Some(LatestVersionSource::FxReleases));

    // mise -> manual-only, still reports FxReleases.
    let mise = resolve_fx_from(bin, bin, "linux", None, true, None, None);
    assert!(mise.plan.is_none());
    assert_eq!(mise.latest_source, Some(LatestVersionSource::FxReleases));

    // Nix -> manual-only.
    let nix = Path::new("/nix/store/123-fx/bin/fx");
    assert!(
        resolve_fx_from(nix, nix, "linux", None, false, None, None)
            .plan
            .is_none()
    );

    // MacPorts -> manual-only with `sudo port upgrade <name>`.
    let port = resolve_fx_from(bin, bin, "darwin", Some(24), false, Some("fx-agent"), None);
    assert!(port.plan.is_none());
    assert_eq!(
        port.manual_hint.as_deref(),
        Some("sudo port upgrade fx-agent")
    );

    // Homebrew formula `fx-agent` -> `brew upgrade fx-agent`.
    let brew_ok = Path::new("/opt/homebrew/Cellar/fx-agent/0.1.0/bin/fx");
    let hb = resolve_fx_from(
        brew_ok,
        brew_ok,
        "darwin",
        Some(24),
        false,
        None,
        Some("/opt/homebrew"),
    );
    assert_eq!(hb.installer, InstallerKind::Homebrew);
    assert_eq!(hb.plan.as_ref().unwrap().display(), "brew upgrade fx-agent");

    // Non-`fx-agent` Homebrew formula -> manual-only.
    let brew_other = Path::new("/opt/homebrew/Cellar/fx/0.1.0/bin/fx");
    assert!(
        resolve_fx_from(
            brew_other,
            brew_other,
            "darwin",
            Some(24),
            false,
            None,
            Some("/opt/homebrew"),
        )
        .plan
        .is_none()
    );
}

#[test]
fn pi_wrapper_recognizes_quoted_and_bare_executables_without_resolving_relative_paths() {
    use super::providers_extra::extract_exec_target;

    for target in [
        "/opt/pi/bin/pi",
        #[cfg(windows)]
        r"C:\tools\pi.exe",
        #[cfg(windows)]
        "C:/tools/pi.exe",
        #[cfg(windows)]
        r"\\?\C:\tools\pi.exe",
    ] {
        for quote in ["", "'", "\""] {
            let script = format!("#!/bin/sh\nexec {quote}{target}{quote} \"$@\"");
            assert_eq!(extract_exec_target(&script), Some(target));
        }
    }
    for target in [
        "pi",
        "./pi",
        r"C:pi",
        r"\\server\share\pi.exe",
        #[cfg(windows)]
        "//server/share/pi.exe",
        #[cfg(windows)]
        r"\\?\UNC\server\share\pi.exe",
        #[cfg(windows)]
        r"\\.\pipe\pi",
    ] {
        for quote in ["", "'", "\""] {
            let script = format!("exec {quote}{target}{quote}");
            assert_eq!(extract_exec_target(&script), None, "{script}");
        }
    }
}

#[test]
fn pi_bun_binary_fallback_and_self_update_override() {
    let tmp = crate::testing::TempDir::new();
    let release_dir = tmp.path().join("pi-release");
    std::fs::create_dir_all(release_dir.join("export-html")).unwrap();
    let bun_bin = release_dir.join("pi");
    std::fs::write(&bun_bin, b"binary").unwrap();

    let empty_env = HashMap::new();
    let roots = InstallRoots::default();

    // Direct bun-binary with sibling export-html/ -> manual-only.
    let direct = resolve_pi_from(&bun_bin, &bun_bin, &roots, &empty_env, Some(tmp.path()));
    assert!(direct.plan.is_none());

    // Wrapper script `exec`ing the bun-binary -> manual-only.
    let wrapper = tmp.path().join("pi-wrapper");
    std::fs::write(
        &wrapper,
        format!("#!/bin/sh\nexec \"{}\" \"$@\"\n", bun_bin.display()),
    )
    .unwrap();
    let wrapped = resolve_pi_from(&wrapper, &wrapper, &roots, &empty_env, Some(tmp.path()));
    assert!(wrapped.plan.is_none());

    // Configured PI_SELF_UPDATE_COMMAND overrides bun-binary refusal.
    let mut env_override = HashMap::new();
    env_override.insert("PI_SELF_UPDATE_COMMAND".into(), "brew upgrade pi".into());
    let with_env = resolve_pi_from(&bun_bin, &bun_bin, &roots, &env_override, Some(tmp.path()));
    assert_eq!(with_env.installer, InstallerKind::SelfManaged);
    assert_eq!(
        with_env.plan.as_ref().unwrap().args,
        vec!["update", "--self"]
    );

    // Configured ~/.pi/agent/settings.json `selfUpdateCommand` also overrides.
    let agent_dir = tmp.path().join(".pi/agent");
    std::fs::create_dir_all(&agent_dir).unwrap();
    std::fs::write(
        agent_dir.join("settings.json"),
        r#"{"selfUpdateCommand":["my-updater","pi"]}"#,
    )
    .unwrap();
    let with_settings = resolve_pi_from(&bun_bin, &bun_bin, &roots, &empty_env, Some(tmp.path()));
    assert_eq!(with_settings.installer, InstallerKind::SelfManaged);
}

#[test]
fn muse_launcher_env_windows_and_channel() {
    let tmp = crate::testing::TempDir::new();
    let launcher = tmp.path().join("muse");
    std::fs::write(
        &launcher,
        "#!/bin/sh\n# muse-code/launcher-1.0\nexport MUSE_SYNC_UPDATE\n",
    )
    .unwrap();

    let mut env = HashMap::new();
    env.insert("MUSE_CHANNEL".into(), "muse-canary".into());

    // Windows is always manual-only.
    let win = resolve_muse_from(&launcher, &launcher, true, &env);
    assert!(win.plan.is_none());

    // Unix launcher -> `<cmd> --version` with sync update env overrides.
    let ok = resolve_muse_from(&launcher, &launcher, false, &env);
    assert_eq!(ok.installer, InstallerKind::SelfManaged);
    assert_eq!(ok.plan.as_ref().unwrap().args, vec!["--version"]);
    assert_eq!(
        ok.latest_source,
        Some(LatestVersionSource::MuseChannel("muse-canary".into()))
    );
    assert!(
        ok.env_overrides
            .contains(&("MUSE_NO_AUTO_UPDATE".into(), Some("0".into())))
    );
    assert!(
        ok.env_overrides
            .contains(&("MUSE_SYNC_UPDATE".into(), Some("1".into())))
    );
    assert!(
        ok.env_overrides
            .contains(&("MUSE_UPDATE_INTERVAL_SECONDS".into(), Some("0".into())))
    );
    assert!(
        ok.env_overrides
            .contains(&("MUSE_CHANNEL".into(), Some("muse-canary".into())))
    );

    // Plain binary without launcher markers -> manual-only.
    let plain = tmp.path().join("muse-bin");
    std::fs::write(&plain, b"ELF binary").unwrap();
    assert!(
        resolve_muse_from(&plain, &plain, false, &env)
            .plan
            .is_none()
    );

    // Channel validation.
    assert_eq!(
        muse_channel(&HashMap::new()).as_deref(),
        Some("muse-stable")
    );
    let mut bad = HashMap::new();
    bad.insert("MUSE_CHANNEL".into(), "invalid-channel".into());
    assert_eq!(muse_channel(&bad), None);
}

#[test]
fn shared_nix_macports_homebrew_and_mise_helpers() {
    assert!(is_nix_store_path("/nix/store/abc123-claude/bin/claude"));
    assert!(!is_nix_store_path("/usr/local/bin/claude"));

    assert_eq!(
        parse_macports_provides("/opt/local/bin/fx is provided by: fx-agent\n"),
        Some("fx-agent".into())
    );
    assert_eq!(
        parse_macports_provides("/opt/local/bin/fx is not provided by a MacPorts port."),
        None
    );

    let hb = homebrew_ownership_from_path("/opt/homebrew/Cellar/fx-agent/0.2/bin/fx").unwrap();
    assert_eq!(hb.kind, HomebrewKind::Formula);
    assert_eq!(hb.name, "fx-agent");
    assert_eq!(hb.prefix, "/opt/homebrew");

    let mut env = HashMap::new();
    env.insert("MISE_DATA_DIR".into(), "/custom/mise-data".into());
    assert!(is_mise_command_path(
        "/custom/mise-data/installs/pi/1.0/bin/pi",
        &env
    ));
    assert!(!is_mise_command_path(
        "/custom/mise-data/installs/node/22/bin/pi",
        &env
    ));

    let tmp = crate::testing::TempDir::new();
    let script = tmp.path().join("mise-wrap");
    std::fs::write(&script, "#!/bin/sh\nexec mise exec -- pi \"$@\"\n").unwrap();
    assert!(is_mise_wrapper_script(&script));
}
