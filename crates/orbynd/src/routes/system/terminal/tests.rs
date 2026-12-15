use super::next_output;
use orbyn_core::host::terminal::{PtyChunk, PtyOutputState};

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
