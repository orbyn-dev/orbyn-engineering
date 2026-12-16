//! One worker per zone. It pulls, merges, applies, and uploads the outbox against the
//! adapter, then sleeps until a live notice, a local change or its backoff timer wakes
//! it. Its failures end in a status, never in an error to a caller, and nothing a
//! person does (a settings write, a run, a request) ever waits on it: they only touch
//! the local store. A failing zone backs off by itself; other zones are unaffected.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use tokio::sync::watch;
use tokio_util::sync::CancellationToken;

use super::KeybindingFile;
use super::api::refusal;
use super::apply;
use super::device_api::{DeviceApi, DeviceError, DeviceStatus, ZoneSnapshot};
use super::merge::{Record, Stamp};
use super::settings_record::{self as names, MAX_RECORD_BYTES, record_bytes};
use super::status::{PauseReason, SignOutReason, StatusHub, SyncState};
use super::usage_record;
use crate::error::{CoreError, Result};
use crate::store::Store;

/// Upload rounds in one cycle before giving the zone a rest, so edits that keep
/// arriving cannot hold the worker in a loop.
const MAX_ROUNDS: usize = 5;

#[derive(Clone, Copy, Debug)]
pub struct SyncTiming {
    pub backoff_base: Duration,
    pub backoff_max: Duration,
}

impl Default for SyncTiming {
    fn default() -> Self {
        Self {
            backoff_base: Duration::from_secs(2),
            backoff_max: Duration::from_secs(300),
        }
    }
}

pub(super) struct ZoneWorker {
    pub zone: &'static str,
    pub store: Arc<Store>,
    pub api: Arc<dyn DeviceApi>,
    pub status: Arc<StatusHub>,
    pub keybindings: KeybindingFile,
    pub timing: SyncTiming,
    pub environment_theme_tx: Option<watch::Sender<Option<orbyn_contracts::EnvironmentTheme>>>,
}

/// Stops its worker when dropped, or when `stop` is awaited.
pub struct SyncHandle {
    cancel: CancellationToken,
    task: Option<tokio::task::JoinHandle<()>>,
    usage_task: Option<tokio::task::JoinHandle<()>>,
}

impl SyncHandle {
    pub async fn stop(mut self) {
        self.cancel.cancel();
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
        if let Some(usage_task) = self.usage_task.take() {
            let _ = usage_task.await;
        }
    }
}

impl Drop for SyncHandle {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

pub(super) fn spawn(worker: ZoneWorker, self_device_id: String) -> SyncHandle {
    let cancel = CancellationToken::new();
    let usage_task = Some(spawn_usage_pull(
        worker.store.clone(),
        worker.api.clone(),
        self_device_id,
        cancel.clone(),
    ));
    let task = tokio::spawn(worker.run(cancel.clone()));
    SyncHandle {
        cancel,
        task: Some(task),
        usage_task,
    }
}

fn map_usage_device_error(store: &Store, error: DeviceError) -> CoreError {
    if matches!(error, DeviceError::Unauthorized | DeviceError::AccountGone) {
        let _ = store.clear_peer_usage_snapshots();
    }
    refusal(&error)
}

/// Pushes this device's usage snapshot (when provided) and pulls all valid peer
/// usage snapshots from the `engineering.usage` multi-record zone.
pub async fn sync_usage_with_api(
    store: &Store,
    api: &dyn DeviceApi,
    local: Option<&usage_record::UsageDeviceSnapshot>,
    self_device_id: &str,
) -> Result<usize> {
    let self_id = usage_record::sanitize_device_id(self_device_id);
    if let Some(snapshot) = local {
        let mut bounded = snapshot.clone();
        // Leave headroom for HLC stamp metadata, then confirm serialized stamped record fits.
        let stamp = Stamp {
            wall_ms: crate::util::unix_now_ms(),
            counter: 0,
            device: api.device_tag().unwrap_or_else(|| self_id.clone()),
        };
        let mut budget = usage_record::MAX_RECORD_BYTES.saturating_sub(1024);
        let record = loop {
            usage_record::fit_within_limit(&mut bounded, budget);
            let candidate = usage_record::to_record(&bounded, stamp.clone());
            if record_bytes(&candidate) <= usage_record::MAX_RECORD_BYTES || budget == 0 {
                break candidate;
            }
            budget = budget.saturating_sub(4096);
        };
        api.push_record(
            usage_record::ZONE,
            usage_record::RECORD_TYPE,
            &self_id,
            &record,
        )
        .await
        .map_err(|error| map_usage_device_error(store, error))?;
    }

    let records = api
        .pull_records(usage_record::ZONE)
        .await
        .map_err(|error| map_usage_device_error(store, error))?;

    let mut seen = BTreeSet::new();
    for (record_id, record) in records {
        if usage_record::sanitize_device_id(&record_id) == self_id {
            continue;
        }
        let Some(snap) = usage_record::from_record(&record) else {
            continue;
        };
        if usage_record::sanitize_device_id(&snap.device_id) == self_id {
            continue;
        }
        let payload_json = serde_json::to_string(&snap)?;
        store.upsert_peer_usage_snapshot(
            &snap.device_id,
            &snap.device_name,
            &snap.os,
            &snap.scanned_at,
            &payload_json,
        )?;
        seen.insert(snap.device_id);
    }

    for cached in store.list_peer_usage_snapshots()? {
        if !seen.contains(&cached.device_id) {
            store.delete_peer_usage_snapshot(&cached.device_id)?;
        }
    }

    Ok(seen.len())
}

/// Spawns the background notice listener that pulls peer usage snapshots whenever
/// live relay notices arrive, plus one initial pull immediately upon spawn.
pub fn spawn_usage_pull(
    store: Arc<Store>,
    api: Arc<dyn DeviceApi>,
    self_device_id: String,
    cancel: CancellationToken,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut notices = api.notices();
        notices.borrow_and_update();
        if cancel.is_cancelled() {
            return;
        }
        tokio::select! {
            () = cancel.cancelled() => return,
            _ = sync_usage_with_api(&store, api.as_ref(), None, &self_device_id) => {}
        }
        loop {
            tokio::select! {
                () = cancel.cancelled() => return,
                () = changed(&mut notices) => {
                    notices.borrow_and_update();
                    tokio::select! {
                        () = cancel.cancelled() => return,
                        _ = sync_usage_with_api(&store, api.as_ref(), None, &self_device_id) => {}
                    }
                }
            }
        }
    })
}

enum Flow {
    /// Nothing more to do until something wakes the worker.
    Idle,
    Retry(Duration),
    Stop,
}

/// Why a cycle ended early.
enum Failure {
    Device(DeviceError),
    Local(CoreError),
    /// More edits arrived than a cycle will chase.
    Busy,
}

impl From<DeviceError> for Failure {
    fn from(error: DeviceError) -> Self {
        Self::Device(error)
    }
}

impl From<CoreError> for Failure {
    fn from(error: CoreError) -> Self {
        Self::Local(error)
    }
}

/// A receiver that never fires once its sender is gone, instead of firing for ever.
async fn changed<T>(receiver: &mut watch::Receiver<T>) {
    if receiver.changed().await.is_err() {
        std::future::pending::<()>().await;
    }
}

impl ZoneWorker {
    async fn run(self, cancel: CancellationToken) {
        let mut local = self.store.subscribe_account_changes();
        let mut notices = self.api.notices();
        let mut device = self.api.status();
        let (mut failures, mut offline_since) = (0u32, None::<i64>);
        loop {
            local.borrow_and_update();
            notices.borrow_and_update();
            device.borrow_and_update();
            let wait = match self.cycle(&mut failures, &mut offline_since).await {
                Flow::Stop => return,
                Flow::Idle => None,
                Flow::Retry(delay) => Some(delay),
            };
            tokio::select! {
                () = cancel.cancelled() => return,
                () = changed(&mut local) => {}
                () = changed(&mut notices) => {}
                () = changed(&mut device) => {}
                () = async {
                    match wait {
                        Some(delay) => tokio::time::sleep(delay).await,
                        None => std::future::pending().await,
                    }
                } => {}
            }
        }
    }

    /// Counts that are true whatever the network does.
    fn counts(&self) -> (usize, usize, usize, usize) {
        let waiting = self.store.account_outbox_len(self.zone).unwrap_or(0);
        let skipped = self.store.account_skipped_len(self.zone).unwrap_or(0);
        let conflicts = self
            .store
            .account_conflicts(self.zone)
            .map_or(0, |list| list.len());
        let held_back = self.store.account_held_back_len(self.zone).unwrap_or(0);
        (waiting, skipped, conflicts, held_back)
    }

    fn show(&self, state: SyncState) {
        let (waiting, not_synced, conflicts, held_back) = self.counts();
        self.status.publish(super::AccountStatus {
            state,
            waiting,
            not_synced,
            conflicts,
            held_back,
            last_synced: None,
        });
    }

    async fn cycle(&self, failures: &mut u32, offline_since: &mut Option<i64>) -> Flow {
        let client = self.api.status().borrow().clone();
        match client {
            DeviceStatus::SignedOut => {
                self.show(SyncState::SignedOut { reason: None });
                return Flow::Idle;
            }
            DeviceStatus::SigningIn => {
                self.show(SyncState::SigningIn);
                return Flow::Idle;
            }
            DeviceStatus::Paused { .. } => {
                self.show(SyncState::Paused {
                    reason: PauseReason::ZoneFailed,
                });
                return Flow::Idle;
            }
            DeviceStatus::Online | DeviceStatus::Offline { .. } => {}
        }
        self.show(SyncState::Syncing);
        match self.sync_once().await {
            Ok(keyboard_ok) => {
                *failures = 0;
                *offline_since = None;
                self.show(if keyboard_ok {
                    SyncState::Online
                } else {
                    SyncState::Paused {
                        reason: PauseReason::InvalidKeyboardFile,
                    }
                });
                Flow::Idle
            }
            Err(failure) => {
                // The session is over or the account is gone: the keys and the sealed snapshot
                // go now, so a removed device does not keep every zone key (D10).
                if matches!(
                    failure,
                    Failure::Device(DeviceError::Unauthorized | DeviceError::AccountGone)
                ) {
                    self.api.wipe_keys().await;
                }
                self.failed(failure, failures, offline_since)
            }
        }
    }

    /// The client's errors as app behaviour: see the table in docs/account.md.
    fn failed(
        &self,
        failure: Failure,
        failures: &mut u32,
        offline_since: &mut Option<i64>,
    ) -> Flow {
        let pause = |reason| {
            self.show(SyncState::Paused { reason });
            Flow::Idle
        };
        match failure {
            Failure::Device(DeviceError::Offline | DeviceError::Server { retryable: true })
            | Failure::Busy => {
                *failures += 1;
                let since = *offline_since.get_or_insert_with(crate::util::unix_now);
                self.show(SyncState::Offline { since_unix: since });
                Flow::Retry(self.backoff(*failures))
            }
            Failure::Device(DeviceError::RateLimited { retry_after }) => {
                self.show(SyncState::Throttled {
                    retry_after_secs: retry_after.as_secs(),
                });
                Flow::Retry(retry_after)
            }
            Failure::Device(DeviceError::TooLarge) => pause(PauseReason::TooLarge),
            Failure::Device(DeviceError::ProtectionAdvanced) => {
                pause(PauseReason::ProtectionAdvanced)
            }
            Failure::Device(DeviceError::DeletionScheduled) => {
                pause(PauseReason::DeletionScheduled)
            }
            Failure::Device(DeviceError::Unauthorized) => {
                // The keys are already destroyed (`wipe_keys`, above); settings and the
                // outbox stay, so signing in again resumes where this left off.
                let _ = self.store.clear_peer_usage_snapshots();
                self.show(SyncState::SignedOut {
                    reason: Some(SignOutReason::SessionEnded),
                });
                Flow::Stop
            }
            Failure::Device(DeviceError::AccountGone) => {
                let _ = self.store.clear_peer_usage_snapshots();
                self.show(SyncState::SignedOut {
                    reason: Some(SignOutReason::AccountGone),
                });
                Flow::Stop
            }
            Failure::Device(
                DeviceError::Server { retryable: false }
                | DeviceError::InvalidKey
                | DeviceError::Conflict(_)
                | DeviceError::InviteRequired
                | DeviceError::WrongPassword
                | DeviceError::InvalidCode
                | DeviceError::RequestGone
                | DeviceError::ApprovalExpired
                | DeviceError::WrongDigits { .. }
                | DeviceError::DigitsLocked
                | DeviceError::ProofFailed
                | DeviceError::ReauthRequired
                | DeviceError::LastTrustedDevice
                | DeviceError::AlreadySignedIn
                | DeviceError::KeysNotSaved
                | DeviceError::ApprovalRefused,
            ) => pause(PauseReason::ZoneFailed),
            Failure::Local(error) => {
                tracing::warn!(
                    code = error.code(),
                    zone = self.zone,
                    "account sync could not use the local store"
                );
                *failures += 1;
                self.show(SyncState::Paused {
                    reason: PauseReason::ZoneFailed,
                });
                Flow::Retry(self.backoff(*failures))
            }
        }
    }

    /// Exponential backoff with jitter of up to a fifth either way.
    fn backoff(&self, failures: u32) -> Duration {
        let doubled = self
            .timing
            .backoff_base
            .saturating_mul(1u32 << failures.saturating_sub(1).min(16));
        let capped = doubled.min(self.timing.backoff_max);
        let jitter = crate::util::random_bytes::<1>().map_or(128, |bytes| bytes[0]);
        capped.mul_f64(0.8 + 0.4 * f64::from(jitter) / 255.0)
    }

    /// One pull, merge, apply and upload. `Ok(false)` means everything synced but the
    /// keybindings file could not be written, which the status says.
    async fn sync_once(&self) -> Result<bool, Failure> {
        // What the account held at the last pull or conflict, so a setting left out of an
        // upload can keep the value the account has.
        let mut remote = Record::new();
        if let Some(snapshot) = self.api.pull(self.zone).await? {
            self.merge(&snapshot)?;
            remote = snapshot.record;
        }
        let mut keyboard = self.apply()?;
        for _ in 0..MAX_ROUNDS {
            if self.store.account_outbox_len(self.zone)? == 0 {
                return Ok(keyboard);
            }
            let record = self.uploadable(&remote)?;
            let base = self.store.account_version(self.zone)?;
            match self.api.push(self.zone, base, &record).await {
                Ok(version) => {
                    self.store.account_pushed(self.zone, &record, version)?;
                }
                Err(DeviceError::Conflict(current)) => {
                    self.merge(&current)?;
                    remote = current.record;
                    keyboard &= self.apply()?;
                }
                Err(error) => return Err(error.into()),
            }
        }
        if self.store.account_outbox_len(self.zone)? == 0 {
            Ok(keyboard)
        } else {
            Err(Failure::Busy)
        }
    }

    /// The record to upload. The Engine contract uploads the whole record, so this is the
    /// merged record, not only this device's changes, and another device's value is never
    /// left out of it, with two deliberate exceptions: a set-element removal marker older
    /// than the horizon is compacted away, and a record still over the limit loses the
    /// largest settings waiting to upload (they stay local, the status counts them, and the
    /// account keeps the older value it holds, which is passed on but never applied here). A record
    /// that is too large without this device's changes pauses the zone.
    fn uploadable(&self, remote: &Record) -> Result<Record, Failure> {
        self.store
            .account_compact(self.zone, crate::util::unix_now_ms())?;
        let mut record = self.store.account_record(self.zone)?;
        while record_bytes(&record) > MAX_RECORD_BYTES {
            let queued = self.store.account_outbox_names(self.zone)?;
            let Some(biggest) = queued
                .into_iter()
                .filter(|name| record.contains_key(name))
                .max_by_key(|name| {
                    record_bytes(&Record::from([(name.clone(), record[name].clone())]))
                })
            else {
                return Err(DeviceError::TooLarge.into());
            };
            self.store.account_keep_local(self.zone, &biggest)?;
            // The account keeps the value it has; only this device's newer one stays here.
            match remote.get(&biggest) {
                Some(held) => record.insert(biggest, held.clone()),
                None => record.remove(&biggest),
            };
        }
        Ok(record)
    }

    fn merge(&self, snapshot: &ZoneSnapshot) -> Result<(), CoreError> {
        let report = self
            .store
            .account_merge(self.zone, &snapshot.record, snapshot.version)?;
        if report.conflicts > 0 {
            self.show(SyncState::Syncing);
        }
        Ok(())
    }

    /// Applies what the account changed since this device last applied it: only the
    /// allowlist, through the apply plan, in one transaction with the read, and without
    /// queuing anything again. A field is applied once, so nothing the person did here
    /// since (a value over its limit, a keybindings file edited by hand, a change that
    /// failed to queue) is put back. Returns whether the keybindings file took its rules.
    fn apply(&self) -> Result<bool, CoreError> {
        let (rules, names, theme_changed) = self.store.change_settings_synced(|snapshot| {
            let stored = |key: &str| {
                snapshot
                    .globals
                    .get(&format!("pref:{key}"))
                    .and_then(|text| serde_json::from_str::<Value>(text).ok())
            };
            let plan = apply::plan(&snapshot.account);
            let mut writes = Vec::new();
            let mut theme_changed = false;
            for (key, value) in &plan.values {
                if stored(key) != *value {
                    theme_changed |= key == "default_theme";
                    crate::settings::preferences::prepare_synced_write(
                        &mut writes,
                        key,
                        value.as_ref(),
                    );
                }
            }
            for (key, edit) in &plan.sets {
                let before = stored(key);
                let list = Value::Array(apply::edited_list(before.as_ref(), edit));
                let valid = crate::settings::preferences::check_synced(key, &list).is_ok();
                let unchanged = before.as_ref() == Some(&list)
                    || (before.is_none() && list.as_array().is_some_and(Vec::is_empty));
                if valid && !unchanged {
                    crate::settings::preferences::prepare_synced_write(
                        &mut writes,
                        key,
                        Some(&list),
                    );
                }
            }
            let names: Vec<String> = snapshot
                .account
                .keys()
                .filter(|name| names::is_keybinding_name(name))
                .cloned()
                .collect();
            Ok(((plan.keybindings, names, theme_changed), writes))
        })?;
        if theme_changed && let Some(tx) = &self.environment_theme_tx {
            crate::settings::environment::notify_environment_theme_with(&self.store, tx);
        }
        if names.is_empty() {
            return Ok(true);
        }
        if rules.is_empty() {
            self.store.account_mark_applied(self.zone, &names)?;
            return Ok(true);
        }
        let wrote = crate::settings::keybindings::write_synced_rules(
            &self.keybindings.path,
            &self.keybindings.writer,
            &rules,
        );
        if wrote.is_ok() {
            self.store.account_mark_applied(self.zone, &names)?;
        }
        Ok(wrote.is_ok())
    }
}

#[cfg(test)]
mod usage_sync_tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use async_trait::async_trait;
    use serde_json::json;
    use tokio::sync::watch;
    use tokio_util::sync::CancellationToken;

    use super::super::device_api::{DeviceApi, DeviceError, DeviceStatus, Version, ZoneSnapshot};
    use super::super::fake::FakeDeviceApi;
    use super::super::merge::{Field, Record, Stamp};
    use super::super::usage_record::{
        self, SyncedEngineUsage, SyncedUsageEntry, UsageDeviceSnapshot,
    };
    use super::{spawn_usage_pull, sync_usage_with_api};
    use crate::error::CoreError;
    use crate::store::Store;
    use crate::testing::TempDir;

    fn open_store() -> (TempDir, Arc<Store>) {
        let dir = TempDir::new();
        let store = Store::open(&dir.path().join("orbyn.sqlite3"), "epoch-a").unwrap();
        (dir, Arc::new(store))
    }

    fn sample_snapshot(device_id: &str, device_name: &str, os: &str) -> UsageDeviceSnapshot {
        UsageDeviceSnapshot {
            device_id: device_id.to_owned(),
            device_name: device_name.to_owned(),
            os: os.to_owned(),
            scanned_at: "2026-12-07T10:00:00Z".to_owned(),
            engines: vec![SyncedEngineUsage {
                engine: "claude".to_owned(),
                status: "scanned".to_owned(),
                entries: vec![SyncedUsageEntry {
                    day: "2026-12-07".to_owned(),
                    model: "claude-sonnet-4-5".to_owned(),
                    tier: "standard".to_owned(),
                    account: None,
                    input: 100,
                    output: 50,
                    cache_read: 20,
                    cache_write: 10,
                    unknown: 0,
                    estimated_cost: Some(0.01),
                    reported_cost: None,
                    reported_currency: None,
                }],
            }],
        }
    }

    fn sample_stamp(device: &str) -> Stamp {
        Stamp {
            wall_ms: 1_760_000_000_000,
            counter: 0,
            device: device.to_owned(),
        }
    }

    struct SpyDeviceApi {
        inner: Arc<FakeDeviceApi>,
        pushed: Mutex<Vec<(String, String, String)>>,
    }

    impl SpyDeviceApi {
        fn new(inner: Arc<FakeDeviceApi>) -> Self {
            Self {
                inner,
                pushed: Mutex::new(Vec::new()),
            }
        }

        fn pushed_meta(&self) -> Vec<(String, String, String)> {
            self.pushed.lock().unwrap().clone()
        }
    }

    #[async_trait]
    impl DeviceApi for SpyDeviceApi {
        async fn pull(&self, zone: &str) -> Result<Option<ZoneSnapshot>, DeviceError> {
            self.inner.pull(zone).await
        }

        async fn push(
            &self,
            zone: &str,
            base: Option<Version>,
            record: &Record,
        ) -> Result<Version, DeviceError> {
            self.inner.push(zone, base, record).await
        }

        async fn pull_records(&self, zone: &str) -> Result<Vec<(String, Record)>, DeviceError> {
            self.inner.pull_records(zone).await
        }

        async fn push_record(
            &self,
            zone: &str,
            record_type: &str,
            record_id: &str,
            record: &Record,
        ) -> Result<(), DeviceError> {
            self.pushed.lock().unwrap().push((
                zone.to_owned(),
                record_type.to_owned(),
                record_id.to_owned(),
            ));
            self.inner
                .push_record(zone, record_type, record_id, record)
                .await
        }

        fn status(&self) -> watch::Receiver<DeviceStatus> {
            self.inner.status()
        }

        fn notices(&self) -> watch::Receiver<u64> {
            self.inner.notices()
        }
    }

    #[tokio::test]
    async fn sync_usage_pushes_self_pulls_peers_and_skips_invalid_or_self() {
        let (_dir, store) = open_store();
        let fake = Arc::new(FakeDeviceApi::new());
        let spy = SpyDeviceApi::new(fake.clone());

        let local = sample_snapshot("Self PC!", "My Mac", "macos");
        let peer_valid = sample_snapshot("peer-linux", "Linux Box", "linux");
        fake.peer_write_record(
            usage_record::ZONE,
            "peer-linux",
            usage_record::to_record(&peer_valid, sample_stamp("peer-linux")),
        );

        let invalid_record = Record::from([(
            "api_key".to_owned(),
            Field {
                value: json!("secret"),
                stamp: sample_stamp("bad"),
            },
        )]);
        fake.peer_write_record(usage_record::ZONE, "peer-invalid", invalid_record);

        let self_copy = sample_snapshot("self-pc", "My Mac Copy", "macos");
        fake.peer_write_record(
            usage_record::ZONE,
            "other-record-id-same-device",
            usage_record::to_record(&self_copy, sample_stamp("self-pc")),
        );

        let count = sync_usage_with_api(&store, &spy, Some(&local), "Self PC!")
            .await
            .unwrap();
        assert_eq!(count, 1);

        assert_eq!(
            spy.pushed_meta(),
            vec![(
                usage_record::ZONE.to_owned(),
                usage_record::RECORD_TYPE.to_owned(),
                "self-pc".to_owned(),
            )]
        );
        let remote = fake.pull_records(usage_record::ZONE).await.unwrap();
        let pushed_self = remote
            .iter()
            .find(|(id, _)| id == "self-pc")
            .expect("self snapshot pushed");
        let parsed_self = usage_record::from_record(&pushed_self.1).unwrap();
        assert_eq!(parsed_self.device_id, "self-pc");
        assert_eq!(parsed_self.device_name, "My Mac");

        let cached = store.list_peer_usage_snapshots().unwrap();
        assert_eq!(cached.len(), 1);
        assert_eq!(cached[0].device_id, "peer-linux");
        assert_eq!(cached[0].device_name, "Linux Box");
        assert_eq!(cached[0].os, "linux");
        let decoded: UsageDeviceSnapshot = serde_json::from_str(&cached[0].payload).unwrap();
        assert_eq!(decoded, peer_valid);
    }

    #[tokio::test]
    async fn sync_usage_prunes_removed_peers() {
        let (_dir, store) = open_store();
        let fake_initial = FakeDeviceApi::new();
        let peer_a = sample_snapshot("peer-a", "Alpha", "linux");
        let peer_b = sample_snapshot("peer-b", "Beta", "windows");
        let rec_a = usage_record::to_record(&peer_a, sample_stamp("peer-a"));
        let rec_b = usage_record::to_record(&peer_b, sample_stamp("peer-b"));
        fake_initial.peer_write_record(usage_record::ZONE, "peer-a", rec_a);
        fake_initial.peer_write_record(usage_record::ZONE, "peer-b", rec_b.clone());

        let count = sync_usage_with_api(&store, &fake_initial, None, "self-pc")
            .await
            .unwrap();
        assert_eq!(count, 2);
        assert_eq!(store.list_peer_usage_snapshots().unwrap().len(), 2);

        let fake_after_removal = FakeDeviceApi::new();
        fake_after_removal.peer_write_record(usage_record::ZONE, "peer-b", rec_b);

        let count = sync_usage_with_api(&store, &fake_after_removal, None, "self-pc")
            .await
            .unwrap();
        assert_eq!(count, 1);
        let remaining = store.list_peer_usage_snapshots().unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].device_id, "peer-b");
    }

    #[tokio::test]
    async fn sync_usage_clears_peer_snapshots_on_unauthorized_and_account_gone() {
        let (_dir, store) = open_store();
        let fake = FakeDeviceApi::new();

        for (error, expected_code) in [
            (DeviceError::Unauthorized, "session_ended"),
            (DeviceError::AccountGone, "account_gone"),
        ] {
            store
                .upsert_peer_usage_snapshot(
                    "peer-a",
                    "Alpha",
                    "linux",
                    "2026-12-07T10:00:00Z",
                    "{}",
                )
                .unwrap();
            assert_eq!(store.list_peer_usage_snapshots().unwrap().len(), 1);

            fake.fail_every_call(Some(error));
            let err = sync_usage_with_api(&store, &fake, None, "self-pc")
                .await
                .unwrap_err();
            assert!(
                matches!(err, CoreError::Account { code, .. } if code == expected_code),
                "unexpected error: {err:?}"
            );
            assert!(store.list_peer_usage_snapshots().unwrap().is_empty());
        }
    }

    #[tokio::test]
    async fn spawn_usage_pull_runs_initial_pull_reacts_to_notices_and_cancels() {
        let (_dir, store) = open_store();
        let fake = Arc::new(FakeDeviceApi::new());
        let peer_a = sample_snapshot("peer-a", "Alpha", "linux");
        fake.peer_write_record(
            usage_record::ZONE,
            "peer-a",
            usage_record::to_record(&peer_a, sample_stamp("peer-a")),
        );

        let cancel = CancellationToken::new();
        let handle = spawn_usage_pull(
            store.clone(),
            fake.clone(),
            "self-pc".to_owned(),
            cancel.clone(),
        );

        tokio::time::timeout(Duration::from_secs(2), async {
            while store.list_peer_usage_snapshots().unwrap().len() != 1 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("initial pull stored peer-a");

        let peer_b = sample_snapshot("peer-b", "Beta", "windows");
        fake.peer_write_record(
            usage_record::ZONE,
            "peer-b",
            usage_record::to_record(&peer_b, sample_stamp("peer-b")),
        );

        tokio::time::timeout(Duration::from_secs(2), async {
            while store.list_peer_usage_snapshots().unwrap().len() != 2 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("notice pull stored peer-b");

        cancel.cancel();
        tokio::time::timeout(Duration::from_secs(2), handle)
            .await
            .expect("usage pull stopped on cancel")
            .expect("usage pull task did not panic");
    }
}
