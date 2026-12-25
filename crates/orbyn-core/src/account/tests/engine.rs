//! The adapter over the real device client, against a scripted server with no network: the
//! approval mapping end to end with two clients, the sync merge with two devices, the error
//! table, and the gate. Values are named by label; nothing here is a secret.

use std::sync::Arc;
use std::time::Duration;

use orbyn_device_client as dc;
use orbyn_device_client::KeyStore as _;
use serde_json::json;

use super::engine_server::{ACCOUNT, EMAIL, Server, Wire};
use super::*;
mod approval;
mod reconciliation;
mod settings;
use crate::account::SyncHandle;
use crate::account::api::{AccountApi, ApprovalDigits, ApprovalStatus};
use crate::account::engine::{EngineAccount, EngineZones, Retrying, connect, parts};
use crate::testing::{poll_until, poll_until_async};

type Account = EngineAccount<Retrying<Wire>, dc::MemoryStore, dc::SystemClock>;
type Zones = EngineZones<Retrying<Wire>, dc::MemoryStore, dc::SystemClock>;

const APPROVER: &str = "0a0a0a0a-0000-4000-8000-0000000000a1";
const NEWCOMER: &str = "0a0a0a0a-0000-4000-8000-0000000000b2";

struct Device {
    account: Arc<Account>,
    zones: Arc<Zones>,
}

fn device(server: &Arc<Server>, id: &str, name: &str, trusted: bool) -> Device {
    let client = labelled_client(server, id, name, trusted, dc::DeviceApp::Engineering);
    let (account, zones) = parts(
        client,
        Duration::from_millis(300),
        Duration::from_millis(10),
    );
    Device { account, zones }
}

/// The two devices of an account, the second still waiting to be let in.
fn pair() -> (Arc<Server>, Device, Device) {
    let server = Server::new();
    let approver = device(&server, APPROVER, "Mac mini", true);
    let newcomer = device(&server, NEWCOMER, "Laptop", false);
    (server, approver, newcomer)
}

async fn wait_allowed(newcomer: &Device) {
    poll_until_async(Duration::from_secs(10), || async {
        match newcomer.account.approval_status(NEWCOMER).await.unwrap() {
            ApprovalStatus::Allowed => Some(()),
            ApprovalStatus::Waiting => None,
            _ => panic!("the request ended"),
        }
    })
    .await
    .expect("the request ended");
}

/// Allow on the trusted device while the new device keeps asking, as its screen does.
async fn allow(approver: &Device, newcomer: &Device) -> ApprovalDigits {
    newcomer.account.expect_approval(NEWCOMER).await;
    tokio::join!(approver.account.approve(NEWCOMER), wait_allowed(newcomer))
        .0
        .unwrap()
}

#[test]
fn the_engines_errors_become_the_apps_with_nothing_attached() {
    use crate::account::engine::map_for_test as map;
    let cases = [
        (dc::DeviceError::Transport, DeviceError::Offline),
        (
            dc::DeviceError::ReauthenticationRequired,
            DeviceError::ReauthRequired,
        ),
        (dc::DeviceError::LoginFailed, DeviceError::WrongPassword),
        (dc::DeviceError::StoreNotEmpty, DeviceError::AlreadySignedIn),
        (
            dc::DeviceError::ApprovalExpired,
            DeviceError::ApprovalExpired,
        ),
        (
            dc::DeviceError::ApprovalMismatch,
            DeviceError::ApprovalRefused,
        ),
        (
            dc::DeviceError::LastTrustedDevice,
            DeviceError::LastTrustedDevice,
        ),
        (dc::DeviceError::SessionExpired, DeviceError::Unauthorized),
        (dc::DeviceError::AccountGone, DeviceError::AccountGone),
    ];
    for (engine, app) in cases {
        assert_eq!(map(engine), app);
    }
    assert_eq!(
        map(dc::DeviceError::RateLimited { retry_after: None }),
        DeviceError::RateLimited {
            retry_after: Duration::from_secs(60)
        }
    );
}

#[tokio::test]
async fn removing_the_last_trusted_device_and_a_stale_sign_in_have_their_own_answers() {
    let (server, approver, _newcomer) = pair();
    server.refuse("/v1/devices/", 409, "last_trusted_device");
    let last = approver.account.remove_device(NEWCOMER).await;
    assert_eq!(last.err(), Some(DeviceError::LastTrustedDevice));
    server.refuse("/v1/devices/", 401, "reauthentication_required");
    let stale = approver.account.remove_device(NEWCOMER).await;
    assert_eq!(stale.err(), Some(DeviceError::ReauthRequired));
    assert_eq!(
        crate::account::api::refusal(&DeviceError::ReauthRequired).code(),
        "reauth_required"
    );
}

#[tokio::test]
async fn under_the_off_gate_nothing_builds_or_calls_the_real_client() {
    let dir = TempDir::new();
    let before = crate::account::engine::CONNECTED.with(std::cell::Cell::get);
    let off = crate::account::AccountCenter::new(
        AccountGate::Off,
        crate::account::AccountBackendKind::Engine {
            address: "http://127.0.0.1:9".into(),
        },
        Arc::new(crate::store::Store::open(&dir.path().join("off.db"), "t").unwrap()),
        dir.path().join("kb.json"),
        Arc::new(std::sync::Mutex::new(())),
    );
    assert!(!off.available());
    assert_eq!(
        crate::account::engine::CONNECTED.with(std::cell::Cell::get),
        before
    );

    let off_default = crate::account::AccountCenter::new(
        AccountGate::Off,
        crate::account::AccountBackendKind::Engine {
            address: crate::account::DEFAULT_ENGINE_URL.into(),
        },
        Arc::new(crate::store::Store::open(&dir.path().join("off-default.db"), "t").unwrap()),
        dir.path().join("kb-default.json"),
        Arc::new(std::sync::Mutex::new(())),
    );
    assert!(!off_default.available());
    assert_eq!(
        crate::account::engine::CONNECTED.with(std::cell::Cell::get),
        before
    );

    // A backend over a counting server, behind the Off gate: every call refuses, nothing is sent.
    let server = Server::new();
    let d = device(&server, APPROVER, "Mac mini", true);
    let backend = crate::account::api::Backend {
        account: d.account.clone(),
        device: d.zones.clone(),
    };
    let gated = crate::account::AccountCenter::with_backend(
        AccountGate::Off,
        backend,
        Arc::new(crate::store::Store::open(&dir.path().join("off2.db"), "t").unwrap()),
        dir.path().join("kb2.json"),
        Arc::new(std::sync::Mutex::new(())),
    );
    assert_eq!(
        gated.devices().await.err().unwrap().code(),
        "account_disabled"
    );
    assert_eq!(
        gated.approval_requests().await.err().unwrap().code(),
        "account_disabled"
    );
    assert!(gated.start_settings_sync(d.zones.clone(), quick()).is_err());
    assert!(gated.view("macos").await.session.is_none());
    assert_eq!(server.calls("/"), 0);
}

#[test]
fn only_a_loopback_address_builds_the_real_client() {
    for refused in [
        "https://api.orbyn.dev",
        "http://localhost:1",
        "http://192.168.1.2",
        "nonsense",
    ] {
        assert!(connect(refused, "This computer").is_err(), "{refused}");
    }
    assert!(connect("http://127.0.0.1:9", "This computer").is_ok());
    assert!(connect("http://[::1]:9", "This computer").is_ok());
}

#[tokio::test]
async fn sign_out_clears_device_tag_and_re_sign_in_updates_it() {
    use crate::account::device_api::DeviceApi as _;
    use crate::account::engine::FileKeyStore;

    let dir = TempDir::new();
    let key_path = dir.path().join("keys.json");
    let server = Server::new();

    let save_identity = |id: &str| {
        let keys = dc::DeviceKeys::generate().unwrap();
        let token = server.add_device(
            id,
            "Mac mini",
            Some(dc::DeviceApp::Engineering.as_str()),
            &keys.public(),
            true,
        );
        FileKeyStore::new(key_path.clone())
            .save(&dc::StoredIdentity {
                device_keys: keys.to_bytes(),
                account_id: ACCOUNT.to_owned(),
                device_id: id.to_owned(),
                email: EMAIL.to_owned(),
                session: Some(dc::StoredSession {
                    token: dc::Zeroizing::new(token),
                    expires_at: "2099-01-01T00:00:00Z".to_owned(),
                }),
                vault_key: dc::Zeroizing::new(crate::util::random_bytes::<32>().unwrap()),
            })
            .unwrap();
    };

    save_identity(APPROVER);
    let client = dc::DeviceClient::new(
        Retrying::with_pause(Wire(server.clone()), Duration::from_millis(1)),
        FileKeyStore::new(key_path.clone()),
        dc::SystemClock,
        dc::ClientConfig {
            device_name: "Mac mini".to_owned(),
            platform: dc::DevicePlatform::Macos,
            app: Some(dc::DeviceApp::Engineering),
        },
    );
    let (account, zones) = parts(
        client,
        Duration::from_millis(300),
        Duration::from_millis(10),
    );

    let _ = zones
        .pull(crate::account::settings_record::ZONE)
        .await
        .unwrap();
    let first_tag = zones.device_tag().expect("device tag set after first open");

    account.sign_out().await.unwrap();
    assert_eq!(
        zones.device_tag(),
        None,
        "sign_out must clear the cached device tag"
    );

    save_identity(NEWCOMER);
    let _ = zones
        .pull(crate::account::settings_record::ZONE)
        .await
        .unwrap();
    let second_tag = zones
        .device_tag()
        .expect("device tag set after second sign-in");
    assert_ne!(
        first_tag, second_tag,
        "re-sign-in with a new device identity must update the device tag"
    );
}

fn labelled_client(
    server: &Arc<Server>,
    id: &str,
    name: &str,
    trusted: bool,
    app: dc::DeviceApp,
) -> dc::DeviceClient<Retrying<Wire>, dc::MemoryStore, dc::SystemClock> {
    let keys = dc::DeviceKeys::generate().unwrap();
    let token = server.add_device(id, name, Some(app.as_str()), &keys.public(), trusted);
    let store = dc::MemoryStore::new();
    store
        .save(&dc::StoredIdentity {
            device_keys: keys.to_bytes(),
            account_id: ACCOUNT.to_owned(),
            device_id: id.to_owned(),
            email: EMAIL.to_owned(),
            session: Some(dc::StoredSession {
                token: dc::Zeroizing::new(token),
                expires_at: "2099-01-01T00:00:00Z".to_owned(),
            }),
            vault_key: dc::Zeroizing::new(crate::util::random_bytes::<32>().unwrap()),
        })
        .unwrap();
    // Wrapped as every real client wraps its transport (retry.rs), so these tests take the same
    // path a shipped cancel does; only the wait between attempts is shortened.
    dc::DeviceClient::new(
        Retrying::with_pause(Wire(server.clone()), Duration::from_millis(1)),
        store,
        dc::SystemClock,
        dc::ClientConfig {
            device_name: name.to_owned(),
            platform: dc::DevicePlatform::Macos,
            app: Some(app),
        },
    )
}
