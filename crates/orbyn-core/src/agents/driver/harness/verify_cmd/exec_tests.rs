use std::ffi::OsString;
#[cfg(unix)]
use std::path::Path;
use std::sync::Arc;
#[cfg(unix)]
use std::time::{Duration, Instant};

use orbyn_harness::StepReceiptState;
use tokio_util::sync::CancellationToken;

use super::exec::{build_minimal_env, redact_stream};
use super::tests::{Fixture, ScriptedGate, py_profile};
use super::{CommandApprovalDecision, VerificationOutcome, probe_verification_confinement};

fn descendant_script(pid_name: &str) -> String {
    format!(
        "import os, subprocess, sys, time; \
         p = subprocess.Popen([sys.executable, '-c', 'import time; time.sleep(30)']); \
         open('{pid_name}.tmp', 'w').write(str(p.pid)); \
         os.replace('{pid_name}.tmp', '{pid_name}'); \
         time.sleep(30)"
    )
}

#[cfg(unix)]
async fn wait_for_file(path: &Path, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if path.is_file() {
            return true;
        }
        tokio::task::yield_now().await;
    }
    path.is_file()
}

#[cfg(unix)]
async fn assert_descendant_exited(pid_file: &Path) {
    if let Ok(raw_pid) = std::fs::read_to_string(pid_file)
        && let Ok(pid) = raw_pid.trim().parse::<i32>()
    {
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut exited = false;
        while Instant::now() < deadline {
            // SAFETY: `kill(pid, 0)` only probes process existence without sending a signal.
            if unsafe { libc::kill(pid, 0) } != 0 {
                exited = true;
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(
            exited,
            "owned descendant pid {pid} survived process-tree kill"
        );
    }
}

#[tokio::test]
async fn approved_command_passes_captures_bounded_output_and_exit_failed_preserves_stderr() {
    if !probe_verification_confinement().is_supported() {
        return;
    }
    let f = Fixture::new();
    let host = f.host(
        ScriptedGate::always_approve(),
        vec![
            py_profile(
                "check-ok",
                "print('verify-ok'); print('X' * 500)",
                5_000,
                64,
            ),
            py_profile(
                "check-fail",
                "import sys; sys.stderr.write('assertion failed at line 42\\n'); sys.exit(7)",
                5_000,
                1024,
            ),
        ],
    );

    match f.run(&host, 0, "call-ok", "check-ok").await {
        VerificationOutcome::Passed {
            exit_code,
            stdout,
            truncated,
            ..
        } => {
            assert_eq!(exit_code, 0);
            assert!(stdout.contains("verify-ok"), "stdout was: {stdout}");
            assert!(truncated, "expected stdout over 64 bytes to be truncated");
            assert!(stdout.len() <= 64);
        }
        other => panic!("expected Passed, got {other:?}"),
    }

    match f.run(&host, 1, "call-fail", "check-fail").await {
        VerificationOutcome::ExitFailed {
            exit_code, stderr, ..
        } => {
            assert_eq!(exit_code, 7);
            assert!(stderr.contains("assertion failed at line 42"));
        }
        other => panic!("expected ExitFailed, got {other:?}"),
    }

    let receipts = f.receipts();
    assert_eq!(receipts.len(), 2);
    assert_eq!(receipts[0].state, StepReceiptState::Completed);
    assert_eq!(receipts[1].state, StepReceiptState::Failed);
}

#[tokio::test]
async fn minimal_env_strips_secrets_and_relative_path_and_redacts_bounded_output() {
    let secrets = [
        "OPENAI_API_KEY",
        "DEEPSEEK_API_KEY",
        "ANTHROPIC_API_KEY",
        "GITHUB_TOKEN",
        "ORBYN_SESSION_TOKEN",
        "ORBYN_ACCOUNT_KEY",
        "AWS_SECRET_ACCESS_KEY",
    ];
    let mut inherited: Vec<(OsString, OsString)> = vec![
        ("HOME".into(), "/tmp/home".into()),
        ("LANG".into(), "C.UTF-8".into()),
    ];
    for k in secrets {
        inherited.push((k.into(), "secret-val-123456".into()));
    }
    let dirty_path = if cfg!(windows) {
        r".;;relative\bin;C:\Windows\System32"
    } else {
        ".::relative/bin:/usr/bin:/bin"
    };
    let minimal = build_minimal_env(&inherited, Some(std::ffi::OsStr::new(dirty_path)));
    let keys: Vec<String> = minimal
        .iter()
        .map(|(k, _)| k.to_string_lossy().into_owned())
        .collect();
    assert!(keys.contains(&"HOME".to_owned()) && keys.contains(&"PATH".to_owned()));
    assert!(keys.contains(&"GIT_CONFIG_NOSYSTEM".to_owned()));
    for secret_key in secrets {
        assert!(!keys.iter().any(|k| k == secret_key), "{secret_key} leaked");
    }
    let cleaned_path = minimal
        .iter()
        .find(|(k, _)| k == "PATH")
        .map(|(_, v)| v.as_os_str())
        .expect("PATH kept");
    for entry in std::env::split_paths(cleaned_path) {
        assert!(
            !entry.as_os_str().is_empty() && entry.is_absolute(),
            "relative or empty PATH entry survived: {entry:?}"
        );
    }

    // Verify post-redaction max_output_bytes bound never splits `[hidden: ...]` markers.
    let (bounded, capped) = redact_stream(b"prefix sk-live-secret1234567890 suffix", 12);
    assert!(capped && bounded.len() <= 12 && !bounded.contains("[hidden:"));

    if !probe_verification_confinement().is_supported() {
        return;
    }
    let f = Fixture::new();
    let script = concat!(
        "import os, sys; ",
        "leaked = [k for k in os.environ if k in ('OPENAI_API_KEY','DEEPSEEK_API_KEY','ANTHROPIC_API_KEY','ORBYN_SESSION_TOKEN')]; ",
        "print('LEAKED=' + ','.join(leaked)); ",
        "print('OPENAI_API_KEY=sk-live-secret1234567890'); ",
        "sys.stderr.write('Authorization: Bearer supersecrettoken12345\\n')",
    );
    let host = f.host(
        ScriptedGate::always_approve(),
        vec![py_profile("env-and-redact", script, 5_000, 2048)],
    );

    match f.run(&host, 0, "call-redact", "env-and-redact").await {
        VerificationOutcome::Passed { stdout, stderr, .. } => {
            assert!(stdout.contains("LEAKED=\n") || stdout.contains("LEAKED=\r\n"));
            assert!(!stdout.contains("sk-live-secret1234567890"));
            assert!(!stderr.contains("supersecrettoken12345"));
            assert!(stdout.contains("[hidden:") && stderr.contains("[hidden:"));
        }
        other => panic!("expected Passed, got {other:?}"),
    }

    let stored = f.receipts()[0].redacted_result.clone().unwrap_or_default();
    assert!(!stored.contains("sk-live-secret1234567890"));
    assert!(!stored.contains("supersecrettoken12345"));
}

#[tokio::test]
async fn confined_command_cannot_read_closed_data_dir() {
    if !probe_verification_confinement().is_supported() {
        return;
    }
    let f = Fixture::new();
    let closed_secret = f.data_dir.join("closed_secret.txt");
    std::fs::write(&closed_secret, "TOP_SECRET_DATA").expect("write closed secret");
    let script = format!(
        "open({:?}).read()",
        closed_secret.to_string_lossy().as_ref()
    );
    let host = f.host(
        ScriptedGate::always_approve(),
        vec![py_profile("probe-data", &script, 5_000, 1024)],
    );

    let outcome = f.run(&host, 0, "call-confine", "probe-data").await;
    match outcome {
        VerificationOutcome::ExitFailed { stdout, .. } => {
            assert!(!stdout.contains("TOP_SECRET_DATA"));
        }
        other => panic!("expected confinement to block reading data_dir, got {other:?}"),
    }
}

#[tokio::test]
async fn timeout_kills_child_and_owned_descendant_returning_timed_out() {
    if !probe_verification_confinement().is_supported() {
        return;
    }
    let f = Fixture::new();
    let pid_file = f.checkout.join("timeout_descendant.pid");
    let script = descendant_script("timeout_descendant.pid");
    let host = f.host(
        ScriptedGate::always_approve(),
        vec![py_profile("slow-verify", &script, 800, 1024)],
    );

    let outcome = f.run(&host, 0, "call-timeout", "slow-verify").await;
    assert!(matches!(outcome, VerificationOutcome::TimedOut { .. }));
    #[cfg(unix)]
    assert_descendant_exited(&pid_file).await;
    let _ = pid_file;
}

#[tokio::test]
async fn cancellation_kills_child_and_owned_descendant_returning_cancelled() {
    if !probe_verification_confinement().is_supported() {
        return;
    }
    let f = Fixture::new();
    let pid_file = f.checkout.join("cancel_descendant.pid");
    let script = descendant_script("cancel_descendant.pid");
    let host = Arc::new(f.host(
        ScriptedGate::always_approve(),
        vec![py_profile("cancel-verify", &script, 15_000, 1024)],
    ));
    let cancel = CancellationToken::new();

    let (h, run_id, thread_id, project_id, checkout, run_cancel) = (
        Arc::clone(&host),
        f.run_id.clone(),
        f.thread_id.clone(),
        f.project_id.clone(),
        f.checkout.clone(),
        cancel.clone(),
    );
    let handle = tokio::spawn(async move {
        h.run_verification(
            &run_id,
            &thread_id,
            &project_id,
            &checkout,
            0,
            "call-cancel",
            "cancel-verify",
            run_cancel,
        )
        .await
    });

    #[cfg(unix)]
    assert!(wait_for_file(&pid_file, Duration::from_secs(5)).await);
    cancel.cancel();

    let outcome = handle.await.expect("verification task joined");
    assert!(matches!(outcome, VerificationOutcome::Cancelled { .. }));
    #[cfg(unix)]
    assert_descendant_exited(&pid_file).await;
    let _ = pid_file;
}

#[tokio::test]
async fn denied_second_invocation_returns_denied_without_executing() {
    if !probe_verification_confinement().is_supported() {
        return;
    }
    let f = Fixture::new();
    let gate = ScriptedGate::sequence(vec![
        CommandApprovalDecision::Approved,
        CommandApprovalDecision::Denied("user denied second verification".into()),
    ]);
    let host = f.host(
        gate.clone(),
        vec![
            py_profile(
                "verify-1",
                "open('run1.marker', 'w').write('ok')",
                5_000,
                512,
            ),
            py_profile(
                "verify-2",
                "open('run2.marker', 'w').write('ok')",
                5_000,
                512,
            ),
        ],
    );

    assert!(matches!(
        f.run(&host, 0, "call-1", "verify-1").await,
        VerificationOutcome::Passed { .. }
    ));
    assert!(f.checkout.join("run1.marker").is_file());

    assert_eq!(
        f.run(&host, 1, "call-2", "verify-2").await,
        VerificationOutcome::Denied {
            reason: "user denied second verification".into()
        }
    );
    assert!(!f.checkout.join("run2.marker").exists());
    assert_eq!(gate.calls(), 2);

    let receipts = f.receipts();
    assert_eq!(receipts.len(), 2);
    assert_eq!(receipts[0].state, StepReceiptState::Completed);
    assert_eq!(receipts[1].state, StepReceiptState::Denied);
}

#[cfg(unix)]
#[tokio::test]
async fn receipt_finalization_failure_returns_unknown_instead_of_passed() {
    if !probe_verification_confinement().is_supported() {
        return;
    }
    let f = Fixture::new();
    let started = f.checkout.join("started.flag");
    let release = f.checkout.join("release.flag");
    let host = Arc::new(f.host(
        ScriptedGate::always_approve(),
        vec![py_profile(
            "wait-release",
            "import os, time\nopen('started.tmp', 'w').write('1')\nos.replace('started.tmp', 'started.flag')\ndeadline = time.monotonic() + 4.0\nwhile not os.path.exists('release.flag') and time.monotonic() < deadline: time.sleep(0.01)\nprint('done')\n",
            5_000,
            512,
        )],
    ));

    let run_host = Arc::clone(&host);
    let run_id = f.run_id.clone();
    let thread_id = f.thread_id.clone();
    let project_id = f.project_id.clone();
    let checkout = f.checkout.clone();
    let handle = tokio::spawn(async move {
        run_host
            .run_verification(
                &run_id,
                &thread_id,
                &project_id,
                &checkout,
                0,
                "call-finalize-fail",
                "wait-release",
                CancellationToken::new(),
            )
            .await
    });

    assert!(
        wait_for_file(&started, Duration::from_secs(3)).await,
        "confined verification process did not start"
    );
    let conn = rusqlite::Connection::open(f.data_dir.join("orbyn.sqlite3")).unwrap();
    conn.execute_batch("DROP TABLE harness_step_receipts")
        .unwrap();
    std::fs::write(&release, "go").unwrap();

    let outcome = handle.await.expect("join verification task");
    assert!(
        matches!(
            outcome,
            VerificationOutcome::Unknown { ref reason }
                if reason.contains("failed to finalize verification step receipt")
        ),
        "expected Unknown on receipt finalization failure, got {outcome:?}"
    );
}
