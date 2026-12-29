//! Endpoint binding for saved per-instance credentials, kept in the OS keychain beside the
//! credentials themselves under their own service name. A binding records the endpoint, its host,
//! the credential aliases it covers and when it was stored. No credential value is ever stored
//! or returned here.
//!
//! A credential is released to a spawn only while its binding matches the connection's current
//! endpoint and names the credential. A missing binding allows a legacy credential only when the
//! connection uses the provider's default endpoint; with a custom endpoint it is withheld until
//! the person explicitly rebinds it.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::backend::{self, Failure, SecretBackend};
use super::instance_secrets::valid_secret_instance_id;

/// Keychain service of a development or unsigned build.
pub const CONNECTION_BINDING_DEV_SERVICE: &str = "app.orbyn.engineering.connection-binding.dev";
/// Keychain service of a release build.
pub const CONNECTION_BINDING_RELEASE_SERVICE: &str = "app.orbyn.engineering.connection-binding";
/// The alias a Claude router auth token is bound under (`ANTHROPIC_AUTH_TOKEN`).
pub const ROUTER_TOKEN_ALIAS: &str = "ANTHROPIC_AUTH_TOKEN";

/// The service this build uses.
pub const fn default_connection_binding_service() -> &'static str {
    if cfg!(debug_assertions) {
        CONNECTION_BINDING_DEV_SERVICE
    } else {
        CONNECTION_BINDING_RELEASE_SERVICE
    }
}

/// A persisted endpoint binding. `endpoint` and `host` are absent for the provider default.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BindingRecord {
    pub endpoint: Option<String>,
    pub host: Option<String>,
    pub credential_aliases: Vec<String>,
    pub bound_at: String,
}

impl BindingRecord {
    /// Whether this binding names `alias`.
    pub fn covers(&self, alias: &str) -> bool {
        self.credential_aliases.iter().any(|known| known == alias)
    }

    /// Whether the bound endpoint still equals the connection's current endpoint.
    pub fn matches_endpoint(&self, current: Option<&str>) -> bool {
        endpoint_matches(self.endpoint.as_deref(), current)
    }
}

/// Trims an endpoint and drops trailing slashes; an empty endpoint is the provider default (`None`).
pub fn normalize_endpoint(endpoint: Option<&str>) -> Option<String> {
    endpoint
        .map(str::trim)
        .filter(|endpoint| !endpoint.is_empty())
        .map(|endpoint| endpoint.trim_end_matches('/').to_owned())
}

/// Whether two endpoints name the same destination. Absent means the provider default.
pub fn endpoint_matches(bound: Option<&str>, current: Option<&str>) -> bool {
    normalize_endpoint(bound) == normalize_endpoint(current)
}

/// The host of an endpoint, with its port when one is written. Never includes userinfo.
pub fn host_of(endpoint: Option<&str>) -> Option<String> {
    let endpoint = normalize_endpoint(endpoint)?;
    let url = reqwest::Url::parse(&endpoint).ok()?;
    let host = url.host_str()?;
    Some(match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    })
}

/// Whether a credential with `alias` may be released to a spawn at `current_endpoint`.
/// * A stored binding allows it only when the endpoint still matches and the binding names it.
/// * With no binding, a legacy credential is allowed only at the provider default endpoint.
pub fn allows(record: Option<&BindingRecord>, current_endpoint: Option<&str>, alias: &str) -> bool {
    match record {
        Some(record) => record.matches_endpoint(current_endpoint) && record.covers(alias),
        None => normalize_endpoint(current_endpoint).is_none(),
    }
}

/// The keychain-backed store of per-instance endpoint bindings.
#[derive(Clone)]
pub struct ConnectionBindings {
    backend: Arc<dyn SecretBackend>,
    service: String,
}

impl ConnectionBindings {
    pub fn new(backend: Arc<dyn SecretBackend>, service: impl Into<String>) -> Self {
        Self {
            backend,
            service: service.into(),
        }
    }

    /// The OS keychain; on platforms without one every call reports unavailable.
    pub fn system(service: impl Into<String>) -> Self {
        Self::new(backend::system(), service)
    }

    /// The stored binding for `instance_id`, or `None` when none was saved.
    pub fn get(&self, instance_id: &str) -> Result<Option<BindingRecord>, Failure> {
        if !valid_secret_instance_id(instance_id) {
            return Ok(None);
        }
        let Some(bytes) = self.backend.get(&self.service, instance_id)? else {
            return Ok(None);
        };
        let text = std::str::from_utf8(&bytes).map_err(|error| {
            tracing::warn!(%error, instance_id, "connection binding record is not valid UTF-8");
            Failure::Other
        })?;
        serde_json::from_str::<BindingRecord>(text)
            .map(Some)
            .map_err(|error| {
                tracing::warn!(%error, instance_id, "connection binding record is not valid JSON");
                Failure::Other
            })
    }

    /// Stores a binding for `instance_id` at `endpoint` covering `aliases`.
    pub fn set(
        &self,
        instance_id: &str,
        endpoint: Option<&str>,
        aliases: &[String],
    ) -> Result<BindingRecord, Failure> {
        if !valid_secret_instance_id(instance_id) {
            return Err(Failure::Other);
        }
        let mut credential_aliases: Vec<String> = aliases.to_vec();
        credential_aliases.sort();
        credential_aliases.dedup();
        let endpoint = normalize_endpoint(endpoint);
        let record = BindingRecord {
            host: host_of(endpoint.as_deref()),
            endpoint,
            credential_aliases,
            bound_at: crate::util::now(),
        };
        let bytes = serde_json::to_vec(&record).map_err(|_| Failure::Other)?;
        self.backend.set(&self.service, instance_id, &bytes)?;
        Ok(record)
    }

    /// Removes the stored binding for `instance_id`. Removing none is fine.
    pub fn clear(&self, instance_id: &str) -> Result<(), Failure> {
        if !valid_secret_instance_id(instance_id) {
            return Ok(());
        }
        self.backend.delete(&self.service, instance_id)
    }
}

impl std::fmt::Debug for ConnectionBindings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectionBindings")
            .field("service", &self.service)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::credentials::MemoryBackend;

    #[test]
    fn endpoints_match_after_trim_and_trailing_slash_only() {
        assert!(endpoint_matches(
            Some("https://api.example.com/"),
            Some("https://api.example.com")
        ));
        assert!(endpoint_matches(
            Some("  https://api.example.com  "),
            Some("https://api.example.com")
        ));
        assert!(endpoint_matches(None, Some("  ")));
        assert!(!endpoint_matches(
            Some("https://a.example.com"),
            Some("https://b.example.com")
        ));
        assert!(!endpoint_matches(Some("https://a.example.com"), None));
        assert_eq!(
            normalize_endpoint(Some(" https://a.example.com/v1/ ")),
            Some("https://a.example.com/v1".to_owned())
        );
        assert_eq!(
            host_of(Some("https://api.example.com:8443/v1")),
            Some("api.example.com:8443".to_owned())
        );
        assert_eq!(
            host_of(Some("http://127.0.0.1:4096")),
            Some("127.0.0.1:4096".to_owned())
        );
        assert_eq!(host_of(None), None);
    }

    #[test]
    fn a_missing_binding_allows_only_the_provider_default_and_a_mismatch_withholds() {
        assert!(allows(None, None, "OPENAI_API_KEY"));
        assert!(!allows(
            None,
            Some("https://api.example.com"),
            "OPENAI_API_KEY"
        ));
        let record = BindingRecord {
            endpoint: Some("https://a.example.com".into()),
            host: Some("a.example.com".into()),
            credential_aliases: vec!["OPENAI_API_KEY".into()],
            bound_at: "2026-12-16T00:00:00Z".into(),
        };
        assert!(allows(
            Some(&record),
            Some("https://a.example.com/"),
            "OPENAI_API_KEY"
        ));
        assert!(!allows(
            Some(&record),
            Some("https://b.example.com"),
            "OPENAI_API_KEY"
        ));
        assert!(!allows(
            Some(&record),
            Some("https://a.example.com"),
            "OTHER_KEY"
        ));
        assert!(!allows(Some(&record), None, "OPENAI_API_KEY"));
    }

    #[test]
    fn bindings_persist_in_the_memory_backend_and_clear() {
        let backend = Arc::new(MemoryBackend::default());
        let bindings = ConnectionBindings::new(backend.clone(), CONNECTION_BINDING_DEV_SERVICE);
        assert_eq!(bindings.get("claude-work").unwrap(), None);
        let record = bindings
            .set(
                "claude-work",
                Some("https://api.example.com/"),
                &["B".into(), "A".into(), "A".into()],
            )
            .unwrap();
        assert_eq!(record.endpoint.as_deref(), Some("https://api.example.com"));
        assert_eq!(record.host.as_deref(), Some("api.example.com"));
        assert_eq!(
            record.credential_aliases,
            vec!["A".to_owned(), "B".to_owned()]
        );
        assert!(record.bound_at.ends_with('Z'));
        let restarted = ConnectionBindings::new(backend, CONNECTION_BINDING_DEV_SERVICE);
        assert_eq!(restarted.get("claude-work").unwrap(), Some(record));
        restarted.clear("claude-work").unwrap();
        assert_eq!(restarted.get("claude-work").unwrap(), None);
    }

    #[test]
    fn invalid_ids_never_touch_the_keychain() {
        let backend = Arc::new(MemoryBackend::default());
        let bindings = ConnectionBindings::new(backend, CONNECTION_BINDING_DEV_SERVICE);
        assert_eq!(bindings.get("../evil").unwrap(), None);
        assert_eq!(bindings.set("../evil", None, &[]), Err(Failure::Other));
        assert_eq!(bindings.clear("../evil"), Ok(()));
    }

    #[test]
    fn corrupt_binding_records_fail_closed_instead_of_looking_unbound() {
        let backend = Arc::new(MemoryBackend::default());
        let bindings = ConnectionBindings::new(backend.clone(), CONNECTION_BINDING_DEV_SERVICE);
        backend
            .set(CONNECTION_BINDING_DEV_SERVICE, "claude-work", &[0xFF, 0xFE])
            .unwrap();
        assert_eq!(bindings.get("claude-work"), Err(Failure::Other));
        backend
            .set(CONNECTION_BINDING_DEV_SERVICE, "claude-work", b"{not json")
            .unwrap();
        assert_eq!(bindings.get("claude-work"), Err(Failure::Other));
    }

    #[test]
    fn access_denied_binding_is_read_only_on_get_and_recovers_on_explicit_set() {
        let backend = Arc::new(MemoryBackend::default());
        let bindings = ConnectionBindings::new(backend.clone(), CONNECTION_BINDING_DEV_SERVICE);
        bindings
            .set(
                "harness:acl",
                Some("https://a.example.com"),
                &["API_KEY".into()],
            )
            .unwrap();
        backend.deny_item_access(CONNECTION_BINDING_DEV_SERVICE, "harness:acl");

        assert_eq!(bindings.get("harness:acl"), Err(Failure::AccessDenied));
        assert!(backend.is_item_acl_denied(CONNECTION_BINDING_DEV_SERVICE, "harness:acl"));
        assert!(
            backend
                .bytes(CONNECTION_BINDING_DEV_SERVICE, "harness:acl")
                .is_some()
        );

        let updated = bindings
            .set(
                "harness:acl",
                Some("https://b.example.com"),
                &["API_KEY".into()],
            )
            .unwrap();
        assert_eq!(updated.endpoint.as_deref(), Some("https://b.example.com"));
        assert!(!backend.is_item_acl_denied(CONNECTION_BINDING_DEV_SERVICE, "harness:acl"));
        assert_eq!(bindings.get("harness:acl").unwrap(), Some(updated));
    }
}
