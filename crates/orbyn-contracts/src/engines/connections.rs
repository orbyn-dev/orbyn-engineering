//! Connection binding, endpoint rebinding and connection test for named provider instances.
//! A saved credential is bound to the endpoint it was saved for; changing the endpoint needs an
//! explicit rebind, and the binding is enforced when the credential is released to a spawn.
//! Credentials are named by alias only: no value, length or suffix ever appears here.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::ProviderInstance;

wire_enum! {
/// How far a connection test got. `reachable` includes the endpoint and runtime probe;
/// `authenticated` adds sign-in; `models` adds a model list; `session` adds a confirmed session.
pub enum ConnectionTestStage {
    Reachable,
    Authenticated,
    Models,
    Session,
}
}

wire! {
/// The persisted endpoint binding for one provider instance. `endpoint` and `host` are absent
/// when the connection uses the provider's default endpoint. `credential_aliases` are the
/// saved credential names covered by the binding; `bound_at` is absent when no binding is stored.
pub struct ProviderInstanceBinding {
    pub instance_id: String,
    /// The endpoint the credential is bound to; absent for the provider's default endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub endpoint: Option<String>,
    /// The endpoint's host, for a readable binding summary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub host: Option<String>,
    /// Saved credential names covered by the stored binding (env keys and
    /// `ANTHROPIC_AUTH_TOKEN` for a Claude router token). Never values. Empty when unbound.
    pub credential_aliases: Vec<String>,
    /// Every saved credential name for this instance, whether bound or not.
    pub saved_credential_aliases: Vec<String>,
    /// True when a binding record is stored.
    pub bound: bool,
    /// RFC 3339 UTC time the binding was stored; absent when unbound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub bound_at: Option<String>,
}
}

wire! {
/// Change a provider instance's endpoint and explicitly bind every saved credential to it.
/// An endpoint that differs from the stored binding requires `credential_aliases` to name every
/// saved credential; otherwise the change is refused with `409 endpoint_binding_required`.
#[serde(deny_unknown_fields)]
pub struct ProviderInstanceEndpointRequest {
    /// The new endpoint. An empty string clears it, returning to the provider's default.
    pub endpoint: String,
    /// Every saved credential alias explicitly rebound to the new endpoint.
    #[serde(default)]
    pub credential_aliases: Vec<String>,
    /// Optional revision of the saved instance list; a stale revision is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub expected_revision: Option<String>,
}
}

wire! {
/// Bind every saved credential to the instance's current endpoint without changing it.
#[serde(deny_unknown_fields)]
pub struct ProviderInstanceRebindRequest {
    /// Every saved credential alias being rebound.
    #[serde(default)]
    pub credential_aliases: Vec<String>,
    /// Optional revision of the saved instance list; a stale revision is refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub expected_revision: Option<String>,
}
}

wire! {
/// The updated instance and its persisted binding after an endpoint change or rebind.
pub struct ProviderInstanceBindingResult {
    pub instance: ProviderInstance,
    pub binding: ProviderInstanceBinding,
}
}

wire! {
/// What a connection test found. It sends no model request and no credential: one empty GET
/// checks the endpoint and the shared readiness probe checks the runtime and sign-in.
pub struct ConnectionTestResult {
    pub ok: bool,
    pub stage: ConnectionTestStage,
    /// A plain-language result, or the first failing step's detail. Never a secret.
    pub message: String,
    /// RFC 3339 UTC time of this test.
    pub checked_at: String,
    /// Always true: the test sends no prompt and no credential, so it spends no paid model traffic.
    pub sends_no_paid_traffic: bool,
}
}
