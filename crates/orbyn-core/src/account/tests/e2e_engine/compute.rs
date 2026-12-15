//! Current Engine enrolls Compute before the separate signed key exchange.
use super::*;
use orbyn_device_client as dc;

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires the current Engine fixture, separate from the legacy pending-device stack"]
async fn compute_enrollment_and_signed_settings_exchange() {
    let url = engine_url_if_ready().await.expect("current Engine fixture");
    assert!(dc::is_loopback_literal(&url));
    let email = format!("e2e-{}@example.com", hex());
    let secret = format!("{}-{}-{}", hex(), hex(), hex());
    let pw = || Password::new(secret.clone());
    let dir = TempDir::new();
    let engineering = device(&dir, "engineering", &url);
    sign_up_first_device(&engineering, &email, &pw).await;
    set(&engineering, KEY, json!("dark"));
    settle("settings uploaded", &[&engineering], || {
        engineering.account.status().state == SyncState::Online && waiting(&engineering) == 0
    })
    .await;
    let compute = dc::DeviceClient::new(
        dc::HttpApi::new(&url).unwrap(),
        dc::MemoryStore::new(),
        dc::SystemClock,
        dc::ClientConfig {
            device_name: "Compute".to_owned(),
            platform: dc::DevicePlatform::Macos,
            app: Some(dc::DeviceApp::Compute),
        },
    );
    let dc::SignInOutcome::SignedIn(peer) = compute
        .sign_in(&email, &dc::Password::new(secret.clone()))
        .await
        .unwrap()
    else {
        panic!("expected current Engine enrollment");
    };
    let id = peer.device_id;
    let list = engineering.account.devices().await.unwrap();
    assert!(
        list.iter()
            .any(|d| d.id == id && d.app == "compute" && !d.current)
    );
    let mut state = compute.open_engine(None).unwrap();
    compute.sync_all(&mut state).await.unwrap();
    assert!(state.current_key_id(dc::ZONE_SETTINGS).is_none());
    let action = ConfirmFor::ApproveDevice(id.clone());
    let nonce = engineering
        .account
        .confirm(action.clone(), pw())
        .await
        .unwrap();
    let confirmed = engineering
        .account
        .require_confirmed(action, Some(&nonce))
        .await
        .unwrap();
    let (approved, joined) = tokio::join!(
        engineering.account.approve(confirmed, &id),
        crate::testing::poll_until_async(PATIENCE, || async {
            compute.join_approval(&state).await.unwrap()
        })
    );
    let digits = ApprovalDigits::new(crate::account::digits::clean(&approved.unwrap().digits));
    compute
        .finish_approval(&mut state, joined.unwrap(), Some(digits.expose()))
        .await
        .unwrap();
    tokio::time::timeout(PATIENCE, async {
        loop {
            engineering.account.sync_now().await.unwrap();
            compute.sync_all(&mut state).await.unwrap();
            if let Some(record) = state.record(dc::ZONE_SETTINGS, dc::PERSON_RECORD_ID) {
                assert_eq!(record.0[KEY].value, json!("dark"));
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("verified Compute peer did not receive settings");
    engineering.account.pause_sync().await.unwrap();
}
