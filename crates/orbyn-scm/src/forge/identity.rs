//! Repository-scoped forge identity parsing and deterministic precedence resolution.

use std::path::Path;

use orbyn_contracts::{
    ForgeIdentityRule, ForgeIdentityScope, ForgeIdentityStatus, ForgeProvider,
    ResolvedForgeIdentity,
};
use orbyn_util::error::{CoreError, Result};
use orbyn_util::util::sha256_hex;
use reqwest::Url;

use super::{Forge, forge_of};
use crate::git::{git, text};

/// Normalized remote metadata derived from a repository's `origin` URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedRemoteOrigin {
    pub provider: ForgeProvider,
    pub host: String,
    pub repository: String,
    pub origin_id: String,
    pub transport_supported: bool,
}

/// Inputs to [`resolve_forge_identity`]. Pure and side-effect free so tests can inject
/// synthetic rules and observed accounts without mutating global CLI auth.
pub struct ResolveForgeIdentityInput<'a> {
    pub provider: ForgeProvider,
    pub host: &'a str,
    pub repository: &'a str,
    pub current_origin_id: Option<&'a str>,
    pub transport_supported: bool,
    pub rules: &'a [ForgeIdentityRule],
    pub available_accounts: &'a [String],
    /// True when the forge CLI also reported failed/expired/revoked logins on this host.
    pub has_unavailable_accounts: bool,
}

pub fn forge_to_provider(forge: Forge) -> Result<ForgeProvider> {
    match forge {
        Forge::GitHub => Ok(ForgeProvider::Github),
        Forge::GitLab => Ok(ForgeProvider::Gitlab),
        Forge::Azure => Ok(ForgeProvider::AzureDevops),
        Forge::Forgejo => Ok(ForgeProvider::Forgejo),
        Forge::Bitbucket => Err(CoreError::Unsupported(
            "Bitbucket does not support scoped forge identities.".into(),
        )),
    }
}

pub fn provider_to_forge(provider: ForgeProvider) -> Forge {
    match provider {
        ForgeProvider::Github => Forge::GitHub,
        ForgeProvider::Gitlab => Forge::GitLab,
        ForgeProvider::AzureDevops => Forge::Azure,
        ForgeProvider::Forgejo => Forge::Forgejo,
    }
}

fn strip_git_suffix_ci(value: &str) -> &str {
    if value.len() >= 4 && value[value.len() - 4..].eq_ignore_ascii_case(".git") {
        &value[..value.len() - 4]
    } else {
        value
    }
}

/// Inspects the `origin` remote of `cwd` and returns normalized provider/host/repository metadata.
pub async fn inspect_origin(cwd: &Path) -> Result<ParsedRemoteOrigin> {
    let raw = match git(cwd, &["remote", "get-url", "origin"]).await {
        Ok(raw) => raw,
        Err(err) => {
            if let Ok(remotes) = git(cwd, &["remote"]).await
                && !text(&remotes).lines().any(|name| name.trim() == "origin")
            {
                return Err(CoreError::Unsupported(
                    "This repository has no origin remote.".into(),
                ));
            }
            return Err(err);
        }
    };
    let remote = text(&raw);
    if remote.is_empty() || remote.chars().any(char::is_control) {
        return Err(CoreError::Invalid(
            "Check this repository's origin URL.".into(),
        ));
    }
    let forge = forge_of(cwd).await?;
    let provider = forge_to_provider(forge)?;
    Ok(parse_remote_origin(&remote, provider))
}

/// Parses an origin URL into normalized host, `owner/repo`, `origin_id`, and transport support.
pub fn parse_remote_origin(remote: &str, provider: ForgeProvider) -> ParsedRemoteOrigin {
    let trimmed = remote.trim();
    let origin_id = sha256_hex(trimmed.as_bytes());
    let fallback = || ParsedRemoteOrigin {
        provider,
        host: super::remote_host(trimmed),
        repository: String::new(),
        origin_id: origin_id.clone(),
        transport_supported: false,
    };

    if trimmed.is_empty()
        || trimmed.contains(['\\', '?', '#', '%'])
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return fallback();
    }

    let normalized = if trimmed.contains("://") {
        trimmed.to_owned()
    } else if let Some((left, right)) = trimmed.split_once(':') {
        if left.is_empty()
            || left.contains('/')
            || right.is_empty()
            || right.starts_with('/')
            || left.len() == 1
        {
            return fallback();
        }
        format!("ssh://{left}/{right}")
    } else {
        return fallback();
    };

    let Ok(url) = Url::parse(&normalized) else {
        return fallback();
    };
    let Some(raw_host) = url.host_str().filter(|h| !h.is_empty()) else {
        return fallback();
    };
    let transport_supported = matches!(url.scheme(), "https" | "ssh")
        && url.password().is_none()
        && !(url.scheme() == "https" && !url.username().is_empty());

    let host = raw_host.trim_end_matches('.').to_ascii_lowercase();
    let path = url.path().trim_matches('/');
    let path = strip_git_suffix_ci(path);
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() < 2
        || parts.iter().any(|part| {
            part.is_empty()
                || matches!(*part, "." | "..")
                || !part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        })
    {
        return ParsedRemoteOrigin {
            provider,
            host,
            repository: String::new(),
            origin_id,
            transport_supported: false,
        };
    }

    let normalized_parts: Vec<&str> = match provider {
        ForgeProvider::AzureDevops => {
            if parts.len() >= 3 && parts[parts.len() - 2].eq_ignore_ascii_case("_git") {
                let mut filtered = Vec::with_capacity(parts.len() - 1);
                filtered.extend_from_slice(&parts[..parts.len() - 2]);
                filtered.push(parts[parts.len() - 1]);
                filtered
            } else if parts.len() == 4 && parts[0].eq_ignore_ascii_case("v3") {
                parts[1..].to_vec()
            } else {
                parts
            }
        }
        _ => parts,
    };

    let repository = normalized_parts
        .iter()
        .map(|part| part.to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join("/");

    ParsedRemoteOrigin {
        provider,
        host,
        repository,
        origin_id,
        transport_supported,
    }
}

/// Pure, deterministic precedence resolver for repository-scoped forge identities.
///
/// Precedence:
/// 1. Unsupported transport -> `UnsupportedTransport`.
/// 2. Exact `Repository` rule -> checks `origin_id` drift, then availability (fail-closed; never falls through).
/// 3. `Owner` rule -> checks availability (fail-closed; never falls through).
/// 4. `HostDefault` rule -> checks availability (fail-closed).
/// 5. No matching rule ->
///    - 0 available accounts -> `AccountUnavailable`.
///    - 1 available account, no rules on this host, and no unavailable accounts -> `Ready` (`single signed-in account`).
///    - Otherwise -> `MissingMapping`.
pub fn resolve_forge_identity(input: &ResolveForgeIdentityInput<'_>) -> ResolvedForgeIdentity {
    let host = input.host.trim().trim_end_matches('.').to_ascii_lowercase();
    let repository = input
        .repository
        .trim()
        .trim_matches('/')
        .to_ascii_lowercase();
    let owner = repository.split_once('/').map(|(owner, _)| owner);
    let origin_id = input
        .current_origin_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    let mut available_accounts: Vec<String> = Vec::new();
    for account in input.available_accounts {
        let trimmed = account.trim();
        if !trimmed.is_empty()
            && !available_accounts
                .iter()
                .any(|known| known.eq_ignore_ascii_case(trimmed))
        {
            available_accounts.push(trimmed.to_owned());
        }
    }

    let find_available = |wanted: &str| -> Option<String> {
        available_accounts
            .iter()
            .find(|account| account.eq_ignore_ascii_case(wanted))
            .cloned()
    };

    let make = |status: ForgeIdentityStatus,
                account: Option<String>,
                rule_scope: Option<ForgeIdentityScope>,
                rule_target: Option<String>,
                rule_label: &str,
                problem: Option<String>| ResolvedForgeIdentity {
        provider: input.provider,
        host: host.clone(),
        repository: repository.clone(),
        account,
        rule_scope,
        rule_target,
        rule_label: rule_label.to_owned(),
        status,
        available_accounts: available_accounts.clone(),
        problem,
        origin_id: origin_id.clone(),
    };

    if !input.transport_supported {
        return make(
            ForgeIdentityStatus::UnsupportedTransport,
            None,
            None,
            None,
            "unsupported transport",
            Some(
                "This repository's remote transport is not supported for scoped forge identities. Use an HTTPS or SSH remote without embedded credentials."
                    .into(),
            ),
        );
    }

    let host_rules: Vec<&ForgeIdentityRule> = input
        .rules
        .iter()
        .filter(|rule| rule.provider == input.provider && rule.host.eq_ignore_ascii_case(&host))
        .collect();

    let resolve_matched_rule =
        |rule: &ForgeIdentityRule, label: &str, missing_msg: String| match find_available(
            &rule.account,
        ) {
            Some(account) => make(
                ForgeIdentityStatus::Ready,
                Some(account),
                Some(rule.scope),
                Some(rule.target.clone()),
                label,
                None,
            ),
            None => make(
                ForgeIdentityStatus::AccountUnavailable,
                None,
                Some(rule.scope),
                Some(rule.target.clone()),
                label,
                Some(missing_msg),
            ),
        };

    if let Some(rule) = host_rules.iter().find(|rule| {
        rule.scope == ForgeIdentityScope::Repository
            && rule.target.eq_ignore_ascii_case(&repository)
    }) {
        if let Some(pinned_origin) = rule.origin_id.as_deref().filter(|s| !s.is_empty())
            && origin_id.as_deref() != Some(pinned_origin)
        {
            return make(
                ForgeIdentityStatus::RemoteChanged,
                None,
                Some(ForgeIdentityScope::Repository),
                Some(rule.target.clone()),
                "repository rule",
                Some(format!(
                    "This repository's origin changed after it was pinned to {}. Reconfirm the account before writing.",
                    rule.account
                )),
            );
        }
        return resolve_matched_rule(
            rule,
            "repository rule",
            format!(
                "Pinned account {} is not signed in for {host}. Sign in again or choose another account.",
                rule.account
            ),
        );
    }

    if let Some(owner) = owner
        && let Some(rule) = host_rules.iter().find(|rule| {
            rule.scope == ForgeIdentityScope::Owner && rule.target.eq_ignore_ascii_case(owner)
        })
    {
        return resolve_matched_rule(
            rule,
            "owner rule",
            format!(
                "Owner rule account {} is not signed in for {host}. Sign in again or update the rule.",
                rule.account
            ),
        );
    }

    if let Some(rule) = host_rules.iter().find(|rule| {
        rule.scope == ForgeIdentityScope::HostDefault
            && (rule.target == "*" || rule.target.eq_ignore_ascii_case(&host))
    }) {
        return resolve_matched_rule(
            rule,
            "host default",
            format!(
                "Host default account {} is not signed in for {host}. Sign in again or update the rule.",
                rule.account
            ),
        );
    }

    if available_accounts.is_empty() {
        return make(
            ForgeIdentityStatus::AccountUnavailable,
            None,
            None,
            None,
            "no signed-in account",
            Some(format!(
                "No signed-in account is available for {host}. Sign in with the forge CLI first."
            )),
        );
    }

    if available_accounts.len() == 1 && host_rules.is_empty() && !input.has_unavailable_accounts {
        return make(
            ForgeIdentityStatus::Ready,
            Some(available_accounts[0].clone()),
            None,
            None,
            "single signed-in account",
            None,
        );
    }

    make(
        ForgeIdentityStatus::MissingMapping,
        None,
        None,
        None,
        "unmapped",
        Some(format!(
            "Choose which {host} account should be used for {repository} before writing."
        )),
    )
}
