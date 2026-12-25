//! What the account half and the sync half share: the client, the Engine's state and where its
//! snapshot is kept.

use std::sync::Arc;

use orbyn_device_client as dc;
use tokio::sync::{Mutex, MutexGuard};

use super::errors::map;
use super::snapshot::SnapshotStore;
use crate::account::device_api::DeviceError;

pub(super) struct Shared<T, S, C> {
    pub(super) client: dc::DeviceClient<T, S, C>,
    engine: Mutex<Option<dc::Engine>>,
    snapshots: Arc<dyn SnapshotStore>,
    /// The name this device's stamps carry, known once the Engine is open.
    tag: std::sync::Mutex<Option<String>>,
    /// Zone keys this device owes a device it just approved, because sending them failed.
    owed: std::sync::Mutex<std::collections::BTreeMap<String, String>>,
    /// A wipe was started and the keys could not all be deleted. Nothing opens the client again
    /// until a retry has finished it.
    wipe_owed: std::sync::atomic::AtomicBool,
}

impl<T, S, C> Shared<T, S, C>
where
    T: dc::DeviceApi + 'static,
    S: dc::KeyStore + 'static,
    C: dc::Clock + 'static,
{
    pub(super) fn new(
        client: dc::DeviceClient<T, S, C>,
        snapshots: Arc<dyn SnapshotStore>,
    ) -> Self {
        Self {
            client,
            engine: Mutex::new(None),
            snapshots,
            tag: std::sync::Mutex::new(None),
            owed: std::sync::Mutex::default(),
            wipe_owed: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// The Engine's state, opened from the snapshot (or empty) the first time it is needed.
    pub(super) async fn engine(&self) -> Result<MutexGuard<'_, Option<dc::Engine>>, DeviceError> {
        let mut guard = self.engine.lock().await;
        // Checked under the lock, so a wipe that is running cannot be overtaken by an open.
        if self.wipe_owed.load(std::sync::atomic::Ordering::SeqCst) {
            // The last wipe did not finish: finish it, and open nothing until it has.
            self.wipe_locked(&mut guard)
                .map_err(|_| DeviceError::Unauthorized)?;
            return Err(DeviceError::Unauthorized);
        }
        if guard.is_none() {
            let mut opened = match self.client.open_engine(self.snapshots.load()) {
                Ok(opened) => opened,
                Err(error) => {
                    if matches!(error, dc::DeviceError::NotSignedIn) {
                        // No keys: a sealed snapshot left behind (a wipe finished by the store
                        // after a restart) can never be opened, so it goes too.
                        self.snapshots.clear();
                    }
                    return Err(map(error));
                }
            };
            let now = u64::try_from(unix_secs()).unwrap_or(0).saturating_mul(1000);
            *self.tag_lock() = Some(format!("{:016x}", opened.tick(now).device));
            *guard = Some(opened);
        }
        Ok(guard)
    }

    pub(super) fn save(&self, engine: &dc::Engine) {
        self.snapshots.save(&engine.snapshot());
    }

    /// Destroys this device's key material and the Engine's state: a sign-out, a removal of this
    /// device, a session the service ended, or an account that is gone. The sealed snapshot goes
    /// first, then the keys (identity, token, vault key and the snapshot's anchor), so no
    /// order leaves a snapshot that an old vault key could still open.
    ///
    /// A failed key delete is returned and remembered: `wipe_owed` stays set, so `engine` keeps
    /// refusing and the next call retries, instead of a signed-in client opening again.
    pub(super) async fn forget(&self) -> Result<(), dc::StoreError> {
        // The engine lock is held through the whole wipe, so nothing opens the client half way.
        let mut guard = self.engine.lock().await;
        self.wipe_locked(&mut guard)
    }

    fn wipe_locked(&self, engine: &mut Option<dc::Engine>) -> Result<(), dc::StoreError> {
        self.wipe_owed
            .store(true, std::sync::atomic::Ordering::SeqCst);
        *engine = None;
        *self.tag_lock() = None;
        self.owed().clear();
        self.snapshots.clear();
        let cleared = self.client.store().clear();
        if cleared.is_ok() {
            self.wipe_owed
                .store(false, std::sync::atomic::Ordering::SeqCst);
        } else {
            tracing::warn!("the device keys could not be deleted; the wipe is owed");
        }
        cleared
    }

    pub(super) fn tag(&self) -> Option<String> {
        self.tag_lock().clone()
    }

    fn tag_lock(&self) -> std::sync::MutexGuard<'_, Option<String>> {
        self.tag
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn owed(&self) -> std::sync::MutexGuard<'_, std::collections::BTreeMap<String, String>> {
        self.owed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Enrollment can precede the signed comparison. Keep the obligation until Engine
    /// publishes this approval, then let the SDK verify it before sealing any keys.
    pub(super) fn owe_keys(&self, device: &str, approval: String) {
        self.owed().insert(device.to_owned(), approval);
    }

    pub(super) fn owes_keys(&self) -> bool {
        !self.owed().is_empty()
    }

    /// The SDK can successfully send zero envelopes. Only count a matching approval
    /// if the SDK verified this recipient from the same list it will use for sealing.
    pub(super) fn settle(&self, list: &dc::DeviceList, verified: &[dc::Peer]) -> Vec<String> {
        let owed = self.owed();
        list.devices
            .iter()
            .filter(|device| {
                !device.current
                    && device.state == dc::DeviceState::Trusted
                    && verified.iter().any(|peer| peer.device_id == device.id)
                    && device.approval_signature.is_some()
                    && device
                        .approval_id
                        .as_ref()
                        .is_some_and(|id| owed.get(&device.id) == Some(id))
            })
            .map(|device| device.id.clone())
            .collect()
    }

    pub(super) fn paid(&self, ids: &[String]) {
        let mut owed = self.owed();
        for id in ids {
            owed.remove(id);
        }
    }

    /// This device's ids and the app's view of its session.
    pub(super) fn session(
        &self,
        device_name: &str,
    ) -> Result<crate::account::SessionInfo, DeviceError> {
        let (_, device_id, email) = self
            .client
            .identity()
            .map_err(map)?
            .ok_or(DeviceError::Unauthorized)?;
        Ok(crate::account::SessionInfo {
            email,
            device_id,
            device_name: device_name.to_owned(),
        })
    }
}

pub(super) fn unix_secs() -> i64 {
    crate::util::unix_now()
}
