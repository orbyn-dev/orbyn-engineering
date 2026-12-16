//! Trust transitions observed through a saved Engine session.
use super::*;
use crate::account::DeviceApi as _;

fn restart_center(dir: &TempDir, d: &Device) -> crate::account::AccountCenter {
    crate::account::AccountCenter::with_backend(
        AccountGate::LocalOnly,
        crate::account::api::Backend {
            account: d.account.clone(),
            device: d.zones.clone(),
        },
        Arc::new(crate::store::Store::open(&dir.path().join("restart.db"), "t").unwrap()),
        dir.path().join("kb.json"),
        Arc::new(std::sync::Mutex::new(())),
    )
}

#[tokio::test]
async fn a_saved_pending_session_reconciles_external_trust_without_submitting_digits() {
    let dir = TempDir::new();
    let (server, _, newcomer) = pair();
    let center = restart_center(&dir, &newcomer);
    let view = center.view("macos").await;
    assert!(view.session.is_none());
    assert!(view.approval.is_some());
    assert!(center.compute().await.is_err());
    server.trust_externally(NEWCOMER);
    assert_eq!(
        center.poll_approval().await.unwrap().unwrap().state,
        orbyn_contracts::AccountApprovalState::Approved
    );
    let view = center.view("macos").await;
    assert_eq!(view.session.unwrap().email, EMAIL);
    assert!(view.approval.is_none());
    assert_eq!(server.calls("/code"), 0);
    center.sign_out(false).await.unwrap();
}

#[tokio::test]
async fn a_lost_code_reply_recovers_from_server_trust_without_replaying_the_code() {
    let (server, approver, newcomer) = pair();
    let digits = allow(&approver, &newcomer).await;
    server.lose_next_answer("/code", 1);
    assert_eq!(
        newcomer
            .account
            .finish_approval(NEWCOMER, &digits)
            .await
            .unwrap_err(),
        DeviceError::Offline
    );
    assert!(
        matches!(newcomer.account.approval_status(NEWCOMER).await.unwrap(), ApprovalStatus::Trusted(session) if session.device_id == NEWCOMER)
    );
    assert_eq!(server.calls("/code"), 1);
}

#[tokio::test]
async fn a_saved_session_requires_server_confirmation_and_revocation_stops_resume() {
    let dir = TempDir::new();
    let (server, approver, _) = pair();
    let center = restart_center(&dir, &approver);
    server.set_offline(true);
    assert!(center.view("macos").await.session.is_none());
    server.set_offline(false);
    assert!(center.view("macos").await.session.is_some());
    center.pause_sync().await.unwrap();
    server.refuse("/devices/current", 401, "unauthorized");
    assert!(center.resume_sync().await.is_err());
    assert!(center.view("macos").await.session.is_none());
    assert!(approver.account.restore_session().await.unwrap().is_none());
}

#[tokio::test]
async fn cancelling_a_saved_pending_login_does_not_restore_it_again() {
    let dir = TempDir::new();
    let (_, _, newcomer) = pair();
    let center = restart_center(&dir, &newcomer);
    assert!(center.view("macos").await.approval.is_some());
    center.cancel_second_factor().await.unwrap();
    assert!(newcomer.account.restore_session().await.unwrap().is_none());
}

#[tokio::test]
async fn server_trust_alone_cannot_report_an_encrypted_record_as_synced() {
    let (server, approver, newcomer) = pair();
    approver
        .zones
        .peer_stage_raw(&[("preview_appearance".into(), json!("system"))], 1, 1)
        .await
        .unwrap();
    server.trust_externally(NEWCOMER);
    assert!(matches!(
        newcomer.account.restore_session().await.unwrap(),
        Some(crate::account::api::SignInOutcome::Signed(_))
    ));
    assert_eq!(
        newcomer.zones.pull(ZONE).await.err(),
        Some(DeviceError::Server { retryable: true })
    );
}

#[tokio::test]
async fn a_different_current_device_cannot_approve_this_session() {
    let (server, _, newcomer) = pair();
    newcomer.account.expect_approval(NEWCOMER).await;
    server.switch_session_device(NEWCOMER, APPROVER);
    assert_eq!(
        newcomer
            .account
            .approval_status(NEWCOMER)
            .await
            .unwrap_err(),
        DeviceError::RequestGone
    );
}

#[tokio::test]
async fn restarting_does_not_give_an_expired_pending_device_another_ten_minutes() {
    let (server, _, newcomer) = pair();
    server.expire_device(NEWCOMER);
    assert_eq!(
        newcomer.account.restore_session().await.unwrap_err(),
        DeviceError::ApprovalExpired
    );
}

#[tokio::test]
async fn scheduled_deletion_restores_once_as_restricted_without_sync_or_compute() {
    let dir = TempDir::new();
    let (server, approver, _) = pair();
    server.schedule_deletion();
    let center = restart_center(&dir, &approver);
    for _ in 0..2 {
        let view = center.view("macos").await;
        assert!(view.deletion_scheduled);
        assert_eq!(view.sync.kind, orbyn_contracts::AccountSyncKind::Paused);
        assert_eq!(
            view.sync.reason,
            Some(orbyn_contracts::AccountReason::DeletionScheduled)
        );
        assert!(matches!(
            center.compute().await,
            Err(crate::error::CoreError::ReauthRequired)
        ));
    }
    assert_eq!(server.calls("/devices/current"), 1);
    assert_eq!(server.calls("/zones"), 0);
    assert_eq!(server.calls("/oauth/"), 0);
}

#[tokio::test]
async fn a_compute_peer_does_not_break_the_engineering_device_list() {
    let server = Server::new();
    let engineering = device(&server, APPROVER, "Engineering", true);
    let keys = dc::DeviceKeys::generate().unwrap();
    server.add_device(NEWCOMER, "Compute", Some("compute"), &keys.public(), true);
    let devices = engineering.account.devices().await.unwrap();
    assert!(
        devices
            .iter()
            .any(|d| d.id == NEWCOMER && d.app == "compute" && !d.current)
    );
}

#[tokio::test]
async fn enrolled_compute_can_only_open_settings_after_signed_comparison() {
    let server = Server::new();
    let engineering = device(&server, APPROVER, "Engineering", true);
    let compute = labelled_client(&server, NEWCOMER, "Compute", true, dc::DeviceApp::Compute);
    let mut state = compute.open_engine(None).unwrap();
    engineering
        .zones
        .peer_stage_raw(&[("preview_appearance".into(), json!("system"))], 1, 1)
        .await
        .unwrap();
    let (approved, joined) = tokio::join!(
        engineering.account.approve(NEWCOMER),
        poll_until_async(Duration::from_secs(5), || async {
            compute.join_approval(&state).await.unwrap()
        })
    );
    let digits = approved.unwrap();
    let joined = joined.unwrap();
    // A sync pass between confirmation and typing must leave the key transfer pending.
    engineering.zones.pull(ZONE).await.unwrap();
    compute.sync_all(&mut state).await.unwrap();
    assert!(state.current_key_id(ZONE).is_none());
    assert!(state.record(ZONE, dc::PERSON_RECORD_ID).is_none());
    compute
        .finish_approval(&mut state, joined, Some(digits.expose()))
        .await
        .unwrap();
    // The approval ID still matches, but the SDK cannot verify the signature. A
    // successful sync with zero recipients must not discharge the pending transfer.
    server.corrupt_approval_signature(true);
    engineering.zones.pull(ZONE).await.unwrap();
    compute.sync_all(&mut state).await.unwrap();
    assert!(state.current_key_id(ZONE).is_none());
    assert!(state.record(ZONE, dc::PERSON_RECORD_ID).is_none());
    server.corrupt_approval_signature(false);
    engineering.zones.pull(ZONE).await.unwrap();
    compute.sync_all(&mut state).await.unwrap();
    assert!(state.current_key_id(ZONE).is_some());
    assert!(state.record(ZONE, dc::PERSON_RECORD_ID).is_some());
}
