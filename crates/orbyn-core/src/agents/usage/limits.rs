//! Subscription snapshots and unified limits across all metered providers.
//! Read afresh, fence responses that an explicit usage refresh has superseded,
//! and retain last-good readings only when the live credential fingerprint matches.
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use orbyn_contracts::{EngineLimits, LimitWindow, LimitsOverview, LimitsUnavailable, PooledWindow};
use serde_json::Value;

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::util::swr::Notify;
use crate::util::{now, parse_time};

#[derive(Clone)]
struct RetainedLimits {
    limits: EngineLimits,
    fingerprint: String,
    generation: u64,
    epoch: u64,
}

#[derive(Default)]
pub(super) struct LimitsReads {
    generation: Arc<AtomicU64>,
    notify: OnceLock<Notify>,
    pub(super) antigravity: super::antigravity::AntigravityLimitsCache,
    last_good: Mutex<HashMap<String, RetainedLimits>>,
}

impl LimitsReads {
    fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    fn last_good_lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, RetainedLimits>> {
        self.last_good
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Fences reads in flight across an explicit usage refresh (`POST /api/usage/refresh`),
    /// or reset-credit redemption, clearing retained readings as well.
    pub(super) fn forget(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.antigravity.forget();
        self.last_good_lock().clear();
        if let Some(notify) = self.notify.get() {
            notify("limits");
        }
    }

    pub(super) fn set_notify(&self, notify: Notify) {
        let _ = self.notify.set(notify);
    }
}

impl Core {
    /// Reads the engine's current subscription report, retaining a prior good reading only on
    /// transient `EngineUnavailable` when `!force` and the live credential fingerprint matches.
    pub async fn engine_limits(&self, id: &str, force: bool) -> Result<EngineLimits> {
        // Observe invalidation before lookup can resolve an older configuration.
        let epoch = self.engines.change_epoch();
        let generation = self.usage.limits.generation();
        let driver = self.engines.driver(id)?;
        let family = driver.family();
        let (cursor_auth_dir, instance_config_dir) =
            self.engines.limit_fingerprint_paths(id, &family);
        let report = driver.limits().await;
        if generation != self.usage.limits.generation() || epoch != self.engines.change_epoch() {
            return Err(CoreError::EngineUnavailable(
                "The engine's limits changed while they were being read. Read them again.".into(),
            ));
        }
        let result = if family == "antigravity" && matches!(report, Ok(None)) {
            let probe = driver.probe().await;
            self.usage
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
                .await
        } else {
            match report {
                Ok(Some(report)) => {
                    let windows = limit_windows(&report);
                    let credential_fingerprint = super::fingerprint::resolve_engine_fingerprint(
                        &family,
                        id,
                        Some(&report),
                        &self.config.data_dir,
                        None,
                        cursor_auth_dir.as_deref(),
                        instance_config_dir.as_deref(),
                    );
                    let zero_spend_cap = report
                        .get("zero_spend_cap")
                        .or_else(|| report.get("zeroSpendCap"))
                        .and_then(Value::as_bool);
                    Ok(EngineLimits {
                        engine: id.to_owned(),
                        checked_at: now(),
                        windows,
                        plan: report
                            .get("planType")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        billed_cents: report
                            .get("billed_cents")
                            .or_else(|| report.get("billedCents"))
                            .and_then(Value::as_i64),
                        credential_fingerprint,
                        zero_spend_cap,
                        retained_last_good: None,
                        limits: report,
                    })
                }
                Ok(None) => Err(CoreError::Unsupported(
                    "This engine does not report its limits.".into(),
                )),
                Err(err) => Err(err),
            }
        };

        match result {
            Ok(limits) => {
                let mut cache = self.usage.limits.last_good_lock();
                if let Some(fp) = limits.credential_fingerprint.as_ref()
                    && !limits.windows.is_empty()
                    && generation == self.usage.limits.generation()
                    && epoch == self.engines.change_epoch()
                {
                    cache.insert(
                        id.to_owned(),
                        RetainedLimits {
                            limits: limits.clone(),
                            fingerprint: fp.clone(),
                            generation,
                            epoch,
                        },
                    );
                } else {
                    cache.remove(id);
                }
                Ok(limits)
            }
            Err(err @ CoreError::EngineUnavailable(_)) if !force => {
                let live_fp = super::fingerprint::resolve_engine_fingerprint(
                    &family,
                    id,
                    None,
                    &self.config.data_dir,
                    None,
                    cursor_auth_dir.as_deref(),
                    instance_config_dir.as_deref(),
                );
                let mut cache = self.usage.limits.last_good_lock();
                if let Some(live_fp) = live_fp
                    && let Some(retained) = cache.get(id)
                    && retained.fingerprint == live_fp
                    && retained.generation == generation
                    && retained.epoch == epoch
                    && generation == self.usage.limits.generation()
                    && epoch == self.engines.change_epoch()
                {
                    let mut out = retained.limits.clone();
                    out.retained_last_good = Some(true);
                    return Ok(out);
                }
                cache.remove(id);
                Err(err)
            }
            Err(err) => {
                self.usage.limits.last_good_lock().remove(id);
                Err(err)
            }
        }
    }

    /// No supported driver can validate an account/workspace without asking its CLI.
    /// No-I/O callers therefore see not reported, rather than another account's limits.
    pub fn cached_limits(&self, _id: &str) -> Option<EngineLimits> {
        None
    }

    /// Reads limits across all installed metered providers (including Claude and its instances).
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
        let kind = match minutes {
            Some(m) if m >= 43_200 => Some("monthly".to_owned()),
            Some(m) if m >= 10_080 => Some("weekly".to_owned()),
            _ => Some("session".to_owned()),
        };
        windows.push(LimitWindow {
            id,
            label,
            used_percent: used_percent.clamp(0.0, 100.0),
            window_minutes: minutes,
            resets_at: window
                .get("resetsAt")
                .and_then(Value::as_i64)
                .and_then(rfc3339),
            kind,
            model_ids: None,
            provider_ids: None,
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
            kind: Some("monthly".to_owned()),
            model_ids: None,
            provider_ids: None,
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

fn account_key(engine: &EngineLimits) -> String {
    match engine
        .credential_fingerprint
        .as_deref()
        .map(str::trim)
        .filter(|fp| !fp.is_empty())
    {
        Some(fp) => format!("fp:{fp}"),
        None => format!("engine:{}", engine.engine),
    }
}

fn checked_timestamp(engine: &EngineLimits) -> Option<i64> {
    let text = engine.checked_at.trim();
    (!text.is_empty()).then(|| parse_time(text)).flatten()
}

fn pick_freshest_engines(engines: &[EngineLimits]) -> Vec<(usize, String)> {
    let mut best: HashMap<String, (usize, Option<i64>)> = HashMap::new();
    for (idx, engine) in engines.iter().enumerate() {
        let key = account_key(engine);
        let ts = checked_timestamp(engine);
        match best.get(&key) {
            Some(&(_, prev_ts)) if ts <= prev_ts && !(ts.is_some() && prev_ts.is_none()) => {}
            _ => {
                best.insert(key, (idx, ts));
            }
        }
    }
    let mut selected: Vec<(usize, String)> =
        best.into_iter().map(|(key, (idx, _))| (idx, key)).collect();
    selected.sort_by_key(|(idx, _)| *idx);
    selected
}

pub(super) fn pool_windows(engines: &[EngineLimits]) -> Vec<PooledWindow> {
    let freshest = pick_freshest_engines(engines);
    let mut pooled: Vec<PooledWindow> = Vec::new();
    let mut accounts_per_slot: Vec<HashSet<String>> = Vec::new();
    for (idx, key) in freshest {
        let engine = &engines[idx];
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
                    account_count: None,
                });
                accounts_per_slot.push(HashSet::new());
                pooled.len() - 1
            });
            let entry = &mut pooled[slot];
            entry.used_percent = entry.used_percent.max(window.used_percent);
            if !entry.engines.contains(&engine.engine) {
                entry.engines.push(engine.engine.clone());
            }
            accounts_per_slot[slot].insert(key.clone());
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
    for (slot, entry) in pooled.iter_mut().enumerate() {
        if let Some(mins) = entry.window_minutes {
            let mut contributing = Vec::new();
            for engine in engines {
                if engine
                    .windows
                    .iter()
                    .any(|w| !is_excluded_from_pool(w) && w.window_minutes == Some(mins))
                    && !contributing.contains(&engine.engine)
                {
                    contributing.push(engine.engine.clone());
                }
            }
            entry.engines = contributing;
        }
        entry.account_count = Some(accounts_per_slot[slot].len() as u32);
    }
    pooled.sort_by_key(|window| window.window_minutes);
    pooled
}
