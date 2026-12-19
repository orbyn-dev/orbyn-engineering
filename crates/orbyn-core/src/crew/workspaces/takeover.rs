//! Epoch-gated Browser Human Takeover Coordinator and `SecretGuard` (Phase 4).
//!
//! - Purely in-memory: NEVER persisted to SQLite so process restarts cannot brick control.
//! - Uses an opaque `lease_id` that is NEVER leaked in public `BrowserTakeoverStatus` snapshots.
//! - Monotonic `epoch` fences stale automation commands across takeover/release cycles.
//! - 65-second dead-man's switch (`sweep_silent`) auto-releases if the viewer goes silent.
//! - `can_automate` returns `Err("human_takeover_active")` while held (never queues stale clicks).
//! - `SecretGuard` blocks JS eval and screenshots while credentials are present in DOM.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use orbyn_contracts::BrowserTakeoverStatus;

use crate::error::{CoreError, Result};
use crate::util::new_id;

/// Dead-man's switch silence timeout in milliseconds (65 seconds).
pub const TAKEOVER_SILENCE_TIMEOUT_MS: u64 = 65_000;

#[derive(Clone, Debug, Default)]
struct TakeoverEntry {
    epoch: u64,
    lease_id: Option<String>,
    viewer_id: Option<String>,
    last_heartbeat_ms: Option<u64>,
    secret_tabs: HashSet<String>,
}

impl TakeoverEntry {
    fn is_expired(&self, now_ms: u64) -> bool {
        match (self.lease_id.as_ref(), self.last_heartbeat_ms) {
            (Some(_), Some(last)) => now_ms.saturating_sub(last) >= TAKEOVER_SILENCE_TIMEOUT_MS,
            _ => false,
        }
    }

    fn clear_lease(&mut self) {
        if self.lease_id.is_some() {
            self.epoch = self.epoch.saturating_add(1);
            self.lease_id = None;
            self.viewer_id = None;
            self.last_heartbeat_ms = None;
        }
    }

    fn to_public_status(&self, workspace_id: &str) -> BrowserTakeoverStatus {
        BrowserTakeoverStatus {
            workspace_id: workspace_id.to_owned(),
            active: self.lease_id.is_some(),
            epoch: self.epoch,
            viewer_id: self.viewer_id.clone(),
            last_heartbeat_ms: self.last_heartbeat_ms,
            secret_in_dom: !self.secret_tabs.is_empty(),
        }
    }
}

/// In-memory coordinator for epoch-gated browser human takeover and `SecretGuard`.
#[derive(Default)]
pub struct BrowserTakeoverCoordinator {
    entries: Mutex<HashMap<String, TakeoverEntry>>,
    pub(super) runs: Mutex<HashMap<String, super::runtime::BoundWorkspace>>,
}

impl BrowserTakeoverCoordinator {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock_entries(&self) -> std::sync::MutexGuard<'_, HashMap<String, TakeoverEntry>> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Takes human control of `workspace_id`, incrementing `epoch` and minting an opaque
    /// `lease_id` returned only to the caller (never exposed in public snapshots).
    pub fn take_control(
        &self,
        workspace_id: &str,
        viewer_id: &str,
        now_ms: u64,
    ) -> (BrowserTakeoverStatus, String) {
        let mut map = self.lock_entries();
        let entry = map.entry(workspace_id.to_owned()).or_default();
        entry.epoch = entry.epoch.saturating_add(1);
        let lease_id = new_id();
        entry.lease_id = Some(lease_id.clone());
        entry.viewer_id = Some(viewer_id.to_owned());
        entry.last_heartbeat_ms = Some(now_ms);
        (entry.to_public_status(workspace_id), lease_id)
    }

    /// Renews the dead-man's switch timer for an active takeover lease.
    pub fn heartbeat(
        &self,
        workspace_id: &str,
        lease_id: &str,
        now_ms: u64,
    ) -> Result<BrowserTakeoverStatus> {
        let mut map = self.lock_entries();
        let entry = map
            .get_mut(workspace_id)
            .ok_or_else(|| CoreError::NotFound("browser takeover".into()))?;
        if entry.is_expired(now_ms) {
            entry.clear_lease();
            return Err(CoreError::WorkspaceRefused("takeover_lease_expired".into()));
        }
        if entry.lease_id.as_deref() != Some(lease_id) {
            return Err(CoreError::WorkspaceRefused("invalid_takeover_lease".into()));
        }
        entry.last_heartbeat_ms = Some(now_ms);
        Ok(entry.to_public_status(workspace_id))
    }

    /// Sweeps all workspaces whose human viewer has been silent for >= 65 seconds,
    /// releasing control and incrementing their epoch.
    pub fn sweep_silent(&self, now_ms: u64) -> Vec<String> {
        let mut map = self.lock_entries();
        let mut released = Vec::new();
        for (workspace_id, entry) in map.iter_mut() {
            if entry.is_expired(now_ms) {
                entry.clear_lease();
                released.push(workspace_id.clone());
            }
        }
        released
    }

    /// Validates a release request's `lease_id` without mutating state, so callers can
    /// commit durable audit + DB updates BEFORE mutating in-memory takeover state.
    pub fn verify_release_lease(&self, workspace_id: &str, lease_id: Option<&str>) -> Result<()> {
        let Some(expected) = lease_id else {
            return Ok(());
        };
        let map = self.lock_entries();
        let matches = map
            .get(workspace_id)
            .is_some_and(|entry| entry.lease_id.as_deref() == Some(expected));
        if !matches {
            return Err(CoreError::WorkspaceRefused("invalid_takeover_lease".into()));
        }
        Ok(())
    }

    /// Releases human control. When `lease_id` is `Some`, verifies it matches the active
    /// lease; when `None` (authenticated person override), releases unconditionally.
    pub fn release_control(
        &self,
        workspace_id: &str,
        lease_id: Option<&str>,
    ) -> Result<BrowserTakeoverStatus> {
        let mut map = self.lock_entries();
        let entry = map.entry(workspace_id.to_owned()).or_default();
        if let Some(expected) = lease_id
            && entry.lease_id.as_deref() != Some(expected)
        {
            return Err(CoreError::WorkspaceRefused("invalid_takeover_lease".into()));
        }
        entry.clear_lease();
        Ok(entry.to_public_status(workspace_id))
    }

    /// Checks whether browser automation may proceed for `workspace_id`.
    /// Returns `Err("human_takeover_active")` while held (never queues stale clicks),
    /// or `Ok(current_epoch)` when automation is permitted.
    pub fn can_automate(
        &self,
        workspace_id: &str,
        now_ms: u64,
    ) -> std::result::Result<u64, &'static str> {
        let mut map = self.lock_entries();
        let Some(entry) = map.get_mut(workspace_id) else {
            return Ok(0);
        };
        if entry.is_expired(now_ms) {
            entry.clear_lease();
        }
        if entry.lease_id.is_some() {
            return Err("human_takeover_active");
        }
        Ok(entry.epoch)
    }

    /// `SecretGuard`: marks that a password/credential input is present in the DOM,
    /// blocking JS eval and screenshots until navigation clears it.
    pub fn mark_secret_in_dom(&self, workspace_id: &str) {
        let mut map = self.lock_entries();
        map.entry(workspace_id.to_owned())
            .or_default()
            .secret_tabs
            .insert("*".into());
    }
    /// `SecretGuard`: replaces the tab set with live owned tabs that currently hold credentials.
    pub fn replace_secret_tabs(&self, workspace_id: &str, tabs: Vec<String>) {
        let mut map = self.lock_entries();
        map.entry(workspace_id.to_owned()).or_default().secret_tabs = tabs.into_iter().collect();
    }

    /// `SecretGuard`: clears DOM secret flag after navigation leaves the credential page.
    pub fn clear_secret_on_navigate(&self, workspace_id: &str) {
        let mut map = self.lock_entries();
        if let Some(entry) = map.get_mut(workspace_id) {
            entry.secret_tabs.clear();
        }
    }

    /// `SecretGuard`: returns `Err("secret_in_dom")` while credentials are present in DOM,
    /// blocking eval/screenshots.
    pub fn can_eval_or_screenshot(
        &self,
        workspace_id: &str,
    ) -> std::result::Result<(), &'static str> {
        let map = self.lock_entries();
        if map
            .get(workspace_id)
            .is_some_and(|entry| !entry.secret_tabs.is_empty())
        {
            return Err("secret_in_dom");
        }
        Ok(())
    }

    /// Returns a public snapshot for `workspace_id` (never leaks `lease_id`).
    pub fn status(&self, workspace_id: &str, now_ms: u64) -> BrowserTakeoverStatus {
        let mut map = self.lock_entries();
        let Some(entry) = map.get_mut(workspace_id) else {
            return BrowserTakeoverStatus {
                workspace_id: workspace_id.to_owned(),
                active: false,
                epoch: 0,
                viewer_id: None,
                last_heartbeat_ms: None,
                secret_in_dom: false,
            };
        };
        if entry.is_expired(now_ms) {
            entry.clear_lease();
        }
        entry.to_public_status(workspace_id)
    }

    /// Removes in-memory state when a workspace is torn down.
    pub fn remove_workspace(&self, workspace_id: &str) {
        let mut map = self.lock_entries();
        map.remove(workspace_id);
    }
}
