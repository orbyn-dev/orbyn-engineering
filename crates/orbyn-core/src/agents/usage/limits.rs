//! Subscription snapshots have no validated current account/workspace cache key.
//! Read afresh, and fence responses that an explicit usage refresh has superseded.
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use orbyn_contracts::{EngineLimits, LimitWindow, LimitsOverview, LimitsUnavailable, PooledWindow};
use serde_json::Value;

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::util::swr::Notify;
use crate::util::{now, parse_time};

#[derive(Default)]
pub(super) struct LimitsReads {
    generation: Arc<AtomicU64>,
    notify: OnceLock<Notify>,
    pub(super) antigravity: super::antigravity::AntigravityLimitsCache,
}

impl LimitsReads {
    fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    /// Fences reads in flight across an explicit usage refresh (`POST /api/usage/refresh`),
    /// the only caller. Overlapping reads do not fence one another, and an engine
    /// configuration change does not fence either.
    pub(super) fn forget(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.antigravity.forget();
        if let Some(notify) = self.notify.get() {
            notify("limits");
        }
    }

    pub(super) fn set_notify(&self, notify: Notify) {
        let _ = self.notify.set(notify);
    }
}

impl Core {
    /// Reads the engine's current subscription report without keeping a fallback.
    /// Neither its signed-in boolean nor its plan proves the account/workspace.
    /// `force` is a person's refresh: it asks the driver again and skips nothing else.
    /// There is no kept report to skip, and the fences below hold either way, so a
    /// refresh can never answer with another account's figures.
    pub async fn engine_limits(&self, id: &str, force: bool) -> Result<EngineLimits> {
        // Observe invalidation before lookup can resolve an older configuration.
        let epoch = self.engines.change_epoch();
        let generation = self.usage.limits.generation();
        let driver = self.engines.driver(id)?;
        let family = driver.family();
        let report = driver.limits().await;
        if generation != self.usage.limits.generation() || epoch != self.engines.change_epoch() {
            return Err(CoreError::EngineUnavailable(
                "The engine's limits changed while they were being read. Read them again.".into(),
            ));
        }
        if family == "antigravity" && matches!(report, Ok(None)) {
            let probe = driver.probe().await;
            return self
                .usage
                .limits
                .antigravity
                .read(
                    id,
                    probe.path,
                    &self.config.data_dir,
                    generation,
                    epoch,
                    force,
                    || self.usage.limits.generation(),
                    || self.engines.change_epoch(),
                )
                .await;
        }
        let report = report?.ok_or_else(|| {
            CoreError::Unsupported("This engine does not report its limits.".into())
        })?;
        Ok(EngineLimits {
            engine: id.to_owned(),
            checked_at: now(),
            windows: limit_windows(&report),
            plan: report
                .get("planType")
                .and_then(Value::as_str)
                .map(str::to_owned),
            billed_cents: report
                .get("billed_cents")
                .or_else(|| report.get("billedCents"))
                .and_then(Value::as_i64),
            limits: report,
        })
    }

    /// No supported driver can validate an account/workspace without asking its CLI.
    /// No-I/O callers therefore see not reported, rather than another account's limits.
    pub fn cached_limits(&self, _id: &str) -> Option<EngineLimits> {
        None
    }

    /// The overview never starts or awaits Claude, including its status probe.
    /// An explicit engine/thread limits read can still ask that driver.
    /// `force` is forwarded to each engine read unchanged: a person's refresh is not a
    /// reason to start a family the overview must never start.
    pub async fn limits_overview(&self, force: bool) -> Result<LimitsOverview> {
        let mut engines = Vec::new();
        let mut unavailable = Vec::new();
        let mut installed = self.engines.limits_engine_ids().await?;
        let antigravity_allowed = self
            .config
            .engines
            .known_engine_ids
            .as_ref()
            .is_none_or(|ids| ids.iter().any(|id| id == "antigravity"));
        if !installed.iter().any(|id| id == "antigravity")
            && antigravity_allowed
            && super::antigravity::has_managed_runtime(&self.config.data_dir)
        {
            installed.push("antigravity".to_owned());
        }
        let reads = installed.iter().map(|id| self.engine_limits(id, force));
        for (id, read) in installed
            .iter()
            .zip(futures_util::future::join_all(reads).await)
        {
            match read {
                Ok(limits) => engines.push(limits),
                Err(CoreError::Unsupported(_)) => {}
                Err(error) => unavailable.push(LimitsUnavailable {
                    engine: id.clone(),
                    reason: error.public_message(),
                }),
            }
        }
        Ok(LimitsOverview {
            pooled: pool_windows(&engines),
            engines,
            unavailable,
        })
    }
}

/// Claude's driver supplies sanitized windows; Codex supplies `rateLimitsByLimitId`
/// (multi-bucket map) or a single `rateLimits` block with reset times as Unix seconds.
pub(super) fn limit_windows(report: &Value) -> Vec<LimitWindow> {
    if let Some(windows) = report.get("windows") {
        return serde_json::from_value(windows.clone()).unwrap_or_default();
    }
    if let Some(by_id) = report
        .get("rateLimitsByLimitId")
        .and_then(Value::as_object)
        .filter(|map| !map.is_empty())
    {
        let mut windows = Vec::new();
        if let Some(codex) = by_id.get("codex") {
            windows.extend(snapshot_windows(codex, None));
        }
        let mut others: Vec<(&String, &Value)> = by_id
            .iter()
            .filter(|(id, _)| id.as_str() != "codex")
            .collect();
        others.sort_by_key(|(id, _)| *id);
        for (limit_id, snapshot) in others {
            let name = bucket_label(limit_id, snapshot);
            windows.extend(snapshot_windows(snapshot, Some((limit_id, &name))));
        }
        return windows;
    }
    let Some(limits) = report.get("rateLimits") else {
        return Vec::new();
    };
    snapshot_windows(limits, None)
}

fn snapshot_windows(snapshot: &Value, prefix: Option<(&str, &str)>) -> Vec<LimitWindow> {
    let mut windows = Vec::new();
    for slot in ["primary", "secondary"] {
        let Some(window) = snapshot.get(slot) else {
            continue;
        };
        let Some(used_percent) = window.get("usedPercent").and_then(Value::as_f64) else {
            continue;
        };
        let minutes = window.get("windowDurationMins").and_then(Value::as_u64);
        let slot_label = window_label(minutes);
        let (id, label) = match prefix {
            Some((bucket_id, bucket_name)) => (
                format!("{bucket_id}:{slot}"),
                format!("{bucket_name} · {slot_label}"),
            ),
            None => (slot.to_owned(), slot_label),
        };
        windows.push(LimitWindow {
            id,
            label,
            used_percent,
            window_minutes: minutes,
            resets_at: window
                .get("resetsAt")
                .and_then(Value::as_i64)
                .and_then(rfc3339),
        });
    }
    if let Some(individual) = snapshot.get("individualLimit")
        && let Some(remaining) = individual.get("remainingPercent").and_then(Value::as_f64)
    {
        let (id, label) = match prefix {
            Some((bucket_id, bucket_name)) => (
                format!("{bucket_id}:individual"),
                format!("{bucket_name} · Monthly credit limit"),
            ),
            None => ("individual".to_owned(), "Monthly credit limit".to_owned()),
        };
        windows.push(LimitWindow {
            id,
            label,
            used_percent: (100.0 - remaining).clamp(0.0, 100.0),
            window_minutes: None,
            resets_at: individual
                .get("resetsAt")
                .and_then(Value::as_i64)
                .and_then(rfc3339),
        });
    }
    windows
}

fn bucket_label(limit_id: &str, snapshot: &Value) -> String {
    if let Some(name) = snapshot
        .get("limitName")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty())
    {
        return name.to_owned();
    }
    prettify_limit_id(limit_id)
}

fn prettify_limit_id(limit_id: &str) -> String {
    let stripped = limit_id
        .strip_prefix("codex_")
        .or_else(|| limit_id.strip_prefix("codex-"))
        .filter(|rest| !rest.is_empty())
        .unwrap_or(limit_id);
    let spaced = stripped.replace('_', " ");
    let mut words = Vec::new();
    for segment in spaced.split_whitespace() {
        let parts: Vec<&str> = segment.split('-').filter(|p| !p.is_empty()).collect();
        let mut i = 0;
        while i < parts.len() {
            if parts[i].eq_ignore_ascii_case("gpt")
                && let Some(next) = parts.get(i + 1)
                && next.starts_with(|c: char| c.is_ascii_digit())
            {
                words.push(format!("GPT-{next}"));
                i += 2;
                continue;
            }
            words.push(title_word(parts[i]));
            i += 1;
        }
    }
    if words.is_empty() {
        limit_id.to_owned()
    } else {
        words.join(" ")
    }
}

fn title_word(word: &str) -> String {
    if word.eq_ignore_ascii_case("gpt") {
        return "GPT".to_owned();
    }
    let mut chars = word.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out = first.to_uppercase().to_string();
    out.push_str(chars.as_str());
    out
}

fn rfc3339(unix: i64) -> Option<String> {
    let at = time::OffsetDateTime::from_unix_timestamp(unix).ok()?;
    at.format(&time::format_description::well_known::Rfc3339)
        .ok()
}

fn window_label(minutes: Option<u64>) -> String {
    match minutes {
        Some(minutes) if minutes % 1440 == 0 && minutes >= 1440 => {
            format!("{} days", minutes / 1440)
        }
        Some(minutes) if minutes % 60 == 0 && minutes >= 60 => format!("{} hours", minutes / 60),
        Some(minutes) => format!("{minutes} minutes"),
        None => "Window".to_owned(),
    }
}

fn is_excluded_from_pool(window: &LimitWindow) -> bool {
    let is_split_bucket = (!window.id.starts_with("model:") && window.id.contains(':'))
        || window.id.ends_with(":primary")
        || window.id.ends_with(":secondary")
        || window.id.ends_with(":individual");
    let is_individual = window.id == "individual" && window.window_minutes.is_none();
    is_split_bucket || is_individual
}

pub(super) fn pool_windows(engines: &[EngineLimits]) -> Vec<PooledWindow> {
    let mut pooled: Vec<PooledWindow> = Vec::new();
    for engine in engines {
        for window in &engine.windows {
            if is_excluded_from_pool(window) {
                continue;
            }
            let slot = pooled.iter().position(|known| {
                window.window_minutes.is_some() && known.window_minutes == window.window_minutes
            });
            let slot = slot.unwrap_or_else(|| {
                pooled.push(PooledWindow {
                    label: window.label.clone(),
                    window_minutes: window.window_minutes,
                    used_percent: 0.0,
                    resets_at: None,
                    engines: Vec::new(),
                });
                pooled.len() - 1
            });
            let entry = &mut pooled[slot];
            entry.used_percent = entry.used_percent.max(window.used_percent);
            if !entry.engines.contains(&engine.engine) {
                entry.engines.push(engine.engine.clone());
            }
            entry.resets_at = match (entry.resets_at.take(), &window.resets_at) {
                (Some(known), Some(new)) => Some(if parse_time(new) < parse_time(&known) {
                    new.clone()
                } else {
                    known
                }),
                (known, new) => known.or_else(|| new.clone()),
            };
        }
    }
    pooled.sort_by_key(|window| window.window_minutes);
    pooled
}
