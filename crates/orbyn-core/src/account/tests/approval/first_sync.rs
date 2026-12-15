use std::time::Duration;

use orbyn_contracts::AccountConnectState;
use serde_json::json;

use super::super::{dev, set, stored, until};
use super::*;
use crate::account::dev::PASSWORD;
use crate::account::settings_record::ZONE;
use crate::account::{ConfirmFor, FirstSync, SyncState};
use crate::testing::TempDir;

#[tokio::test]
async fn a_trusted_device_lists_requests_and_letting_one_in_needs_a_confirmation_for_that_request()
{
    let dir = TempDir::new();
    let core = dev(&dir, "trusted");
    let a = &core.account;
    assert_eq!(
        code(a.approval_requests().await.unwrap_err()),
        "reauth_required"
    );
    a.sign_in("dev@example.com", pw(PASSWORD)).await.unwrap();
    let list = a.approval_requests().await.unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].id, "req-ipad");
    assert!(!list[0].allowed);
    assert_eq!(list[0].near.as_deref(), Some("Near Melbourne"));
    // Signing in is not a confirmation; neither is one for another action or request.
    let ask = || ConfirmFor::ApproveDevice("req-ipad".into());
    assert_eq!(
        code(a.require_confirmed_last(ask()).await.unwrap_err()),
        "reauth_required"
    );
    a.confirm(ConfirmFor::ApproveDevice("req-other".into()), pw(PASSWORD))
        .await
        .unwrap();
    assert_eq!(
        code(a.require_confirmed_last(ask()).await.unwrap_err()),
        "reauth_required"
    );
    a.confirm(ask(), pw(PASSWORD)).await.unwrap();
    let token = a.require_confirmed_last(ask()).await.unwrap();
    // A token for one request cannot let in another.
    assert_eq!(
        code(a.approve(token, "req-other").await.unwrap_err()),
        "reauth_required"
    );
    a.confirm(ask(), pw(PASSWORD)).await.unwrap();
    let token = a.require_confirmed_last(ask()).await.unwrap();
    let approved = a.approve(token, "req-ipad").await.unwrap();
    // Allowing answers with the six digits to show, in two groups; it stays listed as allowed.
    let shown = a.stand_in().digits_shown_for("req-ipad").unwrap();
    assert_eq!(approved.digits.replace(' ', ""), shown);
    assert_eq!(approved.digits.len(), 7);
    let list = a.approval_requests().await.unwrap();
    assert_eq!(list.len(), 1);
    assert!(list[0].allowed);
    assert_eq!(a.stand_in().decided(), vec![("req-ipad".to_owned(), true)]);
    // It is allowed once.
    a.confirm(ask(), pw(PASSWORD)).await.unwrap();
    let again = a.require_confirmed_last(ask()).await.unwrap();
    assert_eq!(
        code(a.approve(again, "req-ipad").await.unwrap_err()),
        "request_gone"
    );
    // Used up on first use.
    assert_eq!(
        code(a.require_confirmed_last(ask()).await.unwrap_err()),
        "reauth_required"
    );
    core.account.pause_sync().await.unwrap();
}

#[tokio::test]
async fn refusing_needs_no_confirmation_and_cancel_closes_an_allowed_request() {
    let dir = TempDir::new();
    let core = dev(&dir, "refuse");
    let a = &core.account;
    assert_eq!(
        code(a.deny("req-ipad").await.unwrap_err()),
        "reauth_required"
    );
    a.sign_in("dev@example.com", pw(PASSWORD)).await.unwrap();
    a.deny("req-ipad").await.unwrap();
    assert_eq!(a.stand_in().decided(), vec![("req-ipad".to_owned(), false)]);
    assert!(a.approval_requests().await.unwrap().is_empty());
    core.account.pause_sync().await.unwrap();
    // After Allow, Cancel on the digits dialog closes the request and its digits go with it.
    let ask = || ConfirmFor::ApproveDevice("req-ipad".into());
    let dir = TempDir::new();
    let core = dev(&dir, "cancel-allowed");
    let a = &core.account;
    a.sign_in("dev@example.com", pw(PASSWORD)).await.unwrap();
    a.confirm(ask(), pw(PASSWORD)).await.unwrap();
    let token = a.require_confirmed_last(ask()).await.unwrap();
    a.approve(token, "req-ipad").await.unwrap();
    a.deny("req-ipad").await.unwrap();
    assert!(a.approval_requests().await.unwrap().is_empty());
    assert!(a.stand_in().digits_shown_for("req-ipad").is_none());
    assert_eq!(
        a.stand_in().decided(),
        vec![
            ("req-ipad".to_owned(), true),
            ("req-ipad".to_owned(), false)
        ]
    );
    core.account.pause_sync().await.unwrap();
}

#[tokio::test]
async fn signing_out_clears_a_confirmation_for_letting_a_device_in() {
    let dir = TempDir::new();
    let core = dev(&dir, "clears");
    let a = &core.account;
    a.sign_in("dev@example.com", pw(PASSWORD)).await.unwrap();
    a.confirm(ConfirmFor::ApproveDevice("req-ipad".into()), pw(PASSWORD))
        .await
        .unwrap();
    a.sign_out(false).await.unwrap();
    assert!(!a.confirmed_for_last(&ConfirmFor::ApproveDevice("req-ipad".into())));
}

// Joining this computer's settings to the account's

pub(super) async fn with_settings(dir: &TempDir, name: &str) -> crate::Core {
    let core = dev(dir, name);
    set(&core, "preview_appearance", json!("dark"));
    core
}

#[tokio::test]
async fn a_computer_with_settings_asks_once_before_anything_is_sent() {
    let dir = TempDir::new();
    let core = with_settings(&dir, "asks").await;
    let a = &core.account;
    a.sign_in("dev@example.com", pw(PASSWORD)).await.unwrap();
    let view = a.view("macos").await;
    assert_eq!(view.connect, AccountConnectState::Needed);
    assert!(view.session.is_some());
    assert_eq!(a.status().state, SyncState::NotConnected);
    assert_eq!(
        a.stand_in().zones().pulls(),
        0,
        "nothing reaches the account before the choice"
    );
    assert!(a.stand_in().zones().zone(ZONE).is_none());
    // Not now leaves the computer local-only, and it can still connect later.
    a.connect_later().await.unwrap();
    assert_eq!(a.view("macos").await.connect, AccountConnectState::Declined);
    assert_eq!(a.stand_in().zones().pulls(), 0);
    a.connect(FirstSync::Combine, None).await.unwrap();
    assert_eq!(
        a.view("macos").await.connect,
        AccountConnectState::Connected
    );
    until(&core, |c| {
        matches!(c.account.status().state, SyncState::Online)
    })
    .await;
    assert!(a.stand_in().zones().zone(ZONE).is_some());
    let summary = a.view("macos").await.connect_summary.unwrap();
    assert!(summary.synced >= 1);
    a.connect_summary_seen().await.unwrap();
    assert!(a.view("macos").await.connect_summary.is_none());
    core.account.pause_sync().await.unwrap();
}

#[tokio::test]
async fn a_computer_with_no_settings_and_a_new_account_have_nothing_to_ask() {
    let dir = TempDir::new();
    let core = dev(&dir, "nothing");
    core.account
        .sign_in("dev@example.com", pw(PASSWORD))
        .await
        .unwrap();
    assert_eq!(
        core.account.view("macos").await.connect,
        AccountConnectState::Connected
    );
    assert_ne!(core.account.status().state, SyncState::NotConnected);
    core.account.pause_sync().await.unwrap();
}

#[tokio::test]
async fn a_computer_that_joined_before_does_not_ask_again() {
    let dir = TempDir::new();
    let core = with_settings(&dir, "again").await;
    let a = &core.account;
    a.sign_in("dev@example.com", pw(PASSWORD)).await.unwrap();
    a.connect(FirstSync::Combine, None).await.unwrap();
    until(&core, |c| {
        matches!(c.account.status().state, SyncState::Online)
    })
    .await;
    a.sign_out(false).await.unwrap();
    a.sign_in("dev@example.com", pw(PASSWORD)).await.unwrap();
    assert_eq!(
        a.view("macos").await.connect,
        AccountConnectState::Connected
    );
    core.account.pause_sync().await.unwrap();
}

#[tokio::test]
async fn combining_keeps_the_accounts_value_where_it_has_one() {
    let dir = TempDir::new();
    let core = with_settings(&dir, "combine").await;
    let a = &core.account;
    a.stand_in().zones().peer_write(
        ZONE,
        "other",
        crate::util::unix_now_ms() - 1000,
        vec![pref("preview_appearance", json!("light"))],
    );
    a.sign_in("dev@example.com", pw(PASSWORD)).await.unwrap();
    a.connect(FirstSync::Combine, None).await.unwrap();
    until(&core, |c| {
        matches!(c.account.status().state, SyncState::Online)
    })
    .await;
    assert_eq!(stored(&core, "preview_appearance"), json!("light"));
    core.account.pause_sync().await.unwrap();
}

#[tokio::test]
async fn using_this_computers_settings_wins_everywhere() {
    let dir = TempDir::new();
    let core = with_settings(&dir, "device").await;
    let a = &core.account;
    a.stand_in().zones().peer_write(
        ZONE,
        "other",
        crate::util::unix_now_ms() - 1000,
        vec![pref("preview_appearance", json!("light"))],
    );
    a.sign_in("dev@example.com", pw(PASSWORD)).await.unwrap();
    a.connect(
        FirstSync::UseDevice,
        Some(confirmed(a, FirstSync::UseDevice).await),
    )
    .await
    .unwrap();
    until(&core, |c| {
        matches!(c.account.status().state, SyncState::Online)
    })
    .await;
    assert_eq!(stored(&core, "preview_appearance"), json!("dark"));
    let zone = a.stand_in().zones().zone(ZONE).unwrap();
    assert_eq!(
        zone.record[&pref("preview_appearance", json!("dark")).0].value,
        json!("dark")
    );
    core.account.pause_sync().await.unwrap();
}

#[tokio::test]
async fn using_the_accounts_settings_uploads_nothing_of_this_computers() {
    let dir = TempDir::new();
    let core = with_settings(&dir, "account").await;
    let a = &core.account;
    a.stand_in().zones().peer_write(
        ZONE,
        "other",
        crate::util::unix_now_ms() - 1000,
        vec![pref("preview_appearance", json!("light"))],
    );
    a.sign_in("dev@example.com", pw(PASSWORD)).await.unwrap();
    a.connect(
        FirstSync::UseAccount,
        Some(confirmed(a, FirstSync::UseAccount).await),
    )
    .await
    .unwrap();
    until(&core, |c| {
        matches!(c.account.status().state, SyncState::Online)
    })
    .await;
    assert_eq!(stored(&core, "preview_appearance"), json!("light"));
    let zone = a.stand_in().zones().zone(ZONE).unwrap();
    assert_eq!(zone.record.len(), 1, "only what the account already held");
    core.account.pause_sync().await.unwrap();
}

#[tokio::test]
async fn the_choices_that_overwrite_need_a_confirmation_for_that_choice() {
    let dir = TempDir::new();
    let core = with_settings(&dir, "guarded").await;
    let a = &core.account;
    a.sign_in("dev@example.com", pw(PASSWORD)).await.unwrap();
    for first in [FirstSync::UseDevice, FirstSync::UseAccount] {
        assert_eq!(
            code(a.connect(first, None).await.unwrap_err()),
            "reauth_required"
        );
    }
    // A confirmation for the other choice, or for another action, is no good.
    let token = confirmed(a, FirstSync::UseAccount).await;
    assert_eq!(
        code(
            a.connect(FirstSync::UseDevice, Some(token))
                .await
                .unwrap_err()
        ),
        "reauth_required"
    );
    assert_eq!(a.view("macos").await.connect, AccountConnectState::Needed);
    assert_eq!(a.stand_in().zones().pulls(), 0);
    // Used up by the choice it was for.
    let token = confirmed(a, FirstSync::UseDevice).await;
    a.connect(FirstSync::UseDevice, Some(token)).await.unwrap();
    assert_eq!(
        a.view("macos").await.connect,
        AccountConnectState::Connected
    );
    core.account.pause_sync().await.unwrap();
}

#[tokio::test]
async fn a_second_account_on_the_same_data_folder_starts_from_nothing() {
    let dir = TempDir::new();
    let core = with_settings(&dir, "two-accounts").await;
    let a = &core.account;
    a.sign_in("dev@example.com", pw(PASSWORD)).await.unwrap();
    a.connect(FirstSync::Combine, None).await.unwrap();
    until(&core, |c| {
        matches!(c.account.status().state, SyncState::Online)
    })
    .await;
    assert_eq!(
        core.store.account_owner(ZONE).unwrap().as_deref(),
        Some("dev@example.com")
    );
    // A change the first account never received, kept when signing out.
    a.stand_in().zones().set_online(false);
    set(&core, "preview_appearance", json!("light"));
    a.sign_out(false).await.unwrap();
    assert!(core.store.account_outbox_len(ZONE).unwrap() > 0);
    let pushes = a.stand_in().zones().pushes().len();
    a.stand_in().zones().set_online(true);
    a.sign_in("delete@example.com", pw(PASSWORD)).await.unwrap();
    assert_eq!(
        a.view("macos").await.connect,
        AccountConnectState::Needed,
        "a new account asks"
    );
    assert_eq!(
        core.store.account_outbox_len(ZONE).unwrap(),
        0,
        "the first account\'s changes are gone"
    );
    assert!(core.store.account_record(ZONE).unwrap().is_empty());
    assert_eq!(
        a.stand_in().zones().pushes().len(),
        pushes,
        "nothing was sent to the second account"
    );
    a.connect(FirstSync::Combine, None).await.unwrap();
    assert_eq!(
        core.store.account_owner(ZONE).unwrap().as_deref(),
        Some("delete@example.com")
    );
    // The person's own settings are untouched.
    assert_eq!(stored(&core, "preview_appearance"), json!("light"));
    core.account.pause_sync().await.unwrap();
}

#[tokio::test]
async fn an_allowed_request_that_was_given_up_signs_nobody_in() {
    let dir = TempDir::new();
    let core = dev(&dir, "race");
    asking(&core, "late@example.com").await;
    let serial = core.account.approval_serial().await.unwrap();
    let session = crate::account::SessionInfo {
        email: "late@example.com".into(),
        device_id: "dev-this".into(),
        device_name: "This computer".into(),
    };
    // The person cancelled just as the answer arrived.
    core.account.cancel_second_factor().await.unwrap();
    assert_eq!(
        core.account
            .finish_approval("req-mine", serial, session)
            .await
            .unwrap(),
        None
    );
    let view = core.account.view("macos").await;
    assert!(view.session.is_none());
    assert_eq!(
        core.account.status().state,
        SyncState::SignedOut { reason: None }
    );
}

#[tokio::test]
async fn a_request_that_expired_was_answered_or_was_given_up_cannot_be_answered() {
    let dir = TempDir::new();
    let core = dev(&dir, "gone");
    let a = &core.account;
    a.sign_in("dev@example.com", pw(PASSWORD)).await.unwrap();
    let ask = || ConfirmFor::ApproveDevice("req-ipad".into());
    let token = || async {
        a.confirm(ask(), pw(PASSWORD)).await.unwrap();
        a.require_confirmed_last(ask()).await.unwrap()
    };
    // Answered once, it is gone.
    a.deny("req-ipad").await.unwrap();
    assert_eq!(
        code(a.approve(token().await, "req-ipad").await.unwrap_err()),
        "request_gone"
    );
    assert_eq!(code(a.deny("req-ipad").await.unwrap_err()), "request_gone");
    // Given up by the other device.
    let (_, stand_in) = (0, a.stand_in());
    stand_in.cancel_incoming("req-ipad");
    assert_eq!(
        code(a.approve(token().await, "req-ipad").await.unwrap_err()),
        "request_gone"
    );
    core.account.pause_sync().await.unwrap();
    // Left for too long.
    let dir = TempDir::new();
    let core = dev(&dir, "gone-late");
    let a = &core.account;
    a.sign_in("dev@example.com", pw(PASSWORD)).await.unwrap();
    a.stand_in().set_incoming_life(Duration::ZERO);
    assert!(a.approval_requests().await.unwrap().is_empty());
    a.confirm(ask(), pw(PASSWORD)).await.unwrap();
    let late = a.require_confirmed_last(ask()).await.unwrap();
    assert_eq!(
        code(a.approve(late, "req-ipad").await.unwrap_err()),
        "request_gone"
    );
    assert!(a.stand_in().decided().is_empty(), "nothing was approved");
    core.account.pause_sync().await.unwrap();
}
