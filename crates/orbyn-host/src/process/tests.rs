use super::resolve::find_on_path;
use super::*;

#[test]
fn a_pnpm_shim_is_followed_into_its_store() {
    let shim = "@SETLOCAL\r\n\"%~dp0\\node.exe\" \"%~dp0\\..\\.pnpm\\tool@1\\node_modules\\tool\\cli.mjs\" %*\r\n";
    let script = parse_cmd_shim(shim).unwrap();
    assert!(script.ends_with("cli.mjs"), "{script}");
}

/// cmd.exe expands variable names in any case, and installers write the
/// placeholder in uppercase: a quoted literal is still followed.
#[test]
fn an_uppercase_quoted_dp0_placeholder_is_followed() {
    for shim in [
        "@SETLOCAL\r\n\"%~DP0\\node.exe\" \"%~DP0\\..\\.pnpm\\tool@1\\node_modules\\tool\\cli.mjs\" %*\r\n",
        "@SETLOCAL\r\n\"%DP0%\\node.exe\" \"%DP0%\\node_modules\\tool\\cli.mjs\" %*\r\n",
    ] {
        let script = parse_cmd_shim(shim).unwrap();
        assert!(script.ends_with("cli.mjs"), "{script}");
    }
}

/// The same case-insensitivity applies to a placeholder in a SET value the
/// shim launches.
#[test]
fn an_uppercase_set_dp0_placeholder_is_followed() {
    let shim = concat!(
        "SET \"NODE_EXE=%~DP0\\node.exe\"\r\n",
        "SET \"CLI_JS=%DP0%\\lib\\cli.js\"\r\n",
        "\"%NODE_EXE%\" \"%CLI_JS%\" %*\r\n",
    );
    let expected = ["lib", "cli.js"].join(std::path::MAIN_SEPARATOR_STR);
    assert_eq!(parse_cmd_shim(shim), Some(expected));
}

#[test]
fn a_shim_that_hands_off_to_a_shell_is_refused() {
    for shim in [
        "\"%dp0%\\cmd.exe\" /c evil %*",
        "\"%~dp0\\powershell.exe\" -File x %*",
        "\"%dp0%\\sub\\PWSH.EXE\" %*",
    ] {
        assert_eq!(parse_cmd_shim(shim), None, "{shim}");
    }
}

#[test]
fn follows_npm_cmd_shim_to_its_script() {
    let shim = "@ECHO off\r\nSETLOCAL\r\nSET dp0=%~dp0\r\nIF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=%dp0%\\node.exe\"\r\n) ELSE (\r\n  SET \"_prog=node\"\r\n)\r\nendLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\@openai\\codex\\bin\\codex.js\" %*\r\n";
    let expected =
        ["node_modules", "@openai", "codex", "bin", "codex.js"].join(std::path::MAIN_SEPARATOR_STR);
    assert_eq!(parse_cmd_shim(shim), Some(expected));
}

/// npm 10's own npx.cmd: the node host and a prefix helper are set first,
/// the CLI last, and only the CLI is launched at the end.
#[test]
fn follows_npm_set_shim_to_its_cli_script() {
    let shim = concat!(
        "@ECHO OFF\r\n\r\nSETLOCAL\r\n\r\n",
        "SET \"NODE_EXE=%~dp0\\node.exe\"\r\n",
        "IF NOT EXIST \"%NODE_EXE%\" (\r\n  SET \"NODE_EXE=node\"\r\n)\r\n\r\n",
        "SET \"NPM_PREFIX_JS=%~dp0\\node_modules\\npm\\bin\\npm-prefix.js\"\r\n",
        "SET \"NPX_CLI_JS=%~dp0\\node_modules\\npm\\bin\\npx-cli.js\"\r\n",
        "FOR /F \"delims=\" %%F IN ('CALL \"%NODE_EXE%\" \"%NPM_PREFIX_JS%\"') DO (\r\n",
        "  SET \"NPM_PREFIX_NPX_CLI_JS=%%F\\node_modules\\npm\\bin\\npx-cli.js\"\r\n)\r\n",
        "IF EXIST \"%NPM_PREFIX_NPX_CLI_JS%\" (\r\n  SET \"NPX_CLI_JS=%NPM_PREFIX_NPX_CLI_JS%\"\r\n)\r\n\r\n",
        "\"%NODE_EXE%\" \"%NPX_CLI_JS%\" %*\r\n",
    );
    let expected = ["node_modules", "npm", "bin", "npx-cli.js"].join(std::path::MAIN_SEPARATOR_STR);
    assert_eq!(parse_cmd_shim(shim), Some(expected));
}

/// An occurrence that never closes its quote used to abort the whole shim
/// before the assignments were read; the scan keeps going instead.
#[test]
fn an_unterminated_quoted_occurrence_does_not_hide_a_set_launch() {
    let shim = concat!(
        "REM echoed a path without its closing quote: \"%~dp0\\bin\r\n",
        "set TOOL=%~dp0\\bin\\tool.mjs\r\n",
        "node %TOOL% %*\r\n",
    );
    let expected = ["bin", "tool.mjs"].join(std::path::MAIN_SEPARATOR_STR);
    assert_eq!(parse_cmd_shim(shim), Some(expected));
}

/// A later top-level `SET` replaces the earlier value, so a superseded script
/// is never launched: replacing a launchable script with an unsupported path
/// is refused, and replacing it with another script follows the new one.
#[test]
fn an_unconditional_reassignment_supersedes_the_earlier_script() {
    let shim = concat!(
        "SET \"TOOL=%~dp0\\old.js\"\r\n",
        "SET \"TOOL=%~dp0\\replacement.ps1\"\r\n",
        "\"%TOOL%\" %*\r\n",
    );
    assert_eq!(parse_cmd_shim(shim), None);
    let shim = concat!(
        "SET \"TOOL=%~dp0\\old.js\"\r\n",
        "SET \"TOOL=%~dp0\\new.js\"\r\n",
        "\"%TOOL%\" %*\r\n",
    );
    assert_eq!(parse_cmd_shim(shim), Some("new.js".to_owned()));
}

/// The last command line decides what runs: setting the CLI first and a helper
/// after it cannot make the helper the payload when the file launches the
/// helper first and the CLI last.
#[test]
fn the_final_launch_selects_the_script_not_the_last_assignment() {
    let shim = concat!(
        "SET \"CLI=%~dp0\\lib\\cli.js\"\r\n",
        "SET \"HELPER=%~dp0\\lib\\helper.js\"\r\n",
        "\"%HELPER%\" prepare\r\n",
        "\"%CLI%\" %*\r\n",
    );
    let expected = ["lib", "cli.js"].join(std::path::MAIN_SEPARATOR_STR);
    assert_eq!(parse_cmd_shim(shim), Some(expected));
}

/// A conditional `SET` may run, so assigning a different payload to a name the
/// file already set leaves a later launch of it ambiguous: the shim is refused
/// instead of following the earlier payload, in a block or on the guard's line.
#[test]
fn a_conditional_reassignment_makes_the_launch_ambiguous() {
    for guarded in [
        "IF 1==1 (\r\n  SET \"TOOL=%~dp0\\new.exe\"\r\n)\r\n",
        "IF 1==1 (SET \"TOOL=%~dp0\\new.exe\")\r\n",
    ] {
        let shim = format!("SET \"TOOL=%~dp0\\old.exe\"\r\n{guarded}\"%TOOL%\" %*\r\n");
        assert_eq!(parse_cmd_shim(&shim), None, "{shim}");
    }
    // Reassigning the same payload conditionally changes nothing.
    let shim = concat!(
        "SET \"TOOL=%~dp0\\tool.exe\"\r\n",
        "IF 1==1 (SET \"TOOL=%~dp0\\tool.exe\")\r\n",
        "\"%TOOL%\" %*\r\n",
    );
    assert_eq!(parse_cmd_shim(shim), Some("tool.exe".to_owned()));
}

/// The launched program is the command's executable, not its last reference:
/// an executable-valued argument is never followed as the payload.
#[test]
fn an_executable_argument_is_not_the_launched_script() {
    let shim = concat!(
        "SET \"CLI=%~dp0\\tool.exe\"\r\n",
        "SET \"INPUT=%~dp0\\fixtures\\sample.exe\"\r\n",
        "\"%CLI%\" \"%INPUT%\" %*\r\n",
    );
    assert_eq!(parse_cmd_shim(shim), Some("tool.exe".to_owned()));
    // npm launches the Node host with the script as its first argument: the
    // host is not the payload, and a later executable argument is not either.
    let shim = concat!(
        "SET \"NODE_EXE=%~dp0\\node.exe\"\r\n",
        "SET \"CLI_JS=%~dp0\\lib\\cli.js\"\r\n",
        "SET \"INPUT=%~dp0\\fixtures\\sample.exe\"\r\n",
        "\"%NODE_EXE%\" \"%CLI_JS%\" \"%INPUT%\" %*\r\n",
    );
    let expected = ["lib", "cli.js"].join(std::path::MAIN_SEPARATOR_STR);
    assert_eq!(parse_cmd_shim(shim), Some(expected));
}

/// A native program is launched as itself, but the Node host loads its
/// argument as JavaScript: a native executable named as that argument is
/// refused rather than started directly, which is not what the shim would do.
#[test]
fn a_node_host_only_runs_javascript_payloads() {
    // The native-exe shim launches its program directly.
    let shim = concat!("SET \"TOOL=%~dp0\\tool.exe\"\r\n", "\"%TOOL%\" %*\r\n");
    assert_eq!(parse_cmd_shim(shim), Some("tool.exe".to_owned()));
    // Node would read a native executable as a module, never start it.
    let shim = concat!(
        "SET \"NODE_EXE=%~dp0\\node.exe\"\r\n",
        "SET \"WORKER=%~dp0\\worker.exe\"\r\n",
        "\"%NODE_EXE%\" \"%WORKER%\" %*\r\n",
    );
    assert_eq!(parse_cmd_shim(shim), None);
    // npm launches its CLI through the Node host: the JavaScript payload is
    // still followed, in the npx.cmd/node.cmd shape too.
    let shim = concat!(
        "SET \"NODE_EXE=%~dp0\\node.exe\"\r\n",
        "SET \"NPX_CLI_JS=%~dp0\\node_modules\\npm\\bin\\npx-cli.js\"\r\n",
        "\"%NODE_EXE%\" \"%NPX_CLI_JS%\" %*\r\n",
    );
    let expected = ["node_modules", "npm", "bin", "npx-cli.js"].join(std::path::MAIN_SEPARATOR_STR);
    assert_eq!(parse_cmd_shim(shim), Some(expected));
    // Every JavaScript extension the Node host can load is followed.
    for script in ["lib\\cli.cjs", "lib\\cli.mjs", "lib\\CLI.JS"] {
        let shim = format!(
            "SET \"NODE_EXE=%~dp0\\node.exe\"\r\nSET \"CLI=%~dp0\\{script}\"\r\n\"%NODE_EXE%\" \"%CLI%\" %*\r\n"
        );
        let expected = script.replace('\\', std::path::MAIN_SEPARATOR_STR);
        assert_eq!(parse_cmd_shim(&shim), Some(expected), "{script}");
    }
}

/// A leading `@` only suppresses echo; the command it prefixes is still the
/// `SET` and the launch the resolver follows.
#[test]
fn an_echo_suppressed_command_is_followed() {
    let shim = concat!(
        "@SET \"TOOL=%~dp0\\bin\\tool.exe\"\r\n",
        "@ \"%TOOL%\" %*\r\n",
    );
    let expected = ["bin", "tool.exe"].join(std::path::MAIN_SEPARATOR_STR);
    assert_eq!(parse_cmd_shim(shim), Some(expected));
}

#[test]
fn follows_a_generic_set_shim_to_its_script() {
    let shim = "SET \"TOOL_JS=%~dp0\\lib\\tool.js\"\r\n\"%NODE_EXE%\" \"%TOOL_JS%\" %*\r\n";
    let expected = ["lib", "tool.js"].join(std::path::MAIN_SEPARATOR_STR);
    assert_eq!(parse_cmd_shim(shim), Some(expected));
    // A value the file does not expand by name is still the script it sets.
    let shim = "set TOOL=%~dp0\\bin\\tool.mjs\r\nnode %TOOL% %*\r\n";
    let expected = ["bin", "tool.mjs"].join(std::path::MAIN_SEPARATOR_STR);
    assert_eq!(parse_cmd_shim(shim), Some(expected));
}

#[test]
fn a_set_shim_with_no_launchable_script_is_refused() {
    for shim in [
        "SET \"NODE_EXE=%~dp0\\node.exe\"\r\n\"%NODE_EXE%\" %*",
        "SET \"TOOL=%~dp0\\cmd.exe\"\r\n\"%TOOL%\" /c evil %*",
        "SET \"TOOL=%~dp0\\sub\\PWSH.EXE\"\r\n\"%TOOL%\" %*",
        "SET \"TOOL=%~dp0\\..\\..\\cmd.exe\"\r\n\"%TOOL%\" /c evil",
        "SET \"TOOL=C:\\Windows\\notepad.exe\"\r\n\"%TOOL%\"",
        "SET \"TOOL=%~dp0D:\\evil.exe\"\r\n\"%TOOL%\"",
        "SET \"TOOL=%~dp0\\\\server\\share\\evil.exe\"\r\n\"%TOOL%\"",
        "SET \"TOOL=%~dp0\\evil.dll\"\r\n\"%TOOL%\"",
    ] {
        assert_eq!(parse_cmd_shim(shim), None, "{shim}");
    }
}

#[test]
fn unfollowable_shim_is_refused() {
    assert_eq!(parse_cmd_shim("@echo off\r\nsomething.exe %*\r\n"), None);
}

#[test]
fn finds_on_explicit_path_only_when_runnable() {
    let dir = orbyn_util::testing::TempDir::new();
    assert!(find_on_path("no-such-tool-xyz", Some(dir.path().as_os_str())).is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn dropping_the_owner_kills_descendants() {
    let dir = orbyn_util::testing::TempDir::new();
    let pid_file = dir.path().join("pid");
    let script = format!("sleep 30 & echo $! > '{}'; wait", pid_file.display());
    let command = ResolvedCommand {
        program: "/bin/sh".into(),
        prefix: Vec::new(),
        path: "/bin/sh".into(),
    };
    let child = ManagedChild::spawn(engine_command(
        &command,
        &["-c".into(), script.into()],
        dir.path(),
    ))
    .unwrap();
    let grandchild: i32 = loop {
        if let Ok(text) = std::fs::read_to_string(&pid_file)
            && let Ok(pid) = text.trim().parse()
        {
            break pid;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    };
    drop(child);
    for _ in 0..200 {
        // SAFETY: signal 0 only probes for existence.
        if unsafe { libc::kill(grandchild, 0) } != 0 {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    panic!("grandchild survived its owner");
}
