use super::super::launch_args::{check_windows_length, prepare};
use super::catalog_and_plan::library_with_claude_files;
use super::*;
use crate::host::process::ResolvedCommand;
use crate::testing::TempDir;
use std::ffi::OsString;
use std::fs;

fn command() -> ResolvedCommand {
    ResolvedCommand {
        program: "test runner.exe".into(),
        path: "test shim.cmd".into(),
        prefix: vec!["test cli.js".into()],
    }
}

#[test]
fn windows_moves_large_context_out_of_argv_but_keeps_inline_agents_and_resume() {
    let dir = TempDir::new();
    let mut run = spec();
    run.library = dir.path().join("library");
    library_with_claude_files(&run.library);
    run.run_dir = dir.path().join("private run 🦀");
    run.context = "Handoff:\n\"quoted\" 🦀 你好 \\path\\\n".repeat(2048);
    let args = run_args(&run, &run.run_dir.join("mcp.json"));
    let command = command();
    assert!(check_windows_length(&command, &args).is_err());
    assert_eq!(prepare(&command, args.clone(), &run, false).unwrap(), args);
    let file = run.run_dir.join("context.txt");
    assert!(!file.exists());

    let prepared = prepare(&command, args.clone(), &run, true).unwrap();
    let mut expected = args;
    let flag = expected
        .iter()
        .position(|a| a == "--append-system-prompt")
        .unwrap();
    expected[flag] = "--append-system-prompt-file".into();
    expected[flag + 1] = file.clone().into();
    assert_eq!(prepared, expected);
    assert!(prepared.windows(2).any(|pair| pair[0] == "--agents" && pair[1].to_string_lossy().contains("orbyn-worker")));
    assert!(
        prepared
            .windows(2)
            .any(|pair| pair[0] == "--resume" && pair[1] == "sess")
    );
    check_windows_length(&command, &prepared).unwrap();
    assert_eq!(fs::read(&file).unwrap(), run.context.as_bytes());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    drop(dir);
    assert!(!file.exists());
}

#[test]
fn windows_rejects_oversized_remaining_arguments_before_writing_context() {
    let dir = TempDir::new();
    let mut run = spec();
    run.run_dir = dir.path().to_owned();
    run.context = "private handoff".into();
    let mut args = run_args(&run, &run.run_dir.join("mcp.json"));
    args.extend([
        OsString::from("--agents"),
        OsString::from("private agent".repeat(4096)),
    ]);
    let error = prepare(&command(), args, &run, true)
        .unwrap_err()
        .to_string();
    assert!(error.contains("Windows command line"), "{error}");
    assert!(!error.contains("private"));
    assert!(!run.run_dir.join("context.txt").exists());
}

#[test]
fn windows_counts_utf16_escaping_and_shim_prefix() {
    let mut command = command();
    check_windows_length(&command, &["中".repeat(20_000).into()]).unwrap();
    for value in ["🦀".repeat(16_384), "\"".repeat(16_384)] {
        assert!(check_windows_length(&command, &[value.into()]).is_err());
    }
    command.prefix.push("x".repeat(20_000).into());
    assert!(check_windows_length(&command, &["y".repeat(13_000).into()]).is_err());
}

#[test]
fn warm_matching_compares_context_not_the_per_run_filename() {
    let dir = TempDir::new();
    let program = dir.path().join("fake-engine.exe");
    fs::write(&program, b"fixture only").unwrap();
    let driver = ClaudeDriver::new(
        program.to_string_lossy().into_owned(),
        Duration::from_secs(1),
    );
    let mut run = spec();
    run.library = dir.path().join("library");
    run.run_dir = dir.path().join("first");
    run.context = "🦀".repeat(17_000);
    let key = driver.warm_key(&run).unwrap();
    run.run_dir = dir.path().join("second");
    assert_eq!(driver.warm_key(&run).unwrap(), key);
    run.context.push('!');
    assert_ne!(driver.warm_key(&run).unwrap(), key);
    assert!(!run.run_dir.exists());
}
