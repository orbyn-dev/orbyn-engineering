use std::sync::Arc;
use std::time::Duration;

use super::{
    apply_resize, checkout_input_allowed, clamp_size, exit_close_frame, lag_notice, next_output,
    resolve_exit_code,
};
use orbyn_core::host::terminal::{
    PtyChunk, PtyOutputState, PtySpec, TerminalLabel, TerminalManager, shell_command,
};
use orbyn_core::store::{Admission, NewProject, NewThread};

#[test]
fn draining_output_does_not_extend_input_or_resize_authority() {
    use super::input_allowed;
    assert!(input_allowed(false, true, PtyOutputState::Reading));
    assert!(!input_allowed(true, true, PtyOutputState::Reading));
    assert!(!input_allowed(false, false, PtyOutputState::Reading));
    assert!(!input_allowed(false, true, PtyOutputState::Ended));
    assert!(!input_allowed(false, true, PtyOutputState::Closed));
}

#[tokio::test]
async fn child_exit_does_not_discard_pending_pty_output() {
    let (output, mut receiver) = tokio::sync::broadcast::channel(4);
    let (child, _exited) = tokio::sync::watch::channel(None);
    let (completion, mut state) = tokio::sync::watch::channel(PtyOutputState::Reading);
    {
        let next = next_output(&mut receiver, &mut state);
        tokio::pin!(next);
        assert!(futures_util::poll!(&mut next).is_pending());
        child.send_replace(Some(0));
        assert!(
            futures_util::poll!(&mut next).is_pending(),
            "child exit is not PTY output EOF"
        );
        output
            .send(PtyChunk::new(b"final output".to_vec(), false))
            .unwrap();
        completion.send_replace(PtyOutputState::Ended);
        assert_eq!(next.await.unwrap(), Some(b"final output".to_vec()));
    }
    assert_eq!(next_output(&mut receiver, &mut state).await.unwrap(), None);
}

#[tokio::test]
async fn ended_output_drains_and_reports_overflow_before_closing() {
    let (output, mut receiver) = tokio::sync::broadcast::channel(2);
    let (_completion, mut state) = tokio::sync::watch::channel(PtyOutputState::Ended);
    for byte in 0..4 {
        output.send(PtyChunk::new(vec![byte], false)).unwrap();
    }
    assert!(matches!(
        next_output(&mut receiver, &mut state).await,
        Err(super::RecvError::Lagged(2))
    ));
    assert_eq!(
        next_output(&mut receiver, &mut state).await.unwrap(),
        Some(vec![2])
    );
    assert_eq!(
        next_output(&mut receiver, &mut state).await.unwrap(),
        Some(vec![3])
    );
    assert_eq!(next_output(&mut receiver, &mut state).await.unwrap(), None);
}

#[tokio::test]
async fn owner_close_does_not_wait_for_a_descendants_pty_eof() {
    let (output, mut receiver) = tokio::sync::broadcast::channel(4);
    let (completion, mut state) = tokio::sync::watch::channel(PtyOutputState::Reading);
    let next = next_output(&mut receiver, &mut state);
    tokio::pin!(next);
    assert!(futures_util::poll!(&mut next).is_pending());
    completion.send_replace(PtyOutputState::Closed);
    assert_eq!(next.await.unwrap(), None);
    output
        .send(PtyChunk::new(b"final output".to_vec(), false))
        .unwrap();
}

fn keep_alive() -> &'static str {
    if cfg!(windows) {
        "ping -n 30 127.0.0.1 >nul"
    } else {
        "sleep 30"
    }
}

#[test]
fn resize_clamp_exit_close_and_lag_notice() {
    assert_eq!(clamp_size(0, 5000), (1, 1000));
    assert_eq!(clamp_size(120, 32), (120, 32));
    let ok = exit_close_frame(Some(0));
    assert_eq!((ok.code, ok.reason.as_str()), (1000, "exited:0"));
    let none = exit_close_frame(None);
    assert_eq!((none.code, none.reason.as_str()), (1000, "exited"));
    let notice = String::from_utf8(lag_notice(42)).unwrap();
    assert!(notice.starts_with("\r\n") && notice.contains("42") && notice.ends_with("\r\n"));
}

#[tokio::test]
async fn resolve_exit_code_distinguishes_closed_vs_ended() {
    let dir = crate::routes::fixture::TempDir::new("term-exit");
    let mgr = TerminalManager::default();
    let spawn = |id: &str, cmd: &str| {
        let (program, args) = shell_command(cmd);
        let spec = PtySpec {
            program,
            args,
            cwd: dir.path().to_owned(),
            cols: 80,
            rows: 24,
            engine: false,
        };
        mgr.open_named("th", id, TerminalLabel::default(), spec)
            .unwrap();
        mgr.named("th", id).unwrap()
    };
    let done = spawn("done", "exit 7");
    let mut out = done.output_state();
    let _ = tokio::time::timeout(
        Duration::from_secs(10),
        out.wait_for(|s| *s == PtyOutputState::Ended),
    )
    .await;
    assert_eq!(
        resolve_exit_code(&done, PtyOutputState::Ended).await,
        Some(7)
    );
    assert_eq!(
        resolve_exit_code(&done, PtyOutputState::Closed).await,
        Some(7)
    );
    let live = spawn("live", keep_alive());
    assert_eq!(resolve_exit_code(&live, PtyOutputState::Closed).await, None);
    mgr.close_all();
}

#[tokio::test]
async fn checkout_input_allowed_rechecks_live_and_resize_stays_allowed() {
    assert!(checkout_input_allowed(None).await);
    let dir = crate::routes::fixture::TempDir::new("term-gate");
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let work = orbyn_core::util::canonicalize(&work).unwrap();
    let mut cfg = orbyn_core::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    cfg.engines.lookup_latest = false;
    let core = Arc::new(orbyn_core::Core::open(cfg).unwrap());
    let project = core
        .store
        .add_project(NewProject {
            path: &work.to_string_lossy(),
            name: "w",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "t").unwrap();
    let row = &core
        .explorer_worktrees(&project.id, None, true)
        .await
        .unwrap()
        .worktrees[0];
    let rev = row.checkout_revision.as_deref().unwrap();
    let checkout = Arc::new(
        core.code_checkout(&project.id, &row.id, None, rev)
            .await
            .unwrap(),
    );
    // Writable initially.
    assert!(checkout_input_allowed(Some(&checkout)).await);
    // Immediately denied when project trust is revoked (no 500ms TTL cache bypass).
    core.store.untrust_project_for_test(&project.id);
    assert!(!checkout_input_allowed(Some(&checkout)).await);
    // Re-trusting restores access, and admitting an active run immediately locks input.
    core.store.trust_project(&project.id, "t").unwrap();
    assert!(checkout_input_allowed(Some(&checkout)).await);
    let thread = core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "t".into(),
            engine: "codex".into(),
            model: None,
            cwd: work.to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    core.store
        .admit_run(Admission {
            thread_id: &thread.id,
            prompt: "go",
            actor: "t",
        })
        .unwrap();
    assert!(!checkout_input_allowed(Some(&checkout)).await);
    // Resize frames stay safe & clamped even while the checkout is locked; malformed JSON is ignored.
    let (program, args) = shell_command(keep_alive());
    let spec = PtySpec {
        program,
        args,
        cwd: work,
        cols: 80,
        rows: 24,
        engine: false,
    };
    core.terminals
        .open_named(&thread.id, "t1", TerminalLabel::default(), spec)
        .unwrap();
    let pty = core.terminals.named(&thread.id, "t1").unwrap();
    apply_resize(&pty, "not-json");
    assert!(!pty.repainting());
    apply_resize(&pty, r#"{"cols":5000,"rows":0}"#);
    assert!(pty.repainting());
    core.terminals.close_all();
}
