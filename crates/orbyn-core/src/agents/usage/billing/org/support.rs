//! Provider support catalog and input validation helpers for organization billing.

use orbyn_contracts::OrgBillingProviderSupport;

use super::{OrgBillingError, SUPPORTED_PROVIDERS};

fn canonical_provider(raw: &str) -> String {
    raw.trim().to_ascii_lowercase()
}

pub(crate) fn ensure_supported_provider(raw: &str) -> Result<String, OrgBillingError> {
    let provider = canonical_provider(raw);
    if SUPPORTED_PROVIDERS.contains(&provider.as_str()) {
        Ok(provider)
    } else {
        Err(OrgBillingError::UnsupportedProvider(
            if provider.is_empty() {
                raw.to_owned()
            } else {
                provider
            },
        ))
    }
}

pub(crate) fn clean_optional(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
}

/// Validates an optional `org_id` so it is safe to send as an HTTP header value.
pub(crate) fn validate_org_id(raw: &str) -> Result<String, OrgBillingError> {
    let trimmed = raw.trim();
    if trimmed.len() > 256
        || trimmed
            .chars()
            .any(|c| c.is_control() || c == '\r' || c == '\n')
        || reqwest::header::HeaderValue::from_str(trimmed).is_err()
    {
        return Err(OrgBillingError::InvalidInput(
            "org_id contains invalid header or control characters".to_owned(),
        ));
    }
    Ok(trimmed.to_owned())
}

fn is_loopback_host(url: &reqwest::Url) -> bool {
    let Some(host) = url.host_str() else {
        return false;
    };
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    let bare = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    bare.parse::<std::net::IpAddr>()
        .is_ok_and(|ip| ip.is_loopback())
}

/// Validates an optional custom base URL (`https://` for remote hosts; `http://` only for
/// loopback hosts `localhost`, `127.0.0.1`, `[::1]`; no embedded credentials, query, or fragment).
pub(crate) fn validate_base_url(raw: &str) -> Result<String, OrgBillingError> {
    let trimmed = raw.trim();
    let parsed = reqwest::Url::parse(trimmed).map_err(|_| {
        OrgBillingError::InvalidBaseUrl("must be a valid http or https URL".to_owned())
    })?;
    match parsed.scheme() {
        "https" => {}
        "http" if is_loopback_host(&parsed) => {}
        "http" => {
            return Err(OrgBillingError::InvalidBaseUrl(
                "plain http:// is only allowed for loopback hosts (localhost, 127.0.0.1, [::1]); use https:// for remote hosts"
                    .to_owned(),
            ));
        }
        _ => {
            return Err(OrgBillingError::InvalidBaseUrl(
                "scheme must be https (or http for loopback hosts)".to_owned(),
            ));
        }
    }
    if parsed.host_str().is_none() {
        return Err(OrgBillingError::InvalidBaseUrl(
            "URL must include a host".to_owned(),
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(OrgBillingError::InvalidBaseUrl(
            "URL must not contain embedded credentials".to_owned(),
        ));
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err(OrgBillingError::InvalidBaseUrl(
            "URL must not contain a query string or fragment".to_owned(),
        ));
    }
    Ok(parsed.as_str().trim_end_matches('/').to_owned())
}

/// Capability declarations for supported and unsupported providers.
pub fn provider_support_catalog() -> Vec<OrgBillingProviderSupport> {
    let mut list = vec![
        OrgBillingProviderSupport {
            provider: "openai".to_owned(),
            supported: true,
            status: "supported".to_owned(),
            reason: "OpenAI Organization Usage & Costs API (requires a separate Admin API key)."
                .to_owned(),
            api_endpoints: vec![
                "/v1/organization/usage/completions".to_owned(),
                "/v1/organization/costs".to_owned(),
            ],
        },
        OrgBillingProviderSupport {
            provider: "anthropic".to_owned(),
            supported: true,
            status: "supported".to_owned(),
            reason: "Anthropic Usage & Cost Analytics API (requires a separate Admin API key)."
                .to_owned(),
            api_endpoints: vec![
                "/v1/organizations/usage_report/messages".to_owned(),
                "/v1/organizations/cost_report".to_owned(),
            ],
        },
    ];
    for (provider, reason) in [
        (
            "deepseek",
            "DeepSeek does not expose an organization billing reconciliation API; local measured usage remains separate.",
        ),
        (
            "opencode",
            "OpenCode does not expose an organization billing reconciliation API.",
        ),
        (
            "antigravity",
            "Antigravity does not expose an organization billing reconciliation API.",
        ),
        (
            "pi",
            "Pi does not expose an organization billing reconciliation API.",
        ),
        (
            "cursor",
            "Cursor uses account dashboard billing reads rather than an organization billing reconciliation API.",
        ),
        (
            "personal",
            "Personal subscriptions do not expose an organization billing reconciliation API.",
        ),
    ] {
        list.push(OrgBillingProviderSupport {
            provider: provider.to_owned(),
            supported: false,
            status: "unsupported".to_owned(),
            reason: reason.to_owned(),
            api_endpoints: Vec::new(),
        });
    }
    list
}
