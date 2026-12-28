//! Optional, separately-authorized organization billing reconciliation.
//!
//! Ordinary chat never reads or requires organization admin credentials. Optional admin API
//! keys for supported providers (`openai`, `anthropic`) are stored in their own OS keychain
//! namespace (`app.orbyn.engineering.org-billing` / `.dev`), scoped per connection
//! (`org-billing:<provider>:<connection_id>`) inside a bound JSON envelope tied to `base_url`
//! and `connection_id`, never returned in API responses or logs, and redacted in all errors.

pub(crate) mod clients;
pub(crate) mod reconcile;
mod support;

#[cfg(test)]
mod tests_lifecycle;
#[cfg(test)]
mod tests_reconcile;
#[cfg(test)]
mod tests_recovery;

pub use reconcile::reconcile_provider;
#[cfg(test)]
pub(crate) use reconcile::reconcile_provider_at;
pub use support::provider_support_catalog;
pub(crate) use support::{
    clean_optional, ensure_supported_provider, validate_base_url, validate_org_id,
};

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use orbyn_contracts::{
    OrgBillingConnectRequest, OrgBillingConnection, OrgBillingDisconnectResponse,
    OrgBillingOverview,
};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use zeroize::Zeroizing;

use crate::credentials::{Failure, MAX_KEY_LEN, SecretBackend};
use crate::store::Store;

/// Keychain service name for development/unsigned builds.
pub const ORG_BILLING_DEV_SERVICE: &str = "app.orbyn.engineering.org-billing.dev";

/// Keychain service name for release builds.
pub const ORG_BILLING_RELEASE_SERVICE: &str = "app.orbyn.engineering.org-billing";

/// Returns the keychain service name for this build.
pub const fn default_org_billing_service() -> &'static str {
    if cfg!(debug_assertions) {
        ORG_BILLING_DEV_SERVICE
    } else {
        ORG_BILLING_RELEASE_SERVICE
    }
}

/// Supported organization billing providers.
pub const SUPPORTED_PROVIDERS: &[&str] = &["openai", "anthropic"];

const KEY_PREFIX: &str = "org-billing:";
const SETTING_PREFIX: &str = "org_billing.connection.";

/// An organization billing admin API key. Never prints its value in `Debug`, has no `Display`,
/// and zeroizes on drop.
#[derive(Clone)]
pub(crate) struct AdminApiKey(Zeroizing<String>);

impl AdminApiKey {
    pub(crate) fn new(raw: &str) -> Result<Self, OrgBillingError> {
        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed.len() > MAX_KEY_LEN
            || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(OrgBillingError::InvalidKey);
        }
        Ok(Self(Zeroizing::new(trimmed.to_owned())))
    }

    pub(crate) fn expose(&self) -> &str {
        self.0.as_str()
    }
}

impl std::fmt::Debug for AdminApiKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[redacted]")
    }
}

/// Keychain payload binding an admin API key to its exact `base_url` and `connection_id`.
#[derive(Serialize, Deserialize)]
struct BoundKeyEnvelope {
    key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    base_url: Option<String>,
    connection_id: String,
}

impl Drop for BoundKeyEnvelope {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.key);
    }
}

impl std::fmt::Debug for BoundKeyEnvelope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BoundKeyEnvelope")
            .field("key", &"[redacted]")
            .field("base_url", &self.base_url)
            .field("connection_id", &self.connection_id)
            .finish()
    }
}

/// Errors returned by organization billing connection & reconciliation operations.
/// No variant ever carries an admin API key.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum OrgBillingError {
    #[error("organization billing reconciliation is not supported for provider `{0}`")]
    UnsupportedProvider(String),
    #[error("the admin API key is empty, too long, or contains whitespace or control characters")]
    InvalidKey,
    #[error("invalid organization billing input: {0}")]
    InvalidInput(String),
    #[error("invalid organization billing base URL: {0}")]
    InvalidBaseUrl(String),
    #[error("invalid reconciliation time window: {0}")]
    InvalidWindow(String),
    #[error("organization billing is not connected for provider `{0}`")]
    NotConnected(String),
    #[error("Organization billing connection changed. Retry to refresh the connection.")]
    ConnectionChanged,
    #[error(
        "stored organization billing key binding does not match connection metadata for `{0}`; reconnect to rebind"
    )]
    KeyBindingMismatch(String),
    #[error("there is no usable keychain on this computer")]
    KeychainUnavailable,
    #[error("the keychain refused access for now")]
    KeychainBlocked,
    #[error("{}", crate::credentials::KEYCHAIN_ACCESS_DENIED_MESSAGE)]
    KeychainAccessDenied,
    #[error("the keychain failed")]
    KeychainFailed,
    #[error("failed to read or write organization billing metadata: {0}")]
    Store(String),
    #[error("{message}")]
    ProviderAuth {
        provider: String,
        status: u16,
        message: String,
    },
    #[error("{message}")]
    ProviderRateLimited { provider: String, message: String },
    #[error("{message}")]
    ProviderUpstream {
        provider: String,
        status: Option<u16>,
        message: String,
    },
}

/// Non-secret metadata persisted in the local settings table for one org billing connection.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct StoredConnectionMeta {
    pub(crate) provider: String,
    pub(crate) connection_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) org_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) base_url: Option<String>,
    pub(crate) connected_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) last_synced_at: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) pending_delete: Vec<String>,
}

fn provider_lock(store: &Store, provider: &str) -> Arc<Mutex<()>> {
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<Mutex<()>>>>> = OnceLock::new();
    let table = LOCKS.get_or_init(|| Mutex::new(HashMap::new()));
    let key = format!("{}:{provider}", store.epoch());
    let mut guard = table
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    Arc::clone(guard.entry(key).or_insert_with(|| Arc::new(Mutex::new(()))))
}

pub(crate) fn keychain_account(provider: &str, connection_id: &str) -> String {
    format!("{KEY_PREFIX}{provider}:{connection_id}")
}

pub(crate) fn setting_key(provider: &str) -> String {
    format!("{SETTING_PREFIX}{provider}")
}

fn now_rfc3339() -> String {
    OffsetDateTime::now_utc()
        .format(&Rfc3339)
        .unwrap_or_default()
}

pub(crate) fn map_keychain_error(failure: Failure) -> OrgBillingError {
    match failure {
        Failure::Unusable => OrgBillingError::KeychainUnavailable,
        Failure::Blocked => OrgBillingError::KeychainBlocked,
        Failure::AccessDenied => OrgBillingError::KeychainAccessDenied,
        Failure::Other => OrgBillingError::KeychainFailed,
    }
}

enum StoredMetaState {
    Absent,
    Valid(StoredConnectionMeta),
    Corrupt,
}

fn read_meta_state(store: &Store, provider: &str) -> Result<StoredMetaState, OrgBillingError> {
    let raw = store
        .setting(&setting_key(provider))
        .map_err(|err| OrgBillingError::Store(err.to_string()))?;
    let Some(text) = raw.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()) else {
        return Ok(StoredMetaState::Absent);
    };
    match serde_json::from_str::<StoredConnectionMeta>(&text) {
        Ok(meta) => Ok(StoredMetaState::Valid(meta)),
        Err(_) => Ok(StoredMetaState::Corrupt),
    }
}

pub(crate) fn read_meta(
    store: &Store,
    provider: &str,
) -> Result<Option<StoredConnectionMeta>, OrgBillingError> {
    let raw = store
        .setting(&setting_key(provider))
        .map_err(|err| OrgBillingError::Store(err.to_string()))?;
    let Some(text) = raw.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let meta: StoredConnectionMeta = serde_json::from_str(&text)
        .map_err(|err| OrgBillingError::Store(format!("corrupt org billing metadata: {err}")))?;
    Ok(Some(meta))
}

fn push_unique(list: &mut Vec<String>, id: String) {
    if !id.is_empty() && !list.iter().any(|existing| existing == &id) {
        list.push(id);
    }
}

/// Retries deleting each pending `connection_id` from the keychain.
/// Returns `(remaining_ids, first_failure)`.
fn drain_pending_deletes(
    backend: &Arc<dyn SecretBackend>,
    service: &str,
    provider: &str,
    ids: &[String],
) -> (Vec<String>, Option<Failure>) {
    let mut remaining = Vec::new();
    let mut first_failure = None;
    for id in ids {
        let account = keychain_account(provider, id);
        if let Err(failure) = backend.delete(service, &account) {
            if first_failure.is_none() {
                first_failure = Some(failure);
            }
            push_unique(&mut remaining, id.clone());
        }
    }
    (remaining, first_failure)
}

fn write_meta(store: &Store, meta: &StoredConnectionMeta) -> Result<(), OrgBillingError> {
    let json =
        serde_json::to_string(meta).map_err(|err| OrgBillingError::Store(err.to_string()))?;
    store
        .set_setting(&setting_key(&meta.provider), &json)
        .map_err(|err| OrgBillingError::Store(err.to_string()))
}

fn clear_meta(store: &Store, provider: &str) -> Result<(), OrgBillingError> {
    store
        .set_setting(&setting_key(provider), "")
        .map_err(|err| OrgBillingError::Store(err.to_string()))
}

/// Parses a bound keychain payload and verifies its `connection_id` and `base_url` match `meta`.
pub(crate) fn parse_bound_key(
    raw_bytes: &Zeroizing<Vec<u8>>,
    meta: &StoredConnectionMeta,
) -> Result<AdminApiKey, OrgBillingError> {
    let text = std::str::from_utf8(raw_bytes)
        .map_err(|_| OrgBillingError::KeyBindingMismatch(meta.provider.clone()))?;
    let envelope: BoundKeyEnvelope = serde_json::from_str(text)
        .map_err(|_| OrgBillingError::KeyBindingMismatch(meta.provider.clone()))?;
    if envelope.connection_id != meta.connection_id || envelope.base_url != meta.base_url {
        return Err(OrgBillingError::KeyBindingMismatch(meta.provider.clone()));
    }
    AdminApiKey::new(envelope.key.as_str())
}

/// Lists all optional org billing connections (without secrets) and provider support declarations.
pub fn list_overview(
    backend: &Arc<dyn SecretBackend>,
    service: &str,
    store: &Store,
) -> Result<OrgBillingOverview, OrgBillingError> {
    let mut connections = Vec::with_capacity(SUPPORTED_PROVIDERS.len());
    for provider in SUPPORTED_PROVIDERS {
        let lock = provider_lock(store, provider);
        let _guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let connection = match read_meta_state(store, provider)? {
            StoredMetaState::Valid(m) => {
                let account = keychain_account(provider, &m.connection_id);
                let status = match backend.get(service, &account) {
                    Ok(Some(bytes)) if !bytes.is_empty() => match parse_bound_key(&bytes, &m) {
                        Ok(_) => "connected",
                        Err(_) => "binding_mismatch",
                    },
                    Ok(_) => "missing_key",
                    Err(Failure::Unusable) => "keychain_unavailable",
                    Err(Failure::Blocked) => "keychain_blocked",
                    Err(Failure::AccessDenied) => "keychain_access_denied",
                    Err(Failure::Other) => "keychain_failed",
                };
                OrgBillingConnection {
                    provider: m.provider,
                    status: status.to_owned(),
                    message: None,
                    org_id: m.org_id,
                    label: m.label,
                    base_url: m.base_url,
                    connected_at: Some(m.connected_at),
                    last_synced_at: m.last_synced_at,
                }
            }
            StoredMetaState::Corrupt => OrgBillingConnection {
                provider: (*provider).to_owned(),
                status: "corrupt_metadata".to_owned(),
                message: Some(
                    "Stored organization billing metadata is corrupt; reconnect or disconnect to reset."
                        .to_owned(),
                ),
                org_id: None,
                label: None,
                base_url: None,
                connected_at: None,
                last_synced_at: None,
            },
            StoredMetaState::Absent => OrgBillingConnection {
                provider: (*provider).to_owned(),
                status: "disconnected".to_owned(),
                message: None,
                org_id: None,
                label: None,
                base_url: None,
                connected_at: None,
                last_synced_at: None,
            },
        };
        connections.push(connection);
    }

    Ok(OrgBillingOverview {
        connections,
        providers: provider_support_catalog(),
    })
}

/// Connects or updates an optional organization billing admin credential for a supported provider.
pub fn connect(
    backend: &Arc<dyn SecretBackend>,
    service: &str,
    store: &Store,
    provider: &str,
    request: &OrgBillingConnectRequest,
) -> Result<OrgBillingConnection, OrgBillingError> {
    connect_with_writer(backend, service, store, provider, request, write_meta)
}

pub(crate) fn connect_with_writer(
    backend: &Arc<dyn SecretBackend>,
    service: &str,
    store: &Store,
    provider: &str,
    request: &OrgBillingConnectRequest,
    write_fn: impl FnOnce(&Store, &StoredConnectionMeta) -> Result<(), OrgBillingError>,
) -> Result<OrgBillingConnection, OrgBillingError> {
    let provider = ensure_supported_provider(provider)?;
    let key = AdminApiKey::new(&request.admin_api_key)?;
    let base_url = match clean_optional(request.base_url.as_deref()) {
        Some(raw) => Some(validate_base_url(&raw)?),
        None => None,
    };
    let org_id = match clean_optional(request.org_id.as_deref()) {
        Some(raw) => Some(validate_org_id(&raw)?),
        None => None,
    };
    let label = clean_optional(request.label.as_deref());

    let lock = provider_lock(store, &provider);
    let _guard = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    // Load existing metadata before touching the keychain. If stored JSON is corrupt, allow
    // connect() to overwrite and recover it (an old unreadable connection_id key may remain
    // orphaned in the OS keychain because its ID cannot be parsed).
    let existing = match read_meta_state(store, &provider)? {
        StoredMetaState::Valid(m) => Some(m),
        StoredMetaState::Absent | StoredMetaState::Corrupt => None,
    };
    let new_connection_id = crate::util::new_id();
    let new_account = keychain_account(&provider, &new_connection_id);

    let envelope = BoundKeyEnvelope {
        key: key.expose().to_owned(),
        base_url: base_url.clone(),
        connection_id: new_connection_id.clone(),
    };
    let payload = Zeroizing::new(
        serde_json::to_vec(&envelope).map_err(|err| OrgBillingError::Store(err.to_string()))?,
    );
    backend
        .set(service, &new_account, &payload)
        .map_err(map_keychain_error)?;

    let binding_changed = existing
        .as_ref()
        .is_some_and(|m| m.base_url != base_url || m.org_id != org_id);
    let (connected_at, last_synced_at) = match (&existing, binding_changed) {
        (Some(prev), false) => (prev.connected_at.clone(), prev.last_synced_at.clone()),
        _ => (now_rfc3339(), None),
    };

    // Carry forward any previously undeleted connection IDs plus the displaced active ID so they
    // are durably tracked even if deletion fails or the process crashes mid-rotation.
    let mut pending_delete = Vec::new();
    if let Some(prev) = &existing {
        for old_id in &prev.pending_delete {
            if old_id != &new_connection_id {
                push_unique(&mut pending_delete, old_id.clone());
            }
        }
        if prev.connection_id != new_connection_id {
            push_unique(&mut pending_delete, prev.connection_id.clone());
        }
    }

    let mut meta = StoredConnectionMeta {
        provider: provider.clone(),
        connection_id: new_connection_id,
        org_id: org_id.clone(),
        label: label.clone(),
        base_url: base_url.clone(),
        connected_at: connected_at.clone(),
        last_synced_at: last_synced_at.clone(),
        pending_delete,
    };

    if let Err(err) = write_fn(store, &meta) {
        // Roll back the newly written keychain entry; any previous connection_id entry stays intact.
        let _ = backend.delete(service, &new_account);
        return Err(err);
    }

    if !meta.pending_delete.is_empty() {
        let (remaining, _) =
            drain_pending_deletes(backend, service, &provider, &meta.pending_delete);
        if remaining != meta.pending_delete {
            meta.pending_delete = remaining;
            let _ = write_meta(store, &meta);
        }
    }

    Ok(OrgBillingConnection {
        provider,
        status: "connected".to_owned(),
        message: None,
        org_id,
        label,
        base_url,
        connected_at: Some(connected_at),
        last_synced_at,
    })
}

/// Disconnects an organization billing provider and deletes its secret (plus any previously
/// undeleted old keys in `pending_delete`) from the OS keychain.
/// Fails honestly and preserves metadata if any keychain deletion fails so the person can retry.
/// If stored metadata is corrupt/unreadable, clears the corrupt record to allow recovery (an old
/// unreadable `connection_id` key may remain orphaned in the OS keychain).
pub fn disconnect(
    backend: &Arc<dyn SecretBackend>,
    service: &str,
    store: &Store,
    provider: &str,
) -> Result<OrgBillingDisconnectResponse, OrgBillingError> {
    let provider = ensure_supported_provider(provider)?;
    let lock = provider_lock(store, &provider);
    let _guard = lock
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    let mut meta = match read_meta_state(store, &provider)? {
        StoredMetaState::Absent => {
            return Ok(OrgBillingDisconnectResponse {
                provider,
                disconnected: true,
            });
        }
        StoredMetaState::Corrupt => {
            clear_meta(store, &provider)?;
            return Ok(OrgBillingDisconnectResponse {
                provider,
                disconnected: true,
            });
        }
        StoredMetaState::Valid(m) => m,
    };

    let active_account = keychain_account(&provider, &meta.connection_id);
    let active_res = backend.delete(service, &active_account);
    let (remaining_pending, pending_err) =
        drain_pending_deletes(backend, service, &provider, &meta.pending_delete);

    if let Some(failure) = active_res.err().or(pending_err) {
        if remaining_pending != meta.pending_delete {
            meta.pending_delete = remaining_pending;
            let _ = write_meta(store, &meta);
        }
        return Err(map_keychain_error(failure));
    }

    clear_meta(store, &provider)?;
    Ok(OrgBillingDisconnectResponse {
        provider,
        disconnected: true,
    })
}
