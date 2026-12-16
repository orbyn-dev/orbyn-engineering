//! Approval, cancellation, and comparison over the real device client.
use super::*;

/// Approves `NEWCOMER` while `newcomer` polls until `approve` finishes, after dismissing at `at`.
async fn approve_dismissed_at(
    at: usize,
) -> (Arc<Server>, Device, Result<ApprovalDigits, DeviceError>) {
    let (server, approver, newcomer) = pair();
    newcomer.account.expect_approval(NEWCOMER).await;
    approver.account.hook_at(at, |trusted| {
        trusted.dismissed.insert(NEWCOMER.to_owned());
    });
    let outcome = tokio::select! {
        outcome = approver.account.approve(NEWCOMER) => outcome,
        () = async {
            loop {
                let _ = newcomer.account.approval_status(NEWCOMER).await;
                tokio::task::yield_now().await;
            }
        } => unreachable!(),
    };
    (server, approver, outcome)
}

/// Digits that differ from `right` in every place.
fn other_than(right: &ApprovalDigits) -> ApprovalDigits {
    ApprovalDigits::new(
        right
            .expose()
            .chars()
            .map(|c| char::from(b'0' + (c.to_digit(10).unwrap_or(0) as u8 + 1) % 10))
            .collect(),
    )
}

#[tokio::test]
async fn a_pending_device_is_listed_as_a_request_and_allow_ends_in_the_typed_check() {
    let (server, approver, newcomer) = pair();
    let listed = approver.account.approval_requests().await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, NEWCOMER);
    assert_eq!(listed[0].device_name, "Laptop");
    assert_eq!(
        (listed[0].app.as_str(), listed[0].allowed),
        ("engineering", false)
    );
    assert_eq!(listed[0].expires_in_secs, 0, "no time left is claimed");
    assert!(
        approver
            .account
            .devices()
            .await
            .unwrap()
            .iter()
            .all(|d| d.id == APPROVER)
    );

    let digits = allow(&approver, &newcomer).await;
    assert_eq!(digits.expose().len(), 6);
    // The Engine's count of the time left is passed on for display and decides nothing.
    let left = approver.account.time_left(NEWCOMER).unwrap();
    assert!(left <= Duration::from_secs(600) && left > Duration::from_secs(500));
    // Allowed and confirmed, not yet trusted: only the typed digits finish it.
    assert!(!server.is_trusted(NEWCOMER));
    assert!(approver.account.approval_requests().await.unwrap()[0].allowed);

    // Wrong digits cost a try and leave the approval open for the right ones.
    let wrong = other_than(&digits);
    let first = newcomer.account.finish_approval(NEWCOMER, &wrong).await;
    assert_eq!(
        first.err(),
        Some(DeviceError::WrongDigits { tries_left: 2 })
    );
    let second = newcomer.account.finish_approval(NEWCOMER, &wrong).await;
    assert_eq!(
        second.err(),
        Some(DeviceError::WrongDigits { tries_left: 1 })
    );
    assert!(server.approval_open());
    let session = newcomer
        .account
        .finish_approval(NEWCOMER, &digits)
        .await
        .unwrap();
    assert_eq!(
        (session.email.as_str(), session.device_id.as_str()),
        (EMAIL, NEWCOMER)
    );
    assert!(server.is_trusted(NEWCOMER));
    // Used up: nothing signs in a second time, and the request is no longer listed.
    let again = newcomer.account.finish_approval(NEWCOMER, &digits).await;
    assert_eq!(again.err(), Some(DeviceError::RequestGone));
    assert!(
        approver
            .account
            .approval_requests()
            .await
            .unwrap()
            .is_empty()
    );
    let names: Vec<_> = approver
        .account
        .devices()
        .await
        .unwrap()
        .into_iter()
        .map(|d| d.id)
        .collect();
    assert!(names.contains(&NEWCOMER.to_owned()));
}

#[tokio::test]
async fn three_wrong_entries_close_the_approval_and_never_reach_the_engine_as_a_guess() {
    let (server, approver, newcomer) = pair();
    let digits = allow(&approver, &newcomer).await;
    let wrong = other_than(&digits);
    for _ in 0..2 {
        newcomer
            .account
            .finish_approval(NEWCOMER, &wrong)
            .await
            .unwrap_err();
    }
    let last = newcomer.account.finish_approval(NEWCOMER, &wrong).await;
    assert_eq!(last.err(), Some(DeviceError::DigitsLocked));
    assert!(!server.approval_open(), "the approval was cancelled");
    assert!(!server.is_trusted(NEWCOMER));
    assert_eq!(server.calls("/code"), 0, "no digits were sent");
}

#[tokio::test]
async fn cancel_on_the_digits_removes_the_device_and_the_new_device_sees_it_ended() {
    let (server, approver, newcomer) = pair();
    allow(&approver, &newcomer).await;
    approver.account.deny(NEWCOMER).await.unwrap();
    assert!(server.was_removed(NEWCOMER));
    let status = newcomer.account.approval_status(NEWCOMER).await;
    assert_eq!(status.err(), Some(DeviceError::RequestGone));
    assert!(
        approver
            .account
            .approval_requests()
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn a_cancel_the_engine_did_not_take_is_returned_and_the_request_is_kept() {
    let (server, approver, newcomer) = pair();
    allow(&approver, &newcomer).await;
    server.set_offline(true);
    assert_eq!(
        newcomer.account.cancel_approval(NEWCOMER).await.err(),
        Some(DeviceError::Offline)
    );
    server.set_offline(false);
    assert!(
        server.approval_open(),
        "the Engine still holds the approval"
    );
    // The request is still this computer's: it answers, and it is not joined a second time.
    assert_eq!(
        newcomer.account.approval_status(NEWCOMER).await,
        Ok(ApprovalStatus::Waiting)
    );
    assert_eq!(server.calls("/nonce"), 1);
    // The cancel handle was spent by the failed call: the next cancel lets go of the request.
    newcomer.account.cancel_approval(NEWCOMER).await.unwrap();
    assert_eq!(
        newcomer.account.approval_status(NEWCOMER).await.err(),
        Some(DeviceError::RequestGone)
    );
}

#[tokio::test]
async fn a_cancel_the_network_lost_once_reaches_the_engine_on_the_next_attempt() {
    let (server, approver, newcomer) = pair();
    allow(&approver, &newcomer).await;
    // The first attempt never reaches the Engine, so nothing was done and a second one is safe.
    server.drop_next("/cancel", 1);
    newcomer.account.cancel_approval(NEWCOMER).await.unwrap();
    assert_eq!(server.closures(), 1, "the Engine closed the approval once");
    assert!(!server.approval_open());
    assert_eq!(
        server.calls("/cancel"),
        2,
        "the lost attempt and the one that arrived"
    );
    assert_eq!(
        newcomer.account.approval_status(NEWCOMER).await.err(),
        Some(DeviceError::RequestGone)
    );
}

#[tokio::test]
async fn a_cancel_the_network_lost_twice_still_arrives_on_the_third_attempt() {
    let (server, approver, newcomer) = pair();
    allow(&approver, &newcomer).await;
    // Two retries is the whole policy: the third attempt is the last one there is.
    server.drop_next("/cancel", 2);
    newcomer.account.cancel_approval(NEWCOMER).await.unwrap();
    assert_eq!(server.closures(), 1);
    assert_eq!(server.calls("/cancel"), 3);
}

#[tokio::test]
async fn a_cancel_that_never_arrives_gives_up_after_three_attempts() {
    let (server, approver, newcomer) = pair();
    allow(&approver, &newcomer).await;
    // More attempts are available than the policy allows: the fourth is never made.
    server.drop_next("/cancel", 4);
    assert_eq!(
        newcomer.account.cancel_approval(NEWCOMER).await.err(),
        Some(DeviceError::Offline)
    );
    assert_eq!(server.calls("/cancel"), 3, "three attempts, never more");
    assert_eq!(server.closures(), 0);
    assert!(
        server.approval_open(),
        "the Engine still holds the approval, as the person is told"
    );
}

#[tokio::test]
async fn a_cancel_the_engine_took_before_the_answer_was_lost_is_not_applied_twice() {
    let (server, approver, newcomer) = pair();
    allow(&approver, &newcomer).await;
    // The ambiguous one: the Engine closes the approval and the answer never comes back, so this
    // computer cannot tell a cancel that was taken from one that never arrived.
    server.lose_next_answer("/cancel", 1);
    newcomer.account.cancel_approval(NEWCOMER).await.unwrap();
    assert_eq!(
        server.calls("/cancel"),
        2,
        "the lost answer and the attempt that asked again"
    );
    assert_eq!(
        server.closures(),
        1,
        "closed once: a second cancel writes the same terminal state, it never toggles one"
    );
    assert!(!server.approval_open());
}

#[tokio::test]
async fn nothing_but_a_cancel_is_sent_again() {
    let (server, approver, newcomer) = pair();
    allow(&approver, &newcomer).await;
    // A poll that loses its answer is not repeated: the screen asks again on its own, and a second
    // sign-in step is not safe to send twice.
    let polls = server.calls("/devices/current");
    server.drop_next("/devices/current", 1);
    assert_eq!(
        newcomer.account.approval_status(NEWCOMER).await.err(),
        Some(DeviceError::Offline)
    );
    assert_eq!(
        server.calls("/devices/current"),
        polls + 1,
        "sent once, never again"
    );
}

#[tokio::test]
async fn while_a_cancel_is_on_its_way_the_request_is_neither_gone_nor_finished() {
    let (server, approver, newcomer) = pair();
    let digits = allow(&approver, &newcomer).await;
    server.set_offline(true);
    server.stall_on("/cancel");
    let (cancel, ()) = tokio::join!(newcomer.account.cancel_approval(NEWCOMER), async {
        server.stalled().await;
        // A second cancel does not claim an answer the first has not got.
        assert_eq!(
            newcomer.account.cancel_approval(NEWCOMER).await.err(),
            Some(DeviceError::Server { retryable: true })
        );
        // In flight: the request is still there, and the digits are not spent on it.
        assert_eq!(
            newcomer.account.approval_status(NEWCOMER).await,
            Ok(ApprovalStatus::Waiting)
        );
        assert_eq!(
            newcomer
                .account
                .finish_approval(NEWCOMER, &digits)
                .await
                .err(),
            Some(DeviceError::Server { retryable: true })
        );
        server.release();
    });
    assert_eq!(cancel.err(), Some(DeviceError::Offline));
    // The Engine did not take it: still waiting, digits still not spent, nothing read as gone.
    assert_eq!(
        newcomer.account.approval_status(NEWCOMER).await,
        Ok(ApprovalStatus::Waiting)
    );
    assert_eq!(
        newcomer
            .account
            .finish_approval(NEWCOMER, &digits)
            .await
            .err(),
        Some(DeviceError::Server { retryable: true })
    );
    // The next cancel lets go.
    newcomer.account.cancel_approval(NEWCOMER).await.unwrap();
    assert_eq!(
        newcomer.account.approval_status(NEWCOMER).await.err(),
        Some(DeviceError::RequestGone)
    );
}

#[tokio::test]
async fn a_cancel_dropped_while_the_engine_is_asked_does_not_stay_in_flight() {
    let (server, approver, newcomer) = pair();
    allow(&approver, &newcomer).await;
    server.stall_on("/cancel");
    let dropped = tokio::time::timeout(
        Duration::from_millis(50),
        newcomer.account.cancel_approval(NEWCOMER),
    )
    .await;
    assert!(
        dropped.is_err(),
        "the cancel was still waiting and was dropped"
    );
    server.release();
    assert_eq!(
        newcomer.account.approval_status(NEWCOMER).await,
        Ok(ApprovalStatus::Waiting)
    );
    // Not in flight any more: the next cancel lets go instead of waiting for an answer.
    newcomer.account.cancel_approval(NEWCOMER).await.unwrap();
    assert_eq!(
        newcomer.account.approval_status(NEWCOMER).await.err(),
        Some(DeviceError::RequestGone)
    );
}

#[tokio::test]
async fn dont_allow_starts_an_approval_and_denies_it_so_the_new_device_sees_it_end() {
    let (server, approver, newcomer) = pair();
    newcomer.account.expect_approval(NEWCOMER).await;
    approver.account.deny(NEWCOMER).await.unwrap();
    assert!(
        approver
            .account
            .approval_requests()
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(server.calls("/approvals"), 3, "started, read, cancelled");
    assert!(!server.approval_open());
    assert!(
        !server.was_removed(NEWCOMER),
        "no sign-in was needed to close it"
    );
    assert!(!server.is_trusted(NEWCOMER));
    // Hidden, and a later Allow on it is refused.
    assert_eq!(
        approver.account.approve(NEWCOMER).await.err(),
        Some(DeviceError::RequestGone)
    );
}

#[tokio::test]
async fn dont_allow_that_cannot_start_an_approval_says_so_and_stays_listed_for_a_retry() {
    let (server, approver, _newcomer) = pair();
    server.refuse("/v1/devices/approvals", 500, "server_error");
    let failed = approver.account.deny(NEWCOMER).await;
    assert!(failed.is_err());
    assert!(!server.was_removed(NEWCOMER), "no remove_device fallback");
    assert_eq!(approver.account.approval_requests().await.unwrap().len(), 1);
    server.clear_refusal();
    approver.account.deny(NEWCOMER).await.unwrap();
    assert!(
        approver
            .account
            .approval_requests()
            .await
            .unwrap()
            .is_empty()
    );
    assert!(!server.was_removed(NEWCOMER));
}

#[tokio::test]
async fn the_invite_step_asks_the_engine_and_a_good_code_spends_nothing() {
    let (server, approver, _newcomer) = pair();
    server.allow_invite("GOODINVITE");
    for _ in 0..2 {
        approver.account.check_invite("GOODINVITE").await.unwrap();
    }
    assert_eq!(
        approver.account.check_invite("OTHERINVITE").await.err(),
        Some(DeviceError::InviteRequired)
    );
    server.limit_invites(true);
    assert!(matches!(
        approver.account.check_invite("GOODINVITE").await.err(),
        Some(DeviceError::RateLimited { .. })
    ));
    assert_eq!(
        crate::account::api::refusal(&DeviceError::InviteRequired).code(),
        "invite_required"
    );
}

#[test]
fn the_zone_and_record_names_are_the_engines_own() {
    assert_eq!(crate::account::settings_record::ZONE, dc::ZONE_SETTINGS);
}

#[tokio::test]
async fn a_dont_allow_that_arrives_before_the_signature_wins() {
    let (server, _approver, outcome) = approve_dismissed_at(0).await;
    assert_eq!(outcome.err(), Some(DeviceError::RequestGone));
    assert_eq!(server.calls("/confirm"), 0, "nothing was signed");
    assert!(!server.approval_open(), "the approval was denied");
    assert!(!server.is_trusted(NEWCOMER) && !server.was_removed(NEWCOMER));
}

#[tokio::test]
async fn a_dont_allow_that_arrives_while_the_signature_goes_out_removes_the_device() {
    let (server, approver, outcome) = approve_dismissed_at(1).await;
    assert_eq!(outcome.err(), Some(DeviceError::RequestGone));
    assert!(server.was_removed(NEWCOMER));
    assert!(
        !approver
            .account
            .approval_requests()
            .await
            .unwrap()
            .iter()
            .any(|r| r.allowed)
    );
}

#[tokio::test]
async fn what_is_kept_for_an_approval_is_dropped_once_it_ends() {
    let (_server, approver, newcomer) = pair();
    let digits = allow(&approver, &newcomer).await;
    assert!(approver.account.time_left(NEWCOMER).is_some());
    newcomer
        .account
        .finish_approval(NEWCOMER, &digits)
        .await
        .unwrap();
    // The device is trusted now: the next look at the list sweeps its entries.
    approver.account.approval_requests().await.unwrap();
    assert!(approver.account.time_left(NEWCOMER).is_none());
    approver.account.hook_at(0, |_| {});
}

#[tokio::test]
async fn allow_gives_up_when_the_new_device_never_joins_and_cancels_what_it_started() {
    let (server, approver, _newcomer) = pair();
    let outcome = approver.account.approve(NEWCOMER).await;
    assert_eq!(outcome.err(), Some(DeviceError::RequestGone));
    assert!(!server.approval_open());
    assert!(!server.is_trusted(NEWCOMER));
}

#[tokio::test]
async fn an_ended_approval_is_gone_for_the_new_device() {
    let (server, approver, newcomer) = pair();
    newcomer.account.expect_approval(NEWCOMER).await;
    assert_eq!(
        newcomer.account.approval_status(NEWCOMER).await.unwrap(),
        ApprovalStatus::Waiting
    );
    let _ = tokio::join!(approver.account.approve(NEWCOMER), wait_allowed(&newcomer));
    server.refuse("/devices/current", 410, "approval_expired");
    let status = newcomer.account.approval_status(NEWCOMER).await;
    assert!(status.is_err());
    server.clear_refusal();
}
