//! Machine-local forge identity rules and resolved repository identities.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::serde_helpers::default_true;

wire_enum! {
/// A source-control forge provider.
pub enum ForgeProvider {
    Github,
    Gitlab,
    AzureDevops,
    Forgejo,
}
}

wire_enum! {
/// The specificity level of a forge identity rule.
pub enum ForgeIdentityScope {
    Repository,
    Owner,
    HostDefault,
}
}

wire! {
/// A machine-local rule mapping a repository, owner, or host default to a signed-in forge account.
pub struct ForgeIdentityRule {
    pub id: String,
    pub provider: ForgeProvider,
    pub host: String,
    pub scope: ForgeIdentityScope,
    pub target: String,
    pub account: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub origin_id: Option<String>,
    pub updated_at: String,
}
}

wire! {
/// Creates or updates a machine-local forge identity rule.
#[serde(deny_unknown_fields)]
pub struct UpsertForgeIdentityRule {
    pub provider: ForgeProvider,
    pub host: String,
    pub scope: ForgeIdentityScope,
    pub target: String,
    pub account: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub origin_id: Option<String>,
}
}

wire! {
/// One signed-in forge CLI account observed for a specific host.
pub struct ForgeHostAccount {
    pub host: String,
    pub account: String,
    pub active: bool,
    /// False when the CLI reported a failed, expired, or invalid login for this account.
    #[serde(default = "default_true")]
    pub available: bool,
}
}

wire_enum! {
/// Whether a repository's forge identity is ready for writes or blocked.
pub enum ForgeIdentityStatus {
    Ready,
    MissingMapping,
    AccountUnavailable,
    RemoteChanged,
    UnsupportedTransport,
}
}

wire! {
/// The resolved forge account and diagnostic status for one repository.
pub struct ResolvedForgeIdentity {
    pub provider: ForgeProvider,
    pub host: String,
    pub repository: String,
    pub account: Option<String>,
    pub rule_scope: Option<ForgeIdentityScope>,
    pub rule_target: Option<String>,
    pub rule_label: String,
    pub status: ForgeIdentityStatus,
    pub available_accounts: Vec<String>,
    pub problem: Option<String>,
    pub origin_id: Option<String>,
}
}

wire! {
/// Sets or clears the repository-scoped forge identity override for a project repository.
#[serde(deny_unknown_fields)]
pub struct SetProjectForgeIdentity {
    /// Account login to pin for this repository; null or empty clears the repository override.
    #[serde(default)]
    pub account: Option<String>,
    /// Opaque identity of the checked origin. Echoed back to reject stale writes if the remote changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub origin_id: Option<String>,
}
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ForgeStatus;
    use serde_json::json;

    #[test]
    fn forge_status_keeps_host_accounts_backwards_compatible() {
        let legacy = json!({
            "id": "github",
            "name": "GitHub",
            "program": "gh",
            "installed": true,
            "version": "gh version 2.60.0",
            "signed_in": true,
            "enabled": true,
            "accounts": ["alice"],
            "problem": null
        });
        let status: ForgeStatus = serde_json::from_value(legacy).unwrap();
        assert_eq!(status.accounts, vec!["alice"]);
        assert!(status.host_accounts.is_empty());
    }

    #[test]
    fn enums_serialize_in_snake_case() {
        assert_eq!(
            serde_json::to_value(ForgeProvider::AzureDevops).unwrap(),
            json!("azure_devops")
        );
        assert_eq!(
            serde_json::to_value(ForgeIdentityScope::HostDefault).unwrap(),
            json!("host_default")
        );
        assert_eq!(
            serde_json::to_value(ForgeIdentityStatus::AccountUnavailable).unwrap(),
            json!("account_unavailable")
        );
    }
}
