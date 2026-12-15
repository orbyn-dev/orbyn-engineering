use std::time::Duration;

use orbyn_contracts::{AccountApprovalState, AccountConnectState, AccountSignInOutcome};
use serde_json::json;

use super::super::{dev, set, until};
use super::first_sync::with_settings;
use super::*;
use crate::account::dev::{Answer, PASSWORD};
use crate::account::settings_record::ZONE;
use crate::account::{ConfirmFor, FirstSync, SyncState};
use crate::testing::TempDir;

#[tokio::test]
async fn a_second_look_at_an_allowed_request_keeps_the_session_the_first_made() {
    let dir = TempDir::new();
    let core = dev(&dir, "twice");
    asking(&core, "late@example.com").await;
    let serial = core.account.approval_serial().await.unwrap();
    core.account.stand_in().answer(Answer::Allow);
    let session = crate::account::SessionInfo {
        email: "late@example.com".into(),
        device_id: "dev-this".into(),
        device_name: "This computer".into(),
    };
    // Two looks both heard "allowed" from the Engine; the second arrives after the first signed in.
    core.account.poll_approval().await.unwrap();
    let first = core
        .account
        .submit_digits(typed(&shown(&core)))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.state, AccountApprovalState::Approved);
    assert_eq!(
        core.account
            .finish_approval("req-mine", serial, session)
            .await
            .unwrap(),
        None
    );
    assert!(core.account.view("macos").await.session.is_some());
    assert!(
        core.account.stand_in().signed_in(),
        "the Engine session was not ended"
    );
    // And a second poll through the route does the same.
    assert_eq!(core.account.poll_approval().await.unwrap(), None);
    assert!(core.account.stand_in().signed_in());
    core.account.pause_sync().await.unwrap();
}

#[tokio::test]
async fn the_same_account_in_another_case_keeps_its_record_and_unsent_changes() {
    let dir = TempDir::new();
    let core = with_settings(&dir, "case").await;
    let a = &core.account;
    a.sign_in("dev@example.com", pw(PASSWORD)).await.unwrap();
    a.connect(FirstSync::Combine, None).await.unwrap();
    until(&core, |c| {
        matches!(c.account.status().state, SyncState::Online)
    })
    .await;
    a.stand_in().zones().set_online(false);
    set(&core, "preview_appearance", json!("light"));
    a.sign_out(false).await.unwrap();
    let waiting = core.store.account_outbox_len(ZONE).unwrap();
    assert!(waiting > 0);
    // Signing in again with the address in another case is the same account; offline, so the
    // worker cannot upload and empty the outbox before it is looked at.
    a.sign_in(" Dev@Example.com ", pw(PASSWORD)).await.unwrap();
    assert_eq!(core.store.account_outbox_len(ZONE).unwrap(), waiting);
    assert!(!core.store.account_record(ZONE).unwrap().is_empty());
    let owner = core.store.account_owner(ZONE).unwrap().unwrap();
    assert!(owner.eq_ignore_ascii_case("dev@example.com"));
    core.account.pause_sync().await.unwrap();
}

#[tokio::test]
async fn a_row_from_before_the_owner_was_recorded_is_claimed_not_dropped() {
    let dir = TempDir::new();
    let core = with_settings(&dir, "null-owner").await;
    let a = &core.account;
    a.sign_in("dev@example.com", pw(PASSWORD)).await.unwrap();
    a.connect(FirstSync::Combine, None).await.unwrap();
    until(&core, |c| {
        matches!(c.account.status().state, SyncState::Online)
    })
    .await;
    a.stand_in().zones().set_online(false);
    set(&core, "preview_appearance", json!("light"));
    a.sign_out(false).await.unwrap();
    core.store.account_forget_owner(ZONE).unwrap();
    let waiting = core.store.account_outbox_len(ZONE).unwrap();
    assert!(waiting > 0);
    a.stand_in().zones().set_online(true);
    a.sign_in("dev@example.com", pw(PASSWORD)).await.unwrap();
    assert_eq!(
        core.store.account_owner(ZONE).unwrap().as_deref(),
        Some("dev@example.com")
    );
    assert!(!core.store.account_record(ZONE).unwrap().is_empty());
    core.account.pause_sync().await.unwrap();
}

#[tokio::test]
async fn an_ended_session_is_told_once_and_not_after_the_persons_own_sign_out_everywhere() {
    let dir = TempDir::new();
    let core = dev(&dir, "ended");
    let a = &core.account;
    assert!(!a.view("macos").await.ended_notice);
    a.sign_in("dev@example.com", pw(PASSWORD)).await.unwrap();
    // The service ends the session: the next authenticated call finds out.
    a.stand_in().sign_out_elsewhere();
    assert_eq!(code(a.devices().await.unwrap_err()), "session_ended");
    assert!(a.view("macos").await.ended_notice);
    // A new window, a remount or a reload sees the same, until it is dismissed once.
    assert!(a.view("macos").await.ended_notice);
    a.ended_seen().await.unwrap();
    assert!(!a.view("macos").await.ended_notice);
    // A new sign-in and a new ending are told again.
    a.sign_in("dev@example.com", pw(PASSWORD)).await.unwrap();
    a.stand_in().sign_out_elsewhere();
    assert_eq!(code(a.devices().await.unwrap_err()), "session_ended");
    assert!(a.view("macos").await.ended_notice);
    // Signing out everywhere is the person\'s own doing.
    a.sign_in("dev@example.com", pw(PASSWORD)).await.unwrap();
    a.confirm(ConfirmFor::SignOutEverywhere, pw(PASSWORD))
        .await
        .unwrap();
    let token = a
        .require_confirmed_last(ConfirmFor::SignOutEverywhere)
        .await
        .unwrap();
    a.sign_out_everywhere(token).await.unwrap();
    assert!(!a.view("macos").await.ended_notice);
}

#[tokio::test]
async fn dismissing_while_signed_in_does_not_hide_the_next_real_notice() {
    let dir = TempDir::new();
    let core = dev(&dir, "early-dismiss");
    let a = &core.account;
    a.sign_in("dev@example.com", pw(PASSWORD)).await.unwrap();
    // A stale tab or an engine calls it early, while nothing has ended.
    a.ended_seen().await.unwrap();
    a.stand_in().sign_out_elsewhere();
    assert_eq!(code(a.devices().await.unwrap_err()), "session_ended");
    assert!(
        a.view("macos").await.ended_notice,
        "the real notice is still told"
    );
    a.ended_seen().await.unwrap();
    assert!(!a.view("macos").await.ended_notice);
}

#[tokio::test]
async fn signing_up_on_a_computer_with_settings_asks_how_to_join_them() {
    let dir = TempDir::new();
    let core = with_settings(&dir, "signup-asks").await;
    let a = &core.account;
    a.start_sign_up(
        crate::account::dev::INVITE,
        "fresh@example.com",
        pw("a fresh throwaway phrase"),
    )
    .await
    .unwrap();
    a.verify_email_code(crate::account::dev::EMAIL_CODE)
        .await
        .unwrap();
    let view = a.view("macos").await;
    assert_eq!(view.session.unwrap().email, "fresh@example.com");
    assert_eq!(view.connect, AccountConnectState::Needed);
    assert_eq!(a.status().state, SyncState::NotConnected);
    assert!(a.stand_in().zones().zone(ZONE).is_none());
}

#[tokio::test]
async fn a_second_cancel_waits_for_the_first_and_no_tab_is_told_cancelled_early() {
    let dir = TempDir::new();
    let core = dev(&dir, "twice");
    asking(&core, "blip@example.com").await;
    let (first, second, polled) = tokio::join!(
        core.account.cancel_second_factor(),
        core.account.cancel_second_factor(),
        core.account.poll_approval()
    );
    // The first cancel failed (the Engine blipped): it said so, the second one went through
    // after it, and nothing answered "cancelled" while the request was still live.
    assert_eq!(code(first.unwrap_err()), "account_offline");
    second.unwrap();
    // The sign-in was still waiting for a poll that came in during the cancel.
    assert!(polled.unwrap().is_some());
    assert_eq!(
        core.account.stand_in().cancelled(),
        vec!["req-mine".to_owned()]
    );
    assert!(core.account.view("macos").await.approval.is_none());
}

#[tokio::test]
async fn a_failed_cancel_keeps_the_same_request_for_the_retry() {
    let dir = TempDir::new();
    let core = dev(&dir, "meanwhile");
    asking(&core, "blip@example.com").await;
    assert_eq!(
        code(core.account.cancel_second_factor().await.unwrap_err()),
        "account_offline"
    );
    // Still the same waiting request, not a copy: a second cancel ends exactly that one.
    assert_eq!(
        core.account.view("macos").await.approval.unwrap().state,
        AccountApprovalState::Waiting
    );
    core.account.cancel_second_factor().await.unwrap();
    assert!(core.account.view("macos").await.approval.is_none());
}

#[tokio::test]
async fn a_sign_in_that_reuses_the_id_is_not_touched_by_a_cancel_in_flight() {
    let dir = TempDir::new();
    let core = dev(&dir, "reuse");
    asking(&core, "late@example.com").await;
    // Tab A cancels while tab B signs in again: B's request has the same id. A look that
    // arrives while the cancel is on its way still finds the sign-in waiting, not gone.
    let (cancel, polled, again) = tokio::join!(
        core.account.cancel_second_factor(),
        core.account.poll_approval(),
        core.account.sign_in("late@example.com", pw(PASSWORD))
    );
    assert_eq!(
        polled
            .unwrap()
            .expect("the request was still there while the cancel was on its way")
            .state,
        AccountApprovalState::Waiting
    );
    cancel.unwrap();
    assert_eq!(again.unwrap(), AccountSignInOutcome::AwaitingApproval);
    assert_eq!(
        core.account.view("macos").await.approval.unwrap().state,
        AccountApprovalState::Waiting
    );
    assert_eq!(core.account.stand_in().cancelled().len(), 1);
}

#[tokio::test]
async fn an_older_answer_does_not_touch_a_sign_in_that_reused_the_id() {
    let dir = TempDir::new();
    let core = dev(&dir, "older-answer");
    asking(&core, "late@example.com").await;
    let older = core.account.approval_serial().await.unwrap();
    // The person gives that request up and signs in again: the new request has the same id.
    core.account.cancel_second_factor().await.unwrap();
    assert_eq!(
        core.account
            .sign_in("late@example.com", pw(PASSWORD))
            .await
            .unwrap(),
        AccountSignInOutcome::AwaitingApproval
    );
    let session = crate::account::SessionInfo {
        email: "late@example.com".into(),
        device_id: "dev-this".into(),
        device_name: "This computer".into(),
    };
    // The older answer arrives late: it is not the live request, so nobody signs in and the
    // newer request keeps waiting for its own answer.
    assert_eq!(
        core.account
            .finish_approval("req-mine", older, session)
            .await
            .unwrap(),
        None
    );
    let view = core.account.view("macos").await;
    assert_eq!(
        view.approval.unwrap().state,
        AccountApprovalState::Waiting,
        "the newer request is still open"
    );
    assert!(view.session.is_none(), "the older answer signed nobody in");
}

#[tokio::test]
async fn a_cancel_that_finds_the_sign_in_finished_does_not_sign_this_computer_out() {
    let dir = TempDir::new();
    let core = dev(&dir, "finished");
    asking(&core, "late@example.com").await;
    core.account.stand_in().answer(Answer::Allow);
    core.account.poll_approval().await.unwrap();
    let right = shown(&core);
    let (done, cancel) = tokio::join!(
        biased;
        core.account.submit_digits(typed(&right)),
        core.account.cancel_second_factor()
    );
    cancel.unwrap();
    done.unwrap();
    assert!(core.account.view("macos").await.session.is_some());
    assert!(!matches!(
        core.account.status().state,
        SyncState::SignedOut { .. }
    ));
    core.account.pause_sync().await.unwrap();
}

#[tokio::test]
async fn a_cancel_that_started_first_prevents_a_late_approval_from_establishing_a_session() {
    let dir = TempDir::new();
    let core = dev(&dir, "cancelling");
    asking(&core, "late@example.com").await;
    let serial = core.account.approval_serial().await.unwrap();
    // The stand-in yields during cancellation while the request still looks open.
    let (cancel, accepted) = tokio::join!(
        biased;
        core.account.cancel_second_factor(),
        core.account.finish_approval("req-mine", serial, late_session())
    );
    cancel.unwrap();
    assert!(accepted.unwrap().is_none());
    let view = core.account.view("macos").await;
    assert!(view.session.is_none() && view.approval.is_none());
    assert!(!core.account.stand_in().signed_in());
}

fn late_session() -> crate::account::SessionInfo {
    crate::account::SessionInfo {
        email: "late@example.com".into(),
        device_id: "dev-this".into(),
        device_name: "This computer".into(),
    }
}

/// Request A is given up, request B reuses the id and is still open, and then A's answer
/// arrives late: A's session may already sit in the Engine.
async fn a_late_answer_for_an_older_request(core: &crate::Core) {
    asking(core, "late@example.com").await;
    let older = core.account.approval_serial().await.unwrap();
    core.account.cancel_second_factor().await.unwrap();
    asking(core, "late@example.com").await;
    assert_eq!(
        core.account
            .finish_approval("req-mine", older, late_session())
            .await
            .unwrap(),
        None
    );
    assert_eq!(
        core.account.stand_in().sign_outs(),
        0,
        "B still needs the Engine's state, so nothing is ended yet"
    );
}

#[tokio::test]
async fn a_late_answer_is_ended_once_the_newer_request_is_cancelled() {
    let dir = TempDir::new();
    let core = dev(&dir, "owed-cancel");
    a_late_answer_for_an_older_request(&core).await;
    core.account.cancel_second_factor().await.unwrap();
    assert_eq!(core.account.stand_in().sign_outs(), 1);
    // Leaving again ends nothing more.
    core.account.cancel_second_factor().await.unwrap();
    assert_eq!(core.account.stand_in().sign_outs(), 1);
}

#[tokio::test]
async fn a_late_answer_is_ended_once_the_newer_request_is_denied() {
    let dir = TempDir::new();
    let core = dev(&dir, "owed-deny");
    a_late_answer_for_an_older_request(&core).await;
    core.account.stand_in().answer(Answer::Deny);
    let shown = core.account.poll_approval().await.unwrap().unwrap();
    assert_eq!(shown.state, AccountApprovalState::Denied);
    assert_eq!(core.account.stand_in().sign_outs(), 1);
    core.account.poll_approval().await.unwrap();
    core.account.cancel_second_factor().await.unwrap();
    assert_eq!(core.account.stand_in().sign_outs(), 1);
}

#[tokio::test]
async fn a_late_answer_is_ended_once_the_newer_request_times_out() {
    let dir = TempDir::new();
    let core = dev(&dir, "owed-expire");
    a_late_answer_for_an_older_request(&core).await;
    core.account.set_approval_life(Duration::ZERO);
    let shown = core.account.poll_approval().await.unwrap().unwrap();
    assert_eq!(shown.state, AccountApprovalState::TimedOut);
    assert_eq!(core.account.stand_in().sign_outs(), 1);
}

#[tokio::test]
async fn a_late_answer_does_not_end_the_session_of_the_newer_request_that_signs_in() {
    let dir = TempDir::new();
    let core = dev(&dir, "owed-signs-in");
    a_late_answer_for_an_older_request(&core).await;
    core.account.stand_in().answer(Answer::Allow);
    core.account.poll_approval().await.unwrap();
    let done = core
        .account
        .submit_digits(typed(&shown(&core)))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(done.state, AccountApprovalState::Approved);
    assert_eq!(core.account.stand_in().sign_outs(), 0);
    assert!(core.account.stand_in().signed_in());
    assert!(core.account.view("macos").await.session.is_some());
    assert!(!core.account.owed_sign_out().await);
    core.account.pause_sync().await.unwrap();
}

#[tokio::test]
async fn a_late_answer_with_no_newer_request_is_ended_at_once() {
    let dir = TempDir::new();
    let core = dev(&dir, "owed-none");
    asking(&core, "late@example.com").await;
    let serial = core.account.approval_serial().await.unwrap();
    core.account.cancel_second_factor().await.unwrap();
    assert_eq!(
        core.account
            .finish_approval("req-mine", serial, late_session())
            .await
            .unwrap(),
        None
    );
    assert_eq!(core.account.stand_in().sign_outs(), 1);
    assert!(!core.account.owed_sign_out().await);
}

#[tokio::test]
async fn the_persons_own_sign_out_clears_a_sign_out_still_owed() {
    let dir = TempDir::new();
    let core = dev(&dir, "owed-own");
    let a = &core.account;
    a.sign_in("dev@example.com", pw(PASSWORD)).await.unwrap();
    a.owe_sign_out().await;
    a.sign_out(false).await.unwrap();
    assert!(!a.owed_sign_out().await);
    assert_eq!(a.stand_in().sign_outs(), 1);
    // A later request that ends does not end a session a second time.
    asking(&core, "late@example.com").await;
    a.cancel_second_factor().await.unwrap();
    assert_eq!(a.stand_in().sign_outs(), 1);
}
