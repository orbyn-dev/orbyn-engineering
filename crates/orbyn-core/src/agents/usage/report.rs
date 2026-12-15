use std::collections::{BTreeMap, HashSet};

use orbyn_contracts::{EngineUsage, ServerSettings, UsageReport};

use super::summarize::{
    DeviceMeta, Entry, LocalEngineData, Source, cost_split, engine_sort_key, is_valid_snapshot_day,
    period_start, price_for, resolve_model, split_total, summarize_device_summary,
    summarize_entries,
};
use super::{CURSOR, STANDARD_TIER, Tokens, UsageCenter};
use crate::account::usage_record::{
    MAX_RECORD_BYTES, SyncedEngineUsage, SyncedUsageEntry, UsageDeviceSnapshot, fit_within_limit,
    local_device_name, local_os, sanitize_device_id,
};
use crate::error::{CoreError, Result};
use crate::util::now;

impl UsageCenter {
    async fn collect_local_engines(
        &self,
        store: Option<&crate::store::Store>,
    ) -> Result<Vec<LocalEngineData>> {
        let scans = self.scans().await?;
        let mut run_by_engine: BTreeMap<String, Vec<crate::store::RunUsageTotal>> = BTreeMap::new();
        if let Some(store) = store {
            for row in store.run_usage_totals(None)? {
                run_by_engine
                    .entry(row.engine.clone())
                    .or_default()
                    .push(row);
            }
        }

        let mut result = Vec::new();
        for (name, outcome) in scans.iter() {
            let mut entries: Vec<Entry> = Vec::with_capacity(outcome.totals.len());
            for (key @ (day, model, tier), tokens) in &outcome.totals {
                if let Some(reported) = outcome.reported_costs.get(key) {
                    entries.push(Entry {
                        day: day.clone(),
                        model: model.clone(),
                        tier: tier.clone(),
                        tokens: reported.tokens,
                        reported_cost: Some(reported.cost),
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
                            reported_cost: None,
                        });
                    }
                } else {
                    entries.push(Entry {
                        day: day.clone(),
                        model: model.clone(),
                        tier: tier.clone(),
                        tokens: *tokens,
                        reported_cost: None,
                    });
                }
            }
            let scanned_days: HashSet<String> =
                entries.iter().map(|entry| entry.day.clone()).collect();
            let mut effective_status = outcome.status.clone();
            if let Some(run_rows) = run_by_engine.remove(*name) {
                for row in run_rows {
                    if outcome.status == "no_history" || !scanned_days.contains(&row.day) {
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
                            reported_cost: None,
                        });
                        if effective_status == "no_history" {
                            effective_status = "scanned".to_owned();
                        }
                    }
                }
            }
            result.push(LocalEngineData {
                engine: (*name).to_owned(),
                source: Source {
                    status: effective_status,
                    scanned: outcome.scanned,
                    skipped: outcome.skipped,
                    history_path: outcome.history_path.clone(),
                },
                entries,
            });
        }

        // Cursor's account reports its own billed events, which the store keeps, and the window of
        // its history the core has read, which the events alone cannot prove: a read that found no
        // spend writes no event. No store, and a store never read that holds no event nor run usage,
        // is no history at all and no row.
        if let Some(store) = store {
            let cursor_account_read = store.account_read(CURSOR)?.is_some();
            let has_billed = cursor_account_read || store.billed_event_count(CURSOR)? > 0;
            let cursor_runs = run_by_engine.remove(CURSOR).unwrap_or_default();
            if has_billed || !cursor_runs.is_empty() {
                let mut entries = Vec::new();
                let mut billed_days = HashSet::new();
                if has_billed {
                    for total in store.billed_totals(CURSOR, None)? {
                        billed_days.insert(total.day.clone());
                        entries.push(Entry {
                            day: total.day,
                            model: total.model,
                            tier: STANDARD_TIER.to_owned(),
                            tokens: Tokens {
                                input: total.input,
                                output: total.output,
                                cache_read: total.cache_read,
                                cache_write: total.cache_write,
                            },
                            reported_cost: None,
                        });
                    }
                }
                if !cursor_account_read {
                    for row in cursor_runs {
                        if !billed_days.contains(&row.day) {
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
                                reported_cost: None,
                            });
                        }
                    }
                }
                result.push(LocalEngineData {
                    engine: CURSOR.to_owned(),
                    source: Source {
                        status: "scanned".to_owned(),
                        scanned: 0,
                        skipped: 0,
                        history_path: None,
                    },
                    entries,
                });
            }
        }

        // Remaining engines from stored runs (opencode, kiro, fx, acp, antigravity, grok, custom ACP).
        for (engine, run_rows) in run_by_engine {
            let entries = run_rows
                .into_iter()
                .map(|row| Entry {
                    day: row.day,
                    model: row.model,
                    tier: row.tier,
                    tokens: Tokens {
                        input: row.input,
                        output: row.output,
                        cache_read: row.cache_read,
                        cache_write: row.cache_write,
                    },
                    reported_cost: None,
                })
                .collect();
            result.push(LocalEngineData {
                engine,
                source: Source {
                    status: "scanned".to_owned(),
                    scanned: 0,
                    skipped: 0,
                    history_path: None,
                },
                entries,
            });
        }

        result.sort_by(|a, b| engine_sort_key(&a.engine).cmp(&engine_sort_key(&b.engine)));
        Ok(result)
    }

    /// Builds a sanitized snapshot of this machine's usage (never carrying local paths or prompts)
    /// trimmed to fit within `MAX_RECORD_BYTES`.
    pub async fn local_snapshot(
        &self,
        store: Option<&crate::store::Store>,
        settings: &ServerSettings,
    ) -> Result<UsageDeviceSnapshot> {
        let local_engines = self.collect_local_engines(store).await?;
        let engines: Vec<SyncedEngineUsage> = local_engines
            .into_iter()
            .map(|item| {
                type DayGroupKey = (String, String, String);
                type DayGroupTotals = (Tokens, Tokens, Option<f64>);
                let mut grouped: BTreeMap<DayGroupKey, DayGroupTotals> = BTreeMap::new();
                for entry in item.entries {
                    if !is_valid_snapshot_day(&entry.day)
                        || (entry.tokens.total() == 0 && entry.reported_cost.is_none())
                    {
                        continue;
                    }
                    let slot = grouped
                        .entry((entry.day, entry.model, entry.tier))
                        .or_default();
                    slot.0.add(entry.tokens);
                    if let Some(cost) = entry.reported_cost {
                        slot.2 = Some(slot.2.unwrap_or(0.0) + cost);
                    } else {
                        slot.1.add(entry.tokens);
                    }
                }
                let entries = grouped
                    .into_iter()
                    .map(
                        |((day, model, tier), (tokens, uncosted_tokens, reported_cost))| {
                            let resolved = resolve_model(settings, &model);
                            let table_cost = if uncosted_tokens.total() > 0 {
                                price_for(settings, &resolved, &tier).map(|price| {
                                    split_total(&cost_split(uncosted_tokens, price.as_ref()))
                                })
                            } else {
                                None
                            };
                            let estimated_cost = match (reported_cost, table_cost) {
                                (Some(a), Some(b)) => Some(a + b),
                                (Some(a), None) => Some(a),
                                (None, Some(b)) => Some(b),
                                (None, None) => None,
                            };
                            SyncedUsageEntry {
                                day,
                                model,
                                tier,
                                input: tokens.input,
                                output: tokens.output,
                                cache_read: tokens.cache_read,
                                cache_write: tokens.cache_write,
                                estimated_cost,
                            }
                        },
                    )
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
    /// usage, and synced peer snapshots.
    pub async fn report(
        &self,
        store: Option<&crate::store::Store>,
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
        store: Option<&crate::store::Store>,
        settings: &ServerSettings,
        days: Option<u32>,
        device: Option<&str>,
    ) -> Result<UsageReport> {
        let scanned_at = now();
        let since = days.map(period_start);
        let local_engines = self.collect_local_engines(store).await?;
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
                    .map(|engine| LocalEngineData {
                        engine: engine.engine,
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
                                reported_cost: None,
                            })
                            .collect(),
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

        let mut merged: BTreeMap<String, (Source, Vec<Entry>)> = BTreeMap::new();
        for engine_list in selected_sets {
            for item in engine_list {
                let slot = merged.entry(item.engine.clone()).or_insert_with(|| {
                    (
                        Source {
                            status: "no_history".to_owned(),
                            scanned: 0,
                            skipped: 0,
                            history_path: None,
                        },
                        Vec::new(),
                    )
                });
                if item.source.status == "scanned" {
                    slot.0.status = "scanned".to_owned();
                }
                slot.0.scanned = slot.0.scanned.saturating_add(item.source.scanned);
                slot.0.skipped = slot.0.skipped.saturating_add(item.source.skipped);
                if slot.0.history_path.is_none() {
                    slot.0.history_path.clone_from(&item.source.history_path);
                }
                slot.1.extend(item.entries.iter().cloned());
            }
        }

        let mut engines: Vec<EngineUsage> = merged
            .into_iter()
            .map(|(engine, (source, entries))| {
                summarize_entries(
                    &engine,
                    source,
                    entries.into_iter(),
                    settings,
                    since.as_deref(),
                )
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
            if !billed.is_empty() {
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
