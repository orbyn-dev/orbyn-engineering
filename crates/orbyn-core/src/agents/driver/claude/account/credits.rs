//! `cedar_ember` reset credits: read available rate-limit resets and redeem one
//! with an idempotent `request_id`.

use std::collections::HashMap;
use std::path::Path;
use std::time::Duration;

use orbyn_contracts::{
    ConsumeResetCreditRequest, ConsumeResetCreditResponse, ResetCreditOption, ResetCredits,
};
use serde_json::{Value, json};
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use zeroize::Zeroizing;

use super::env::{account_config_path, effective_config_dir};
use crate::error::{CoreError, Result};

const API_BASE: &str = "https://api.anthropic.com";
const PROGRAM: &str = "cedar_ember";
const ANTHROPIC_BETA: &str = "oauth-2025-04-20";
const DEFAULT_CLI_VERSION: &str = "2.1.0";
const READ_TIMEOUT: Duration = Duration::from_secs(10);
const CLAIM_TIMEOUT: Duration = Duration::from_secs(25);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum ResetKind {
    Session,
    Weekly,
    Fable,
    Full,
}

const RESET_KIND_ORDER: [ResetKind; 4] = [
    ResetKind::Session,
    ResetKind::Weekly,
    ResetKind::Fable,
    ResetKind::Full,
];

impl ResetKind {
    fn label(self) -> &'static str {
        match self {
            Self::Session => "5-hour reset",
            Self::Weekly => "Weekly reset",
            Self::Fable => "Fable reset",
            Self::Full => "Full reset",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Session => "Refills your 5-hour limit.",
            Self::Weekly => "Refills your weekly limit.",
            Self::Fable => {
                "Refills your Fable allowance and gives back what Fable used on your weekly limit. It doesn't reset your whole week."
            }
            Self::Full => "Refills your 5-hour and weekly limits.",
        }
    }
}

struct ParsedGrant {
    id: String,
    resets_left: u32,
    ends_at: Option<String>,
    kind: ResetKind,
}

/// Validates a `grant_id` (`/^[a-z0-9_-]{1,40}$/`).
pub fn valid_grant_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 40
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// Validates a `request_id` (`/^[A-Za-z0-9_-]{1,64}$/`).
pub fn valid_request_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn classify_grant(raw: &Value) -> ResetKind {
    if raw.get("gives_back_weekly").and_then(Value::as_bool) == Some(true) {
        return ResetKind::Fable;
    }
    match raw.get("type").and_then(Value::as_str) {
        Some("session") => return ResetKind::Session,
        Some("weekly") => return ResetKind::Weekly,
        Some("full") => return ResetKind::Full,
        _ => {}
    }
    let clears = raw
        .get("clears")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let has_session = clears.iter().any(|v| v.as_str() == Some("five_hour"));
    let has_other = clears.iter().any(|v| v.as_str() != Some("five_hour"));
    if has_session && !has_other {
        ResetKind::Session
    } else if has_other && !has_session {
        ResetKind::Weekly
    } else {
        ResetKind::Full
    }
}

fn parse_future_timestamp(raw: &str, now: OffsetDateTime) -> Option<String> {
    let parsed = OffsetDateTime::parse(raw, &Rfc3339).ok()?;
    if parsed <= now {
        return None;
    }
    parsed.format(&Rfc3339).ok()
}

/// Parses the `cedar_ember` JSON block into the `ResetCredits` contract.
pub fn parse_reset_credits(block: &Value, now: OffsetDateTime) -> ResetCredits {
    if block.get("eligible").and_then(Value::as_bool) != Some(true) {
        return ResetCredits::default();
    }
    let Some(grants_raw) = block.get("grants").and_then(Value::as_array) else {
        return ResetCredits::default();
    };
    let mut live: Vec<ParsedGrant> = Vec::new();
    for raw in grants_raw {
        let Some(id) = raw
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| valid_grant_id(s))
        else {
            continue;
        };
        let Some(resets_left) = raw
            .get("resets_left")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok())
            .filter(|&n| n > 0)
        else {
            continue;
        };
        if raw.get("paused").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        if raw.get("usable_now").and_then(Value::as_bool) != Some(true) {
            continue;
        }
        let ends_at = match raw.get("ends_at") {
            None | Some(Value::Null) => None,
            Some(Value::String(ts)) => match parse_future_timestamp(ts, now) {
                Some(formatted) => Some(formatted),
                None => continue,
            },
            _ => continue,
        };
        live.push(ParsedGrant {
            id: id.to_owned(),
            resets_left,
            ends_at,
            kind: classify_grant(raw),
        });
    }

    let next_grant_id = block.get("next_grant_id").and_then(Value::as_str);
    let next = next_grant_id.and_then(|id| live.iter().find(|g| g.id == id));

    let mut by_kind: HashMap<ResetKind, Vec<&ParsedGrant>> = HashMap::new();
    for grant in &live {
        by_kind.entry(grant.kind).or_default().push(grant);
    }

    let options: Vec<ResetCreditOption> = if next.is_some() {
        RESET_KIND_ORDER
            .iter()
            .filter_map(|kind| {
                let grants = by_kind.get(kind)?;
                let target = grants.first()?;
                let available_count = grants
                    .iter()
                    .fold(0u32, |sum, g| sum.saturating_add(g.resets_left));
                Some(ResetCreditOption {
                    credit_id: target.id.clone(),
                    label: kind.label().to_owned(),
                    description: kind.description().to_owned(),
                    available_count,
                    expires_at: target.ends_at.clone(),
                })
            })
            .collect()
    } else {
        Vec::new()
    };

    let available_count = if next.is_some() {
        live.iter()
            .fold(0u32, |sum, g| sum.saturating_add(g.resets_left))
    } else {
        0
    };

    ResetCredits {
        available_count,
        next_expires_at: next.and_then(|g| g.ends_at.clone()),
        next_credit_id: next.map(|g| g.id.clone()),
        options,
    }
}

/// Maps HTTP status and Anthropic `result` string to a `ConsumeResetCreditResponse`.
pub fn map_claim_outcome(status: u16, result: Option<&str>) -> ConsumeResetCreditResponse {
    if status == 429 {
        return ConsumeResetCreditResponse {
            outcome: "rate_limited".into(),
            retryable: true,
            message: Some("Claude is rate limiting resets. Try again soon.".into()),
        };
    }
    if status == 401 || status == 403 {
        return ConsumeResetCreditResponse {
            outcome: "signed_out".into(),
            retryable: false,
            message: Some("Sign in to Claude again to redeem resets.".into()),
        };
    }
    if !(200..300).contains(&status) {
        return ConsumeResetCreditResponse {
            outcome: "request_failed".into(),
            retryable: true,
            message: Some("Claude could not redeem the reset.".into()),
        };
    }
    match result {
        Some("reset") => ConsumeResetCreditResponse {
            outcome: "reset".into(),
            retryable: false,
            message: None,
        },
        Some("not_limited") => ConsumeResetCreditResponse {
            outcome: "not_limited".into(),
            retryable: false,
            message: Some("No rate limit is active right now.".into()),
        },
        Some("already_used") => ConsumeResetCreditResponse {
            outcome: "already_used".into(),
            retryable: false,
            message: Some("This reset credit was already redeemed.".into()),
        },
        Some("ineligible") => ConsumeResetCreditResponse {
            outcome: "ineligible".into(),
            retryable: false,
            message: Some("No eligible reset credit is available.".into()),
        },
        Some("cooldown") => ConsumeResetCreditResponse {
            outcome: "cooldown".into(),
            retryable: false,
            message: Some("Claude resets are cooling down. Try again later.".into()),
        },
        Some("unavailable") => ConsumeResetCreditResponse {
            outcome: "unavailable".into(),
            retryable: true,
            message: Some(
                "Claude could not confirm the reset. If you are still limited in a moment, try again."
                    .into(),
            ),
        },
        _ => ConsumeResetCreditResponse {
            outcome: "request_failed".into(),
            retryable: true,
            message: Some("Claude could not redeem the reset.".into()),
        },
    }
}

fn read_oauth_access_token(config_dir: Option<&Path>) -> Option<Zeroizing<String>> {
    let dir = effective_config_dir(config_dir)?;
    let bytes = std::fs::read(dir.join(".credentials.json")).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    let token = value
        .get("claudeAiOauth")
        .and_then(|v| v.get("accessToken"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    Some(Zeroizing::new(token.to_owned()))
}

fn read_organization_uuid(config_dir: Option<&Path>) -> Option<String> {
    let path = account_config_path(config_dir)?;
    let bytes = std::fs::read(path).ok()?;
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    value
        .get("oauthAccount")
        .and_then(|v| v.get("organizationUuid"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| {
            !s.is_empty()
                && s.len() <= 128
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        })
        .map(str::to_owned)
}

fn user_agent(cli_version: Option<&str>) -> String {
    let version = cli_version
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .unwrap_or(DEFAULT_CLI_VERSION);
    format!("claude-cli/{version} (external, cli)")
}

/// Reads available `cedar_ember` reset credits from Anthropic's OAuth usage endpoint.
/// Gracefully returns empty `ResetCredits` when the OAuth token is unavailable (e.g.
/// macOS Keychain-only or signed out) or on transient failure.
pub async fn read_reset_credits(
    config_dir: Option<&Path>,
    cli_version: Option<&str>,
) -> Result<ResetCredits> {
    let Some(token) = read_oauth_access_token(config_dir) else {
        return Ok(ResetCredits::default());
    };
    let client = reqwest::Client::builder()
        .timeout(READ_TIMEOUT)
        .build()
        .map_err(|_| CoreError::Internal("Could not build HTTP client.".into()))?;
    let response = match client
        .get(format!("{API_BASE}/api/oauth/usage"))
        .query(&[("cedar_ember", "1"), ("skip_spend", "1")])
        .header("authorization", format!("Bearer {}", token.as_str()))
        .header("anthropic-beta", ANTHROPIC_BETA)
        .header("user-agent", user_agent(cli_version))
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => resp,
        _ => return Ok(ResetCredits::default()),
    };
    let Ok(body) = response.json::<Value>().await else {
        return Ok(ResetCredits::default());
    };
    let Some(block) = body.get("cedar_ember") else {
        return Ok(ResetCredits::default());
    };
    Ok(parse_reset_credits(block, OffsetDateTime::now_utc()))
}

/// Redeems one `cedar_ember` reset credit using `req.request_id` as idempotency key.
pub async fn consume_reset_credit(
    config_dir: Option<&Path>,
    cli_version: Option<&str>,
    req: &ConsumeResetCreditRequest,
) -> Result<ConsumeResetCreditResponse> {
    if !valid_grant_id(&req.credit_id) || !valid_request_id(&req.request_id) {
        return Err(CoreError::Invalid(
            "Claude returned a malformed reset credit.".into(),
        ));
    }
    let Some(token) = read_oauth_access_token(config_dir) else {
        return Ok(map_claim_outcome(401, None));
    };
    let Some(org_uuid) = read_organization_uuid(config_dir) else {
        return Ok(map_claim_outcome(401, None));
    };
    let client = reqwest::Client::builder()
        .timeout(CLAIM_TIMEOUT)
        .build()
        .map_err(|_| CoreError::Internal("Could not build HTTP client.".into()))?;
    let url = format!("{API_BASE}/api/organizations/{org_uuid}/reset_rate_limits");
    let response = match client
        .post(&url)
        .header("authorization", format!("Bearer {}", token.as_str()))
        .header("anthropic-beta", ANTHROPIC_BETA)
        .header("user-agent", user_agent(cli_version))
        .json(&json!({
            "program": PROGRAM,
            "grant_id": req.credit_id,
            "request_id": req.request_id,
        }))
        .send()
        .await
    {
        Ok(resp) => resp,
        Err(_) => return Ok(map_claim_outcome(502, None)),
    };
    let status = response.status().as_u16();
    if !(200..300).contains(&status) {
        return Ok(map_claim_outcome(status, None));
    }
    let result = response
        .json::<Value>()
        .await
        .ok()
        .and_then(|v| v.get("result").and_then(Value::as_str).map(str::to_owned));
    Ok(map_claim_outcome(status, result.as_deref()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_grant_and_request_ids() {
        assert!(valid_grant_id("grant_abc-123"));
        assert!(!valid_grant_id(""));
        assert!(!valid_grant_id("UPPER"));
        assert!(!valid_grant_id(&"a".repeat(41)));
        assert!(!valid_grant_id("bad/id"));

        assert!(valid_request_id("Req_123-abc"));
        assert!(!valid_request_id(""));
        assert!(!valid_request_id(&"x".repeat(65)));
        assert!(!valid_request_id("has space"));
    }

    #[test]
    fn groups_and_filters_grants_by_kind_paused_usable_and_expiry() {
        let now = OffsetDateTime::parse("2026-06-01T12:00:00Z", &Rfc3339).unwrap();
        let block = json!({
            "eligible": true,
            "next_grant_id": "g_session",
            "grants": [
                {
                    "id": "g_paused",
                    "resets_left": 2,
                    "paused": true,
                    "usable_now": true,
                    "type": "session"
                },
                {
                    "id": "g_not_usable",
                    "resets_left": 2,
                    "paused": false,
                    "usable_now": false,
                    "type": "weekly"
                },
                {
                    "id": "g_expired",
                    "resets_left": 1,
                    "paused": false,
                    "usable_now": true,
                    "ends_at": "2026-06-01T11:59:59Z",
                    "type": "full"
                },
                {
                    "id": "g_fable",
                    "resets_left": 1,
                    "usable_now": true,
                    "gives_back_weekly": true,
                    "ends_at": "2026-06-10T00:00:00Z"
                },
                {
                    "id": "g_session",
                    "resets_left": 2,
                    "usable_now": true,
                    "clears": ["five_hour"],
                    "ends_at": "2026-06-05T00:00:00Z"
                },
                {
                    "id": "g_weekly",
                    "resets_left": 1,
                    "usable_now": true,
                    "clears": ["seven_day"]
                },
                {
                    "id": "g_full",
                    "resets_left": 1,
                    "usable_now": true,
                    "clears": ["five_hour", "seven_day"]
                }
            ]
        });

        let parsed = parse_reset_credits(&block, now);
        assert_eq!(parsed.available_count, 5);
        assert_eq!(parsed.next_credit_id.as_deref(), Some("g_session"));
        assert_eq!(
            parsed.next_expires_at.as_deref(),
            Some("2026-06-05T00:00:00Z")
        );
        let ids: Vec<&str> = parsed
            .options
            .iter()
            .map(|o| o.credit_id.as_str())
            .collect();
        assert_eq!(ids, vec!["g_session", "g_weekly", "g_fable", "g_full"]);
        assert_eq!(parsed.options[0].label, "5-hour reset");
        assert_eq!(parsed.options[1].label, "Weekly reset");
        assert_eq!(parsed.options[2].label, "Fable reset");
        assert_eq!(parsed.options[3].label, "Full reset");
    }

    #[test]
    fn maps_claim_outcomes_cleanly() {
        assert_eq!(map_claim_outcome(200, Some("reset")).outcome, "reset");
        assert!(!map_claim_outcome(200, Some("reset")).retryable);

        assert_eq!(
            map_claim_outcome(200, Some("not_limited")).outcome,
            "not_limited"
        );
        assert_eq!(
            map_claim_outcome(200, Some("already_used")).outcome,
            "already_used"
        );
        assert_eq!(
            map_claim_outcome(200, Some("ineligible")).outcome,
            "ineligible"
        );
        assert_eq!(map_claim_outcome(200, Some("cooldown")).outcome, "cooldown");
        assert!(!map_claim_outcome(200, Some("cooldown")).retryable);

        let unavailable = map_claim_outcome(200, Some("unavailable"));
        assert_eq!(unavailable.outcome, "unavailable");
        assert!(unavailable.retryable);

        let rate_limited = map_claim_outcome(429, None);
        assert_eq!(rate_limited.outcome, "rate_limited");
        assert!(rate_limited.retryable);

        assert_eq!(map_claim_outcome(401, None).outcome, "signed_out");
        assert_eq!(map_claim_outcome(403, None).outcome, "signed_out");
        assert!(!map_claim_outcome(401, None).retryable);

        let server_err = map_claim_outcome(500, None);
        assert_eq!(server_err.outcome, "request_failed");
        assert!(server_err.retryable);
    }

    #[test]
    fn exhausted_next_grant_is_excluded_from_next_credit_id() {
        let now = OffsetDateTime::parse("2026-06-01T12:00:00Z", &Rfc3339).unwrap();
        let block = json!({
            "eligible": true,
            "next_grant_id": "g_exhausted",
            "grants": [
                {
                    "id": "g_exhausted",
                    "resets_left": 0,
                    "paused": false,
                    "usable_now": true,
                    "ends_at": "2026-06-05T00:00:00Z",
                    "type": "session"
                }
            ]
        });
        let parsed = parse_reset_credits(&block, now);
        assert_eq!(parsed.available_count, 0);
        assert_eq!(parsed.next_credit_id, None);
        assert_eq!(parsed.next_expires_at, None);
        assert!(parsed.options.is_empty());
    }
}
