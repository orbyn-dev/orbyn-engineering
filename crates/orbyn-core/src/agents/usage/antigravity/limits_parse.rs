//! JSON output parser for `agy usage --json`.

use orbyn_contracts::{EngineLimits, LimitWindow};
use serde::Deserialize;
use serde_json::Value;

use super::limits::FAILED_MESSAGE;
use crate::error::{CoreError, Result};
use crate::util::now;

#[derive(Deserialize)]
struct UsageOutput {
    status: String,
    command: UsageCommand,
}

#[derive(Deserialize)]
struct UsageCommand {
    name: String,
    data: UsageData,
}

#[derive(Deserialize)]
struct UsageData {
    groups: Vec<UsageGroup>,
}

#[derive(Deserialize)]
struct UsageGroup {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    buckets: Vec<UsageBucket>,
}

#[derive(Deserialize)]
struct UsageBucket {
    id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    window: Option<String>,
    #[serde(default)]
    remaining_fraction: Option<f64>,
    #[serde(default)]
    reset_time: Option<String>,
}

pub(crate) fn parse_usage_output(engine_id: &str, stdout: &str) -> Result<EngineLimits> {
    let raw_json: Value = serde_json::from_str(stdout.trim())
        .map_err(|_| CoreError::EngineUnavailable(FAILED_MESSAGE.into()))?;
    let parsed: UsageOutput = serde_json::from_value(raw_json.clone())
        .map_err(|_| CoreError::EngineUnavailable(FAILED_MESSAGE.into()))?;
    if parsed.status != "SUCCESS" || parsed.command.name != "usage" {
        return Err(CoreError::EngineUnavailable(FAILED_MESSAGE.into()));
    }

    let mut windows = Vec::new();
    for group in parsed.command.data.groups {
        let group_name = group.name.as_deref().map(normalize_group_name);
        for bucket in group.buckets {
            let Some(fraction) = bucket.remaining_fraction.filter(|f| f.is_finite()) else {
                continue;
            };
            let family = group_name
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    if bucket.id.starts_with("gemini-") {
                        "Gemini"
                    } else if bucket.id.starts_with("3p-") {
                        "Claude and GPT"
                    } else {
                        "Antigravity"
                    }
                });
            let (kind, default_label, window_minutes) = match bucket.window.as_deref() {
                Some("5h") => (Some("session"), Some("Session"), Some(300)),
                Some("weekly") => (Some("weekly"), Some("Weekly"), Some(10_080)),
                _ => (None, None, None),
            };
            let label = match (kind, default_label) {
                (Some(_), Some(lbl)) if family.eq_ignore_ascii_case("gemini") => lbl.to_owned(),
                (Some(kw), _) => format!("{family} {kw}"),
                (None, _) => format!(
                    "{family} {}",
                    bucket
                        .name
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("quota")
                ),
            };
            let window_kind = match window_minutes {
                Some(300) => Some("session".to_owned()),
                Some(10_080) => Some("weekly".to_owned()),
                _ => Some("other".to_owned()),
            };
            windows.push(LimitWindow {
                id: bucket.id,
                label,
                used_percent: ((1.0 - fraction) * 100.0).clamp(0.0, 100.0),
                window_minutes,
                resets_at: bucket.reset_time.as_deref().and_then(parse_positive_reset),
                kind: window_kind,
                model_ids: None,
                provider_ids: None,
            });
        }
    }
    if windows.is_empty() {
        return Err(CoreError::EngineUnavailable(
            "Antigravity did not return usable quota information.".into(),
        ));
    }
    windows.sort_by(|a, b| {
        let fam = |w: &LimitWindow| {
            if w.id.starts_with("gemini-") {
                0u8
            } else if w.id.starts_with("3p-") {
                1
            } else {
                2
            }
        };
        (fam(a), a.window_minutes.unwrap_or(u64::MAX))
            .cmp(&(fam(b), b.window_minutes.unwrap_or(u64::MAX)))
            .then_with(|| a.id.cmp(&b.id))
    });

    Ok(EngineLimits {
        engine: engine_id.to_owned(),
        checked_at: now(),
        limits: raw_json,
        windows,
        plan: None,
        billed_cents: None,
        credential_fingerprint: None,
        zero_spend_cap: None,
        retained_last_good: None,
    })
}

fn normalize_group_name(raw: &str) -> String {
    let trimmed = raw.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "gemini models" => "Gemini".to_owned(),
        "claude and gpt models" => "Claude and GPT".to_owned(),
        _ => trimmed.to_owned(),
    }
}

fn parse_positive_reset(raw: &str) -> Option<String> {
    let dt =
        time::OffsetDateTime::parse(raw.trim(), &time::format_description::well_known::Rfc3339)
            .ok()?;
    (dt.unix_timestamp_nanos() > 0)
        .then(|| {
            dt.format(&time::format_description::well_known::Rfc3339)
                .ok()
        })
        .flatten()
}
