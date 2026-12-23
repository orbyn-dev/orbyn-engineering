#![allow(dead_code, unused_imports)]
//! Privileged `Orbyn Computer Use.app` helper IPC client, content-hash launcher, and driver.

#[cfg(unix)]
pub mod client;
#[cfg(unix)]
pub mod driver;
pub mod launcher;

use std::sync::{Arc, Mutex};

use orbyn_computer::{HelperEvent, HelperPermissionsStatus};
use orbyn_contracts::{ComputerMode, ComputerUseConfig, SystemPermissionStatus};
use serde::{Deserialize, Serialize};
use tokio::sync::{broadcast, watch};

use super::ComputerBackend;
use super::native_parse::plain_permission_status;
use crate::store::Store;

#[cfg(unix)]
pub use client::HelperClient;
#[cfg(unix)]
pub use driver::HelperDesktopDriver;
pub use launcher::*;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelperStatus {
    pub installed: bool,
    pub staged: bool,
    pub running: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ad_hoc_signed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum HelperInterrupt {
    PausedByHuman {
        reason: String,
        delta_px: Option<f64>,
    },
    AbortedByEsc,
}

impl HelperInterrupt {
    pub fn denial_reason(&self) -> String {
        match self {
            Self::AbortedByEsc => "Computer Use aborted by double-Esc.".to_owned(),
            Self::PausedByHuman { reason, .. } => format!("Computer Use paused: {reason}"),
        }
    }
}

/// Bridges live helper `PausedByHuman` / `AbortedByEsc` events into [`Store`] and gateway waiters.
pub(super) struct HelperEventBridge {
    tx: watch::Sender<Option<HelperInterrupt>>,
    pending: Mutex<Option<broadcast::Receiver<HelperEvent>>>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl HelperEventBridge {
    pub(super) fn new(
        rx: Option<broadcast::Receiver<HelperEvent>>,
        store: Arc<Store>,
        backend: Arc<dyn ComputerBackend>,
    ) -> Self {
        let (tx, _) = watch::channel(None);
        let bridge = Self {
            tx,
            pending: Mutex::new(rx),
            task: Mutex::new(None),
        };
        bridge.ensure_started(&store, &backend);
        bridge
    }

    pub(super) fn ensure_started(&self, store: &Arc<Store>, backend: &Arc<dyn ComputerBackend>) {
        let Ok(h) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let Some(mut rx) = self
            .pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        else {
            return;
        };
        let (store, backend, tx) = (Arc::clone(store), Arc::clone(backend), self.tx.clone());
        let task = h.spawn(async move {
            loop {
                let interrupt = match rx.recv().await {
                    Ok(HelperEvent::PausedByHuman { reason, delta_px }) => {
                        HelperInterrupt::PausedByHuman { reason, delta_px }
                    }
                    Ok(HelperEvent::AbortedByEsc) => HelperInterrupt::AbortedByEsc,
                    Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(broadcast::error::RecvError::Closed) => break,
                };
                backend.stop_stream_sync();
                let mut next = match store.computer_use_config() {
                    Ok(cfg) => cfg,
                    Err(err) => {
                        tracing::error!(
                            %err,
                            "failed to read Computer Use config on helper interrupt; forcing disabled state"
                        );
                        ComputerUseConfig::default()
                    }
                };
                next.enabled = false;
                next.mode = ComputerMode::Off;
                if let Err(err) = store.save_computer_use_config(&next) {
                    tracing::error!(
                        %err,
                        "failed to persist disabled Computer Use config on helper interrupt"
                    );
                }
                let _ = tx.send(Some(interrupt));
                backend.stop_stream().await;
            }
        });
        *self.task.lock().unwrap_or_else(|e| e.into_inner()) = Some(task);
    }

    pub(super) fn last(&self) -> Option<HelperInterrupt> {
        self.tx.borrow().clone()
    }
    pub(super) fn clear(&self) {
        self.tx.send_if_modified(|slot| slot.take().is_some());
    }
    pub(super) fn subscribe(&self) -> watch::Receiver<Option<HelperInterrupt>> {
        self.tx.subscribe()
    }
    pub(super) fn abort(&self) {
        if let Some(h) = self.task.lock().unwrap_or_else(|e| e.into_inner()).take() {
            h.abort();
        }
    }
}

impl Drop for HelperEventBridge {
    fn drop(&mut self) {
        self.abort();
    }
}

pub fn helper_permissions_to_contract(
    s: &HelperPermissionsStatus,
    installed: bool,
) -> SystemPermissionStatus {
    let mut out = plain_permission_status(
        s.accessibility,
        s.screen_recording,
        s.microphone,
        s.detail.clone(),
    );
    out.platform = s.platform.clone();
    out.helper_running = Some(true);
    out.helper_bundle_id = s.bundle_id.clone();
    out.helper_bundle_path = s.bundle_path.clone();
    out.helper_installed = Some(installed);
    out.ad_hoc_signed = s.ad_hoc_signed;
    out.screen_recording_requires_relaunch = s.screen_recording_requires_relaunch;
    out
}

pub fn helper_unavailable_permissions(
    s: Option<&HelperStatus>,
    error: &str,
) -> SystemPermissionStatus {
    let mut out = plain_permission_status(false, false, false, Some(error.to_owned()));
    out.helper_running = Some(false);
    out.helper_bundle_id = s.and_then(|x| x.bundle_id.clone());
    out.helper_bundle_path = s.and_then(|x| x.bundle_path.clone());
    out.helper_installed = Some(s.is_none_or(|x| x.installed));
    out.ad_hoc_signed = s.and_then(|x| x.ad_hoc_signed);
    out
}
