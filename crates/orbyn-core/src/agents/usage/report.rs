use std::collections::{BTreeMap, BTreeSet, HashSet};

use orbyn_contracts::{ServerSettings, UsageContribution, UsageReport};

use super::pricing::{self, split_total};
use super::requests::ledger_entry;
use super::summarize::{
    DeviceMeta, Entry, LocalEngineData, Source, engine_sort_key, is_valid_snapshot_day,
    period_start, price_for, resolve_model, summarize_device_summary, summarize_entries_with,
};
use super::{CURSOR, Tokens, UsageCenter};
use crate::account::usage_record::{
    MAX_RECORD_BYTES, SyncedEngineUsage, SyncedUsageEntry, UsageDeviceSnapshot, fit_within_limit,
    local_device_name, local_os, sanitize_device_id,
};
use crate::error::{CoreError, Result};
use crate::store::{RunUsageTotal, Store, StoredUsageRequest};
use crate::util::now;

fn scan_covers(scan_days: &BTreeMap<String, BTreeSet<String>>, engine: &str, day: &str) -> bool {
    scan_days.get(engine).is_some_and(|days| days.contains(day))
}

/// The single-currency cost pairs and token total for a snapshot bucket.
#[derive(Default)]
struct SnapshotCosts {
    estimated: BTreeMap<String, f64>,
    reported: BTreeMap<String, f64>,
}

impl SnapshotCosts {
    fn add_estimated(&mut self, cost: Option<f64>, currency: Option<&str>) {
        if let Some(cost) = cost.filter(|cost| cost.is_finite() && *cost >= 0.0) {
            let currency = currency
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_ascii_uppercase)
                .unwrap_or_else(|| "USD".to_owned());
            *self.estimated.entry(currency).or_default() += cost;
        }
    }

    fn add_reported(&mut self, cost: Option<f64>, currency: Option<&str>) {
        if let Some(cost) = cost.filter(|cost| cost.is_finite() && *cost >= 0.0) {
            let currency = currency
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_ascii_uppercase)
                .unwrap_or_else(|| "USD".to_owned());
            *self.reported.entry(currency).or_default() += cost;
        }
    }

    fn estimated(&self) -> Option<f64> {
        if self.estimated.len() == 1 {
            self.estimated.values().next().copied()
        } else {
            None
        }
    }

    fn reported(&self) -> (Option<f64>, Option<String>) {
        if self.reported.len() == 1 {
            let (currency, cost) = self.reported.iter().next().expect("one entry");
            (Some(*cost), Some(currency.clone()))
        } else {
            (None, None)
        }
    }
}

impl UsageCenter {
    /// One entry's rate-card estimate and reported cost for device snapshots.
    fn entry_costs(
        &self,
        engine: &str,
        entry: &Entry,
        settings: &ServerSettings,
    ) -> (Option<f64>, Option<String>, Option<f64>, Option<String>) {
        let reported = entry
            .reported_cost
            .filter(|cost| cost.is_finite() && *cost >= 0.0);
        if entry.priced {
            let estimated = entry
                .estimated_cost
                .filter(|cost| cost.is_finite() && *cost >= 0.0);
            return (
                estimated,
                if estimated.is_some() {
                    entry.estimated_currency.clone()
                } else {
                    None
                },
                reported,
                entry.reported_currency.clone(),
            );
        }
        let resolved = resolve_model(settings, &entry.model);
        let estimated =
            price_for(settings, engine, &resolved, &entry.tier, &entry.day).and_then(|rate| {
                pricing::estimate_aggregate(&rate, entry.tokens)
                    .map(|costs| (split_total(&costs), rate.currency))
            });
        let (estimated, currency) = match estimated {
            Some((cost, currency)) => (Some(cost), Some(currency)),
            None => (None, None),
        };
        (
            estimated,
            currency,
            reported,
            entry.reported_currency.clone(),
        )
    }

    async fn collect_local_engines(
        &self,
        store: Option<&Store>,
        settings: &ServerSettings,
    ) -> Result<Vec<LocalEngineData>> {
        let scans = self.scans().await?;
        let mut scan_days: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (name, outcome) in scans.iter() {
            let mut days = BTreeSet::new();
            for (day, _, _) in outcome.totals.keys() {
                days.insert(day.clone());
            }
            for (day, _, _) in outcome.reported_costs.keys() {
                days.insert(day.clone());
            }
            scan_days.insert((*name).to_owned(), days);
        }

        let mut entries_by_engine: BTreeMap<String, Vec<Entry>> = BTreeMap::new();
        let mut coverage_by_engine: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut contributions_by_engine: BTreeMap<String, Vec<UsageContribution>> = BTreeMap::new();
        let mut unknown_model_runs: BTreeMap<String, usize> = BTreeMap::new();

        // Scanned local history: the engine's default account.
        for (name, outcome) in scans.iter() {
            let mut entries: Vec<Entry> = Vec::new();
            for (key @ (day, model, tier), tokens) in &outcome.totals {
                if let Some(reported) = outcome.reported_costs.get(key) {
                    entries.push(Entry {
                        day: day.clone(),
                        model: model.clone(),
                        tier: tier.clone(),
                        tokens: reported.tokens,
                        reported_cost: Some(reported.cost),
                        reported_currency: Some("USD".to_owned()),
                        account: Some((*name).to_owned()),
                        ..Entry::default()
                    });
                    let uncosted = Tokens {
                        input: tokens.input.saturating_sub(reported.tokens.input),
                        output: tokens.output.saturating_sub(reported.tokens.output),
                        cache_read: tokens.cache_read.saturating_sub(reported.tokens.cache_read),
                        cache_write: tokens
                            .cache_write
                            .saturating_sub(reported.tokens.cache_write),
                    };
                    if uncosted.total() > 0 {
                        entries.push(Entry {
                            day: day.clone(),
                            model: model.clone(),
                            tier: tier.clone(),
                            tokens: uncosted,
                            account: Some((*name).to_owned()),
                            ..Entry::default()
                        });
                    }
                } else {
                    entries.push(Entry {
                        day: day.clone(),
                        model: model.clone(),
                        tier: tier.clone(),
                        tokens: *tokens,
                        account: Some((*name).to_owned()),
                        ..Entry::default()
                    });
                }
            }
            if outcome.status == "scanned" {
                coverage_by_engine
                    .entry((*name).to_owned())
                    .or_default()
                    .insert(
                        "Local history is aggregated per day and model; request-level attribution is unavailable for calls not recorded through Orbyn."
                            .to_owned(),
                    );
            }
            entries_by_engine.insert((*name).to_owned(), entries);
        }

        let mut cursor_ledger: Vec<StoredUsageRequest> = Vec::new();
        let mut cursor_legacy: Vec<RunUsageTotal> = Vec::new();

        if let Some(store) = store {
            // Request-level rows: effective after replacement corrections and cumulative snapshots.
            for row in store.effective_usage_requests(None)? {
                if row.operation != "billable" {
                    continue;
                }
                if row.harness == CURSOR {
                    cursor_ledger.push(row);
                    continue;
                }
                let engine = row.harness.clone();
                let covered = scan_covers(&scan_days, &engine, &row.day);
                // A request marked included in local history is attribution evidence only while
                // the history scan actually covers its day. When the history has no entry for
                // that day, the stored request is counted so a call is not lost to a scan that
                // never saw it.
                let explicitly_included = match row.overlap.as_str() {
                    "included_in_parent" | "included_in_account" => true,
                    "included_in_history" => scan_covers(&scan_days, &engine, &row.day),
                    _ => false,
                };
                if explicitly_included {
                    let entry = ledger_entry(settings, &row);
                    contributions_by_engine
                        .entry(engine.clone())
                        .or_default()
                        .push(UsageContribution {
                            request_key: row.request_key.clone(),
                            parent_key: row.parent_key.clone(),
                            account: row.account.clone(),
                            model: row.model.clone(),
                            tokens: row.total_tokens.unwrap_or_else(|| entry.tokens.total()),
                            relation: row.overlap.clone(),
                        });
                    coverage_by_engine
                        .entry(engine)
                        .or_default()
                        .insert(match row.overlap.as_str() {
                            "included_in_parent" => {
                                "A worker request is already included in its parent's total and is counted once under the parent."
                            }
                            "included_in_history" => {
                                "A stored request is already counted by local history and is shown once."
                            }
                            _ => "A stored request is already counted by account billing and is shown once.",
                        }.to_owned());
                    continue;
                }
                if covered && row.account == engine && row.evidence != "history_scan" {
                    coverage_by_engine
                        .entry(engine.clone())
                        .or_default()
                        .insert(format!(
                            "Stored request usage on {} overlaps the local history scan; the request keys cannot be matched to aggregated history, so both sources are shown and may overlap.",
                            row.day
                        ));
                } else if row.overlap == "included_in_history" && !covered {
                    coverage_by_engine
                        .entry(engine.clone())
                        .or_default()
                        .insert(format!(
                            "Stored request usage on {} is counted because the local history scan has no entry for that day.",
                            row.day
                        ));
                } else if covered && row.account == engine {
                    coverage_by_engine
                        .entry(engine.clone())
                        .or_default()
                        .insert(format!(
                            "Imported history on {} overlaps the local history scan; it is counted separately because the request evidence differs.",
                            row.day
                        ));
                }
                if row.overlap == "unreconciled" {
                    coverage_by_engine
                        .entry(engine.clone())
                        .or_default()
                        .insert(format!(
                            "Request {} has an unreconciled overlap with its parent; both sides are counted.",
                            row.request_key
                        ));
                }
                entries_by_engine
                    .entry(engine)
                    .or_default()
                    .push(ledger_entry(settings, &row));
            }

            // Stored run usage for runs with no request-level rows yet (and imported peers).
            for row in store.run_usage_totals(None)? {
                if row.engine == CURSOR {
                    cursor_legacy.push(row);
                    continue;
                }
                let covered = scan_covers(&scan_days, &row.engine, &row.day);
                if covered && row.account == row.engine {
                    coverage_by_engine
                        .entry(row.engine.clone())
                        .or_default()
                        .insert(format!(
                            "Stored run usage on {} overlaps local history and is not added; request-level evidence is unavailable.",
                            row.day
                        ));
                    continue;
                }
                if row.model == "unknown" {
                    *unknown_model_runs.entry(row.engine.clone()).or_default() += 1;
                }
                entries_by_engine
                    .entry(row.engine)
                    .or_default()
                    .push(Entry {
                        day: row.day,
                        model: row.model,
                        tier: row.tier,
                        tokens: Tokens {
                            input: row.input,
                            output: row.output,
                            cache_read: row.cache_read,
                            cache_write: row.cache_write,
                        },
                        unknown: row.unknown,
                        account: Some(row.account),
                        ..Entry::default()
                    });
            }
            for (engine, count) in &unknown_model_runs {
                coverage_by_engine.entry(engine.clone()).or_default().insert(format!(
                    "{count} stored run(s) recorded no model; their model attribution is unavailable."
                ));
            }
        }

        // Cursor's account billing and run usage stay apart from local history. Billed events are
        // the account's own record; request rows on a billed day would count the same spend twice.
        let mut cursor_present = false;
        if let Some(store) = store {
            let cursor_account_read = store.account_read(CURSOR)?.is_some();
            let has_billed = cursor_account_read || store.billed_event_count(CURSOR)? > 0;
            if has_billed || !cursor_ledger.is_empty() || !cursor_legacy.is_empty() {
                cursor_present = true;
                let mut entries = Vec::new();
                let mut billed_days = HashSet::new();
                if has_billed {
                    for total in store.billed_totals(CURSOR, None)? {
                        billed_days.insert(total.day.clone());
                        entries.push(Entry {
                            day: total.day,
                            model: total.model,
                            tier: super::STANDARD_TIER.to_owned(),
                            tokens: Tokens {
                                input: total.input,
                                output: total.output,
                                cache_read: total.cache_read,
                                cache_write: total.cache_write,
                            },
                            unknown: 0,
                            account: Some(CURSOR.to_owned()),
                            ..Entry::default()
                        });
                    }
                }
                for row in &cursor_ledger {
                    if has_billed && billed_days.contains(&row.day) {
                        let entry = ledger_entry(settings, row);
                        contributions_by_engine
                            .entry(CURSOR.to_owned())
                            .or_default()
                            .push(UsageContribution {
                                request_key: row.request_key.clone(),
                                parent_key: row.parent_key.clone(),
                                account: row.account.clone(),
                                model: row.model.clone(),
                                tokens: row.total_tokens.unwrap_or_else(|| entry.tokens.total()),
                                relation: "included_in_account".to_owned(),
                            });
                        coverage_by_engine
                            .entry(CURSOR.to_owned())
                            .or_default()
                            .insert(
                                "A stored Cursor request on a billed day is already in the account's billed events and is shown once."
                                    .to_owned(),
                            );
                    } else {
                        entries.push(ledger_entry(settings, row));
                    }
                }
                for row in cursor_legacy {
                    if cursor_account_read || (has_billed && billed_days.contains(&row.day)) {
                        coverage_by_engine
                            .entry(CURSOR.to_owned())
                            .or_default()
                            .insert(
                                "Stored Cursor run usage is not added while the account's billed events are read."
                                    .to_owned(),
                            );
                    } else {
                        entries.push(Entry {
                            day: row.day,
                            model: row.model,
                            tier: row.tier,
                            tokens: Tokens {
                                input: row.input,
                                output: row.output,
                                cache_read: row.cache_read,
                                cache_write: row.cache_write,
                            },
                            unknown: row.unknown,
                            account: Some(row.account),
                            ..Entry::default()
                        });
                    }
                }
                entries_by_engine.insert(CURSOR.to_owned(), entries);
            }
        }

        let mut names: BTreeSet<String> =
            scans.iter().map(|(name, _)| (*name).to_owned()).collect();
        names.extend(entries_by_engine.keys().cloned());
        names.extend(contributions_by_engine.keys().cloned());
        if cursor_present {
            names.insert(CURSOR.to_owned());
        }

        let mut result = Vec::with_capacity(names.len());
        for name in names {
            let entries = entries_by_engine.remove(&name).unwrap_or_default();
            let contributions = contributions_by_engine.remove(&name).unwrap_or_default();
            let coverage = coverage_by_engine
                .remove(&name)
                .map(|set| set.into_iter().collect())
                .unwrap_or_default();
            let source = match scans.iter().find(|(scan, _)| *scan == name) {
                Some((_, outcome)) => {
                    let mut status = outcome.status.clone();
                    if status == "no_history" && (!entries.is_empty() || !contributions.is_empty())
                    {
                        status = "scanned".to_owned();
                    }
                    Source {
                        status,
                        scanned: outcome.scanned,
                        skipped: outcome.skipped,
                        history_path: outcome.history_path.clone(),
                    }
                }
                None => Source {
                    status: "scanned".to_owned(),
                    scanned: 0,
                    skipped: 0,
                    history_path: None,
                },
            };
            result.push(LocalEngineData {
                engine: name,
                source,
                entries,
                coverage,
                contributions,
            });
        }

        result.sort_by(|a, b| engine_sort_key(&a.engine).cmp(&engine_sort_key(&b.engine)));
        Ok(result)
    }

    /// Builds a sanitized snapshot of this machine's usage (never carrying local paths or prompts)
    /// trimmed to fit within `MAX_RECORD_BYTES`.
    pub async fn local_snapshot(
        &self,
        store: Option<&Store>,
        settings: &ServerSettings,
    ) -> Result<UsageDeviceSnapshot> {
        let local_engines = self.collect_local_engines(store, settings).await?;
        let engines: Vec<SyncedEngineUsage> = local_engines
            .into_iter()
            .map(|item| {
                type DayGroupKey = (String, String, String, Option<String>);
                #[derive(Default)]
                struct DayGroup {
                    tokens: Tokens,
                    unknown: u64,
                    costs: SnapshotCosts,
                }
                let mut grouped: BTreeMap<DayGroupKey, DayGroup> = BTreeMap::new();
                for entry in item.entries {
                    if !is_valid_snapshot_day(&entry.day)
                        || (entry.tokens.total() == 0 && entry.reported_cost.is_none())
                    {
                        continue;
                    }
                    let accounted = entry
                        .account
                        .clone()
                        .filter(|account| account != &item.engine);
                    let (estimated, estimated_currency, reported, reported_currency) =
                        self.entry_costs(&item.engine, &entry, settings);
                    let slot = grouped
                        .entry((entry.day, entry.model, entry.tier, accounted))
                        .or_default();
                    slot.tokens.add(entry.tokens);
                    slot.unknown = slot.unknown.saturating_add(entry.unknown);
                    slot.costs
                        .add_estimated(estimated, estimated_currency.as_deref());
                    slot.costs
                        .add_reported(reported, reported_currency.as_deref());
                }
                let entries = grouped
                    .into_iter()
                    .map(|((day, model, tier, account), group)| {
                        let (reported_cost, reported_currency) = group.costs.reported();
                        SyncedUsageEntry {
                            day,
                            model,
                            tier,
                            account,
                            input: group.tokens.input,
                            output: group.tokens.output,
                            cache_read: group.tokens.cache_read,
                            cache_write: group.tokens.cache_write,
                            unknown: group.unknown,
                            estimated_cost: group.costs.estimated(),
                            reported_cost,
                            reported_currency,
                        }
                    })
                    .collect();
                SyncedEngineUsage {
                    engine: item.engine,
                    status: item.source.status,
                    entries,
                }
            })
            .collect();

        let mut snapshot = UsageDeviceSnapshot {
            device_id: sanitize_device_id(&self.host_id),
            device_name: local_device_name(),
            os: local_os(),
            scanned_at: now(),
            engines,
        };
        fit_within_limit(&mut snapshot, MAX_RECORD_BYTES);
        Ok(snapshot)
    }

    /// Scans off the async threads, since history can run to gigabytes. Unchanged
    /// files come from memory, so a scan is cheap and a price change shows at once.
    /// `store` holds the engines whose spend only their account reports, stored run
    /// usage, request-level usage evidence and synced peer snapshots.
    pub async fn report(
        &self,
        store: Option<&Store>,
        settings: &ServerSettings,
        days: Option<u32>,
    ) -> Result<UsageReport> {
        self.report_for_device(store, settings, days, None).await
    }

    /// Like [`Self::report`], filtered to `device` (`None`, `""`, or `"all"` merges local
    /// and all cached peers; `"local"` or this machine's id selects local only; a peer's
    /// `device_id` selects that peer only).
    pub async fn report_for_device(
        &self,
        store: Option<&Store>,
        settings: &ServerSettings,
        days: Option<u32>,
        device: Option<&str>,
    ) -> Result<UsageReport> {
        let scanned_at = now();
        let since = days.map(period_start);
        let local_engines = self.collect_local_engines(store, settings).await?;
        let self_device_id = sanitize_device_id(&self.host_id);
        let self_summary = summarize_device_summary(
            DeviceMeta {
                device_id: self_device_id.clone(),
                device_name: local_device_name(),
                os: local_os(),
                is_self: true,
                scanned_at: scanned_at.clone(),
            },
            &local_engines,
            settings,
            since.as_deref(),
        );

        struct PeerDevice {
            device_id: String,
            engines: Vec<LocalEngineData>,
        }

        let mut peers: Vec<PeerDevice> = Vec::new();
        let mut devices = vec![self_summary];

        if let Some(store) = store {
            for stored in store.list_peer_usage_snapshots()? {
                let Ok(snapshot) = serde_json::from_str::<UsageDeviceSnapshot>(&stored.payload)
                else {
                    continue;
                };
                let peer_id = sanitize_device_id(&snapshot.device_id);
                if peer_id == self_device_id {
                    continue;
                }
                let peer_engines: Vec<LocalEngineData> = snapshot
                    .engines
                    .into_iter()
                    .map(|engine| {
                        let engine_name = engine.engine;
                        LocalEngineData {
                            entries: engine
                                .entries
                                .into_iter()
                                .map(|entry| Entry {
                                    day: entry.day,
                                    model: entry.model,
                                    tier: entry.tier,
                                    tokens: Tokens {
                                        input: entry.input,
                                        output: entry.output,
                                        cache_read: entry.cache_read,
                                        cache_write: entry.cache_write,
                                    },
                                    unknown: entry.unknown,
                                    reported_cost: entry.reported_cost,
                                    reported_currency: entry.reported_currency,
                                    account: Some(
                                        entry.account.unwrap_or_else(|| engine_name.clone()),
                                    ),
                                    ..Entry::default()
                                })
                                .collect(),
                            coverage: vec![
                                "Imported from another device; costs are re-estimated with this device's current rate card."
                                    .to_owned(),
                            ],
                            contributions: Vec::new(),
                            source: Source {
                                status: if engine.status == "no_history" {
                                    "no_history".to_owned()
                                } else {
                                    "scanned".to_owned()
                                },
                                scanned: 0,
                                skipped: 0,
                                history_path: None,
                            },
                            engine: engine_name,
                        }
                    })
                    .collect();
                let summary = summarize_device_summary(
                    DeviceMeta {
                        device_id: peer_id.clone(),
                        device_name: snapshot.device_name,
                        os: snapshot.os,
                        is_self: false,
                        scanned_at: snapshot.scanned_at,
                    },
                    &peer_engines,
                    settings,
                    since.as_deref(),
                );
                devices.push(summary);
                peers.push(PeerDevice {
                    device_id: peer_id,
                    engines: peer_engines,
                });
            }
        }

        devices.sort_by(|a, b| {
            b.is_self
                .cmp(&a.is_self)
                .then_with(|| a.device_name.cmp(&b.device_name))
                .then_with(|| a.device_id.cmp(&b.device_id))
        });

        let selector = device.map(str::trim).filter(|value| !value.is_empty());
        let (selected_device, selected_sets): (Option<String>, Vec<&[LocalEngineData]>) =
            match selector {
                None | Some("all") => {
                    let mut sets = Vec::with_capacity(1 + peers.len());
                    sets.push(local_engines.as_slice());
                    for peer in &peers {
                        sets.push(peer.engines.as_slice());
                    }
                    (Some("all".to_owned()), sets)
                }
                Some("local") => (Some(self_device_id.clone()), vec![local_engines.as_slice()]),
                Some(id) if id == self.host_id || id == self_device_id => {
                    (Some(self_device_id.clone()), vec![local_engines.as_slice()])
                }
                Some(id) => {
                    let peer = peers
                        .iter()
                        .find(|peer| peer.device_id == id)
                        .ok_or_else(|| CoreError::NotFound(format!("usage device `{id}`")))?;
                    (Some(peer.device_id.clone()), vec![peer.engines.as_slice()])
                }
            };

        struct Merged {
            source: Source,
            entries: Vec<Entry>,
            coverage: Vec<String>,
            contributions: Vec<UsageContribution>,
        }
        let mut merged: BTreeMap<String, Merged> = BTreeMap::new();
        for engine_list in selected_sets {
            for item in engine_list {
                let slot = merged.entry(item.engine.clone()).or_insert_with(|| Merged {
                    source: Source {
                        status: "no_history".to_owned(),
                        scanned: 0,
                        skipped: 0,
                        history_path: None,
                    },
                    entries: Vec::new(),
                    coverage: Vec::new(),
                    contributions: Vec::new(),
                });
                if item.source.status == "scanned" {
                    slot.source.status = "scanned".to_owned();
                }
                slot.source.scanned = slot.source.scanned.saturating_add(item.source.scanned);
                slot.source.skipped = slot.source.skipped.saturating_add(item.source.skipped);
                if slot.source.history_path.is_none() {
                    slot.source
                        .history_path
                        .clone_from(&item.source.history_path);
                }
                for warning in &item.coverage {
                    if !slot.coverage.contains(warning) {
                        slot.coverage.push(warning.clone());
                    }
                }
                slot.entries.extend(item.entries.iter().cloned());
                slot.contributions
                    .extend(item.contributions.iter().cloned());
            }
        }

        let mut engines: Vec<orbyn_contracts::EngineUsage> = merged
            .into_iter()
            .map(|(engine, merged)| {
                let mut usage = summarize_entries_with(
                    &engine,
                    merged.source,
                    merged.entries.into_iter(),
                    settings,
                    since.as_deref(),
                    merged.coverage,
                );
                usage.contributions = merged.contributions;
                usage
            })
            .collect();
        let includes_local = matches!(selector, None | Some("all") | Some("local"))
            || selector == Some(self.host_id.as_str())
            || selector == Some(self_device_id.as_str());
        if includes_local
            && let Some(store) = store
            && let Some(cursor_row) = engines.iter_mut().find(|row| row.engine == CURSOR)
        {
            let billed: Vec<i64> = store
                .billed_totals(CURSOR, since.as_deref())?
                .into_iter()
                .filter_map(|total| total.reported_cents)
                .collect();
            if store.account_read(CURSOR)?.is_some() || !billed.is_empty() {
                cursor_row.billed_cents = Some(billed.into_iter().fold(0i64, i64::saturating_add));
            }
        }
        engines.sort_by(|a, b| engine_sort_key(&a.engine).cmp(&engine_sort_key(&b.engine)));

        Ok(UsageReport {
            host_id: self.host_id.clone(),
            scanned_at,
            engines,
            devices,
            selected_device,
        })
    }
}
