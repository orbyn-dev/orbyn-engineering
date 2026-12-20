//! A new device signing in with a trusted device's help, and joining this computer's settings
//! to the account's the first time. The stand-in plays the account server; `answer` plays the
//! trusted device. Nothing here touches a network.

use std::time::Duration;

use orbyn_contracts::{AccountApprovalState, AccountSignInOutcome};

use super::dev;
use crate::CoreError;
use crate::account::ApprovalDigits;
use crate::account::dev::{Answer, PASSWORD};
use crate::account::settings_record as record;
use crate::account::{ConfirmFor, DeviceError, FirstSync, Password, SyncState};
use crate::testing::TempDir;

fn pw(text: &str) -> Password {
    Password::new(text.to_owned())
}

fn pref(key: &str, value: serde_json::Value) -> (String, serde_json::Value) {
    let staged = record::stage_preference(key, None, Some(&value));
    let Some(record::Staged::Field { name, value }) = staged.into_iter().next() else {
        panic!("a preference stages one field")
    };
    (name, value)
}

async fn confirmed(
    a: &crate::account::AccountCenter,
    first: FirstSync,
) -> crate::account::Confirmed {
    a.confirm(ConfirmFor::ConnectSettings(first), pw(PASSWORD))
        .await
        .unwrap();
    a.require_confirmed_last(ConfirmFor::ConnectSettings(first))
        .await
        .unwrap()
}

fn code(error: CoreError) -> &'static str {
    error.code()
}

async fn asking(core: &crate::Core, email: &str) {
    let outcome = core.account.sign_in(email, pw(PASSWORD)).await.unwrap();
    assert_eq!(outcome, AccountSignInOutcome::AwaitingApproval);
}

/// The digits as the person reads them off the trusted device, and an entry that can never match them.
fn shown(core: &crate::Core) -> String {
    core.account
        .stand_in()
        .shown_digits()
        .expect("the trusted device showed digits")
}

/// Every digit changed, so the entry cannot equal `right`.
fn wrong_for(right: &str) -> String {
    right
        .bytes()
        .map(|byte| char::from(b'0' + (byte - b'0' + 1) % 10))
        .collect()
}

fn typed(digits: &str) -> ApprovalDigits {
    ApprovalDigits::new(digits.to_owned())
}

#[tokio::test]
async fn a_new_device_waits_without_a_session_and_is_shown_no_digits() {
    let dir = TempDir::new();
    let core = dev(&dir, "waits");
    asking(&core, "late@example.com").await;
    let view = core.account.view("macos").await;
    assert!(view.session.is_none());
    let approval = view.approval.unwrap();
    assert_eq!(approval.state, AccountApprovalState::Waiting);
    assert_eq!(approval.tries_left, None);
    assert!(approval.expires_in_secs > 590 && approval.expires_in_secs <= 600);
    let polled = core.account.poll_approval().await.unwrap().unwrap();
    assert_eq!(polled.state, AccountApprovalState::Waiting);
    assert!(core.account.view("macos").await.session.is_none());
    // Nothing has been allowed, so there are no digits anywhere; typing now is refused.
    assert!(core.account.stand_in().shown_digits().is_none());
    assert_eq!(
        code(
            core.account
                .submit_digits(typed("123456"))
                .await
                .unwrap_err()
        ),
        "request_not_allowed"
    );
}

#[tokio::test]
async fn allowing_asks_for_the_digits_and_never_signs_in_by_itself() {
    let dir = TempDir::new();
    let core = dev(&dir, "allowed");
    asking(&core, "late@example.com").await;
    core.account.stand_in().answer(Answer::Allow);
    for _ in 0..3 {
        let shown = core.account.poll_approval().await.unwrap().unwrap();
        assert_eq!(shown.state, AccountApprovalState::EnterDigits);
        assert_eq!(shown.tries_left, None);
        assert!(core.account.view("macos").await.session.is_none());
    }
    let right = shown(&core);
    let done = core
        .account
        .submit_digits(typed(&right))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(done.state, AccountApprovalState::Approved);
    let view = core.account.view("macos").await;
    assert_eq!(view.session.unwrap().email, "late@example.com");
    assert!(
        view.approval.is_none(),
        "the request is over once the digits are accepted"
    );
    assert_eq!(core.account.poll_approval().await.unwrap(), None);
    core.account.pause_sync().await.unwrap();
}

#[tokio::test]
async fn a_refusal_closes_the_request_and_signs_nobody_in() {
    let dir = TempDir::new();
    let core = dev(&dir, "closed");
    asking(&core, "late@example.com").await;
    core.account.stand_in().answer(Answer::Deny);
    let shown = core.account.poll_approval().await.unwrap().unwrap();
    assert_eq!(shown.state, AccountApprovalState::Denied);
    // It stays closed on every later look, and the screen can say so until the person leaves it.
    assert_eq!(
        core.account.poll_approval().await.unwrap().unwrap().state,
        AccountApprovalState::Denied
    );
    let view = core.account.view("macos").await;
    assert_eq!(view.approval.unwrap().state, AccountApprovalState::Denied);
    assert!(view.session.is_none());
    assert_eq!(
        core.account.status().state,
        SyncState::SignedOut { reason: None }
    );
    // Leaving clears it; asking again makes a new request.
    core.account.cancel_second_factor().await.unwrap();
    assert!(core.account.view("macos").await.approval.is_none());
}

#[tokio::test]
async fn wrong_digits_keep_the_request_open_and_count_down_the_tries() {
    let dir = TempDir::new();
    let core = dev(&dir, "wrong");
    asking(&core, "late@example.com").await;
    core.account.stand_in().answer(Answer::Allow);
    core.account.poll_approval().await.unwrap();
    let right = shown(&core);
    let wrong = wrong_for(&right);
    let first = core
        .account
        .submit_digits(typed(&wrong))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(first.state, AccountApprovalState::EnterDigits);
    assert_eq!(first.tries_left, Some(2));
    // The view the page reads says the same, and nobody is signed in.
    let view = core.account.view("macos").await;
    assert_eq!(view.approval.unwrap().tries_left, Some(2));
    assert!(view.session.is_none());
    let second = core
        .account
        .submit_digits(typed(&wrong))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(second.tries_left, Some(1));
    // A wrong entry before the right one does not stop the right one.
    let done = core
        .account
        .submit_digits(typed(&right))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(done.state, AccountApprovalState::Approved);
    assert!(core.account.view("macos").await.session.is_some());
    core.account.pause_sync().await.unwrap();
}

#[tokio::test]
async fn the_last_wrong_try_closes_the_request_and_the_right_digits_no_longer_work() {
    let dir = TempDir::new();
    let core = dev(&dir, "locked");
    asking(&core, "late@example.com").await;
    core.account.stand_in().answer(Answer::Allow);
    core.account.poll_approval().await.unwrap();
    let right = shown(&core);
    let wrong = wrong_for(&right);
    for _ in 0..2 {
        core.account.submit_digits(typed(&wrong)).await.unwrap();
    }
    let closed = core
        .account
        .submit_digits(typed(&wrong))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(closed.state, AccountApprovalState::Locked);
    assert_eq!(closed.tries_left, None);
    assert_eq!(closed.expires_in_secs, 0);
    // The right digits come too late: the request is closed and nobody is signed in.
    let after = core
        .account
        .submit_digits(typed(&right))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(after.state, AccountApprovalState::Locked);
    assert!(core.account.view("macos").await.session.is_none());
    assert_eq!(
        core.account.poll_approval().await.unwrap().unwrap().state,
        AccountApprovalState::Locked
    );
    assert_eq!(
        core.account.status().state,
        SyncState::SignedOut { reason: None }
    );
    assert!(
        core.account.stand_in().shown_digits().is_none(),
        "a locked request shows no digits"
    );
}

#[tokio::test]
async fn the_app_bounds_the_tries_itself_when_the_server_does_not_count() {
    // The stand-in plays a server that never locks: its digits are reissued with fresh tries.
    let dir = TempDir::new();
    let core = dev(&dir, "bounded");
    asking(&core, "late@example.com").await;
    core.account.stand_in().answer(Answer::Allow);
    core.account.poll_approval().await.unwrap();
    let wrong = wrong_for(&shown(&core));
    for _ in 0..crate::account::digits::TRIES {
        core.account.stand_in().refresh_digit_tries();
        core.account.submit_digits(typed(&wrong)).await.unwrap();
    }
    assert_eq!(
        core.account.view("macos").await.approval.unwrap().state,
        AccountApprovalState::Locked
    );
}

#[tokio::test]
async fn digits_that_are_not_six_digits_are_refused_and_cost_no_try() {
    let dir = TempDir::new();
    let core = dev(&dir, "malformed");
    asking(&core, "late@example.com").await;
    core.account.stand_in().answer(Answer::Allow);
    core.account.poll_approval().await.unwrap();
    for bad in ["", "12345", "1234567", "12345a", "abcdef"] {
        assert_eq!(
            code(core.account.submit_digits(typed(bad)).await.unwrap_err()),
            "invalid_digits"
        );
    }
    assert_eq!(core.account.stand_in().digit_tries_left(), Some(3));
    // Pasted with a space, as the trusted device shows them.
    let right = shown(&core);
    let pasted = format!("{} {}", &right[..3], &right[3..]);
    let done = core
        .account
        .submit_digits(typed(&pasted))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(done.state, AccountApprovalState::Approved);
    core.account.pause_sync().await.unwrap();
}

#[tokio::test]
async fn nothing_prints_the_typed_digits() {
    let dir = TempDir::new();
    let core = dev(&dir, "private");
    asking(&core, "late@example.com").await;
    core.account.stand_in().answer(Answer::Allow);
    core.account.poll_approval().await.unwrap();
    let right = shown(&core);
    let wrong = wrong_for(&right);
    assert!(!format!("{:?}", typed(&wrong)).contains(&wrong));
    let view = core
        .account
        .submit_digits(typed(&wrong))
        .await
        .unwrap()
        .unwrap();
    let text = format!("{view:?} {:?}", core.account.view("macos").await);
    assert!(!text.contains(&wrong));
    assert!(!text.contains(&right));
    let json = serde_json::to_string(&view).unwrap();
    assert!(!json.contains(&wrong));
    assert!(!json.contains(&right));
}

#[tokio::test]
async fn ten_minutes_without_an_answer_end_the_request_on_this_computers_clock() {
    let dir = TempDir::new();
    let core = dev(&dir, "expires");
    asking(&core, "late@example.com").await;
    core.account.set_approval_life(Duration::ZERO);
    let shown = core.account.poll_approval().await.unwrap().unwrap();
    assert_eq!(shown.state, AccountApprovalState::TimedOut);
    assert_eq!(shown.expires_in_secs, 0);
    assert_eq!(
        core.account.stand_in().cancelled(),
        vec!["req-mine".to_owned()]
    );
    // A late allowance changes nothing: this computer already gave the request up.
    core.account.stand_in().answer(Answer::Allow);
    assert_eq!(
        core.account.poll_approval().await.unwrap().unwrap().state,
        AccountApprovalState::TimedOut
    );
    assert!(core.account.view("macos").await.session.is_none());
}

#[tokio::test]
async fn digits_typed_after_the_ten_minutes_do_not_sign_in() {
    let dir = TempDir::new();
    let core = dev(&dir, "late-digits");
    asking(&core, "late@example.com").await;
    core.account.stand_in().answer(Answer::Allow);
    core.account.poll_approval().await.unwrap();
    let right = shown(&core);
    core.account.set_approval_life(Duration::ZERO);
    let late = core
        .account
        .submit_digits(typed(&right))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(late.state, AccountApprovalState::TimedOut);
    assert!(core.account.view("macos").await.session.is_none());
}

#[tokio::test]
async fn a_digits_call_the_server_answered_keeps_the_try_it_reserved() {
    let dir = TempDir::new();
    let core = dev(&dir, "try-kept");
    asking(&core, "late@example.com").await;
    core.account.stand_in().answer(Answer::Allow);
    core.account.poll_approval().await.unwrap();
    let right = shown(&core);
    // A 5xx reached the server, so its own count is the one that applies: the try is not given back
    // here, and the digits still finish the request on the tries that are left.
    core.account
        .stand_in()
        .fail_next_digits_with(DeviceError::Server { retryable: true });
    assert_eq!(
        code(core.account.submit_digits(typed(&right)).await.unwrap_err()),
        "account_unavailable"
    );
    assert_eq!(core.account.spent_digit_tries().await, Some(1));
    let signed = core
        .account
        .submit_digits(typed(&right))
        .await
        .unwrap()
        .expect("the allowed request is still open");
    assert_eq!(signed.state, AccountApprovalState::Approved);
    core.account.pause_sync().await.unwrap();
}

#[tokio::test]
async fn a_digits_call_that_never_reached_the_server_gives_its_try_back() {
    let dir = TempDir::new();
    let core = dev(&dir, "try-back");
    asking(&core, "late@example.com").await;
    core.account.stand_in().answer(Answer::Allow);
    core.account.poll_approval().await.unwrap();
    let right = shown(&core);
    // Nothing left this computer, so the server never counted it: the try goes back.
    core.account
        .stand_in()
        .fail_next_digits_with(DeviceError::Offline);
    assert_eq!(
        code(core.account.submit_digits(typed(&right)).await.unwrap_err()),
        "account_offline"
    );
    assert_eq!(core.account.spent_digit_tries().await, Some(0));
}

#[tokio::test]
async fn the_stand_ins_digits_die_with_the_request_not_with_the_allowance() {
    let dir = TempDir::new();
    let core = dev(&dir, "digits-life");
    let stand_in = core.account.stand_in();
    // The request lives 800 ms; the trusted device answers 150 ms into it.
    stand_in.set_incoming_life(Duration::from_millis(800));
    asking(&core, "late@example.com").await;
    stand_in.advance_clock(Duration::from_millis(150));
    stand_in.answer(Answer::Allow);
    // What is left of the request, not the full life from the allowance: the Engine issues the
    // digits inside the request they belong to.
    assert!(!stand_in.digits_expired());
    // 725 ms on, the request is 875 ms old and over its 800 ms, though only 725 ms have passed
    // since the allowance a clock that started there would still be serving.
    stand_in.advance_clock(Duration::from_millis(725));
    assert!(stand_in.digits_expired());
}

#[tokio::test]
async fn digits_that_expired_on_the_server_close_the_request_as_expired() {
    let dir = TempDir::new();
    let core = dev(&dir, "server-expiry");
    asking(&core, "late@example.com").await;
    core.account.stand_in().answer(Answer::Allow);
    core.account.poll_approval().await.unwrap();
    let right = shown(&core);
    // The request's own clock ran out on the server while this screen still showed its digits.
    core.account.stand_in().expire_digits();
    let closed = core
        .account
        .submit_digits(typed(&right))
        .await
        .unwrap()
        .expect("the request closes with a reason");
    // "Expired", not "Denied or cancelled": nobody refused this request and nobody gave it up.
    assert_eq!(closed.state, AccountApprovalState::TimedOut);
    assert!(core.account.view("macos").await.session.is_none());
}

#[tokio::test]
async fn cancelling_gives_the_request_up() {
    let dir = TempDir::new();
    let core = dev(&dir, "cancel");
    asking(&core, "late@example.com").await;
    core.account.cancel_second_factor().await.unwrap();
    assert_eq!(
        core.account.stand_in().cancelled(),
        vec!["req-mine".to_owned()]
    );
    assert!(core.account.view("macos").await.approval.is_none());
    assert_eq!(core.account.poll_approval().await.unwrap(), None);
}

#[tokio::test]
async fn a_cancel_the_service_did_not_take_is_answered_and_tried_again() {
    let dir = TempDir::new();
    let core = dev(&dir, "blip");
    asking(&core, "blip@example.com").await;
    // The Engine is unreachable: the cancel is refused and the request stays open, rather
    // than the person leaving as if the service had taken it.
    assert_eq!(
        code(core.account.cancel_second_factor().await.unwrap_err()),
        "account_offline"
    );
    assert_eq!(
        core.account.view("macos").await.approval.unwrap().state,
        AccountApprovalState::Waiting
    );
    assert!(core.account.stand_in().cancelled().is_empty());
    // The service answers again: the retry sends the cancel, and the sign-in ends.
    core.account.cancel_second_factor().await.unwrap();
    assert_eq!(
        core.account.stand_in().cancelled(),
        vec!["req-mine".to_owned()]
    );
    assert!(core.account.view("macos").await.approval.is_none());
    assert_eq!(
        core.account.status().state,
        SyncState::SignedOut { reason: None }
    );
}

#[tokio::test(start_paused = true)]
async fn the_approval_streams_send_the_state_now_then_each_change_once() {
    use crate::account::{APPROVAL_POLL, APPROVAL_REQUESTS_POLL};
    use futures_util::StreamExt;
    let dir = TempDir::new();
    let core = dev(&dir, "approval-stream");
    asking(&core, "late@example.com").await;
    let initial = core.account.poll_approval().await.unwrap();
    let mut stream = Box::pin(core.account.approval_stream(initial, APPROVAL_POLL));
    assert_eq!(
        stream.next().await.unwrap().unwrap().unwrap().state,
        AccountApprovalState::Waiting
    );
    // The countdown changes on each look, but it is not a frame.
    assert!(
        tokio::time::timeout(Duration::from_secs(5), stream.next())
            .await
            .is_err()
    );
    core.account.stand_in().answer(Answer::Allow);
    let next = tokio::time::timeout(Duration::from_secs(5), stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(next.state, AccountApprovalState::EnterDigits);
    let trusted = dev(&dir, "approval-requests-stream");
    trusted
        .account
        .sign_in("dev@example.com", pw(PASSWORD))
        .await
        .unwrap();
    let initial = trusted.account.approval_requests().await.unwrap();
    assert_eq!(initial.len(), 1);
    let mut stream = Box::pin(
        trusted
            .account
            .approval_requests_stream(initial, APPROVAL_REQUESTS_POLL),
    );
    assert_eq!(stream.next().await.unwrap().unwrap()[0].id, "req-ipad");
    assert!(
        tokio::time::timeout(Duration::from_secs(12), stream.next())
            .await
            .is_err()
    );
    trusted.account.stand_in().cancel_incoming("req-ipad");
    let next = tokio::time::timeout(Duration::from_secs(7), stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(next.is_empty());
}

mod first_sync;
mod late_cancel;
