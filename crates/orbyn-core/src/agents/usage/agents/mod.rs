//! Per-agent (Crew bot) usage totals over effective local request rows.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use orbyn_contracts::{AgentUsage, AgentUsagePage, CurrencyUsage, ServerSettings};

use super::requests::ledger_entry;
use super::summarize::period_start;
use super::{CURSOR, UsageCenter};
use crate::error::Result;
use crate::store::{Store, StoredUsageRequest};

fn scan_covers(scan_days: &BTreeMap<String, BTreeSet<String>>, engine: &str, day: &str) -> bool {
    scan_days.get(engine).is_some_and(|days| days.contains(day))
}

fn nonempty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

/// One currency's running totals for an agent.
#[derive(Default)]
struct CurrencyAcc {
    tokens: u64,
    estimated: Option<f64>,
    reported: Option<f64>,
}

#[derive(Default)]
struct AgentAcc {
    engines: BTreeSet<String>,
    accounts: BTreeSet<String>,
    models: BTreeSet<String>,
    threads: BTreeSet<String>,
    turns: BTreeSet<String>,
    thread_missing: u32,
    steps: u32,
    tokens: u64,
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
    reasoning: u64,
    unknown: u64,
    unpriced: u64,
    currencies: BTreeMap<String, CurrencyAcc>,
}

fn currency_or_default(currency: Option<&str>) -> String {
    currency
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_ascii_uppercase)
        .unwrap_or_else(|| "USD".to_owned())
}

impl AgentAcc {
    fn add_row(&mut self, settings: &ServerSettings, row: &StoredUsageRequest) {
        let entry = ledger_entry(settings, row);
        let total = entry.tokens.total().saturating_add(entry.unknown);
        self.steps = self.steps.saturating_add(1);
        self.tokens = self.tokens.saturating_add(total);
        self.input = self.input.saturating_add(entry.tokens.input);
        self.output = self.output.saturating_add(entry.tokens.output);
        self.cache_read = self.cache_read.saturating_add(entry.tokens.cache_read);
        self.cache_write = self.cache_write.saturating_add(entry.tokens.cache_write);
        self.reasoning = self.reasoning.saturating_add(entry.reasoning);
        self.unknown = self.unknown.saturating_add(entry.unknown);
        self.engines.insert(row.harness.clone());
        self.accounts.insert(row.account.clone());
        if !entry.model.trim().is_empty() {
            self.models.insert(entry.model.clone());
        }
        let reported = entry
            .reported_cost
            .filter(|cost| cost.is_finite() && *cost >= 0.0);
        let estimated = entry
            .estimated_cost
            .filter(|cost| cost.is_finite() && *cost >= 0.0);
        let reported_currency =
            reported.map(|_| currency_or_default(entry.reported_currency.as_deref()));
        let estimated_currency =
            estimated.map(|_| currency_or_default(entry.estimated_currency.as_deref()));
        if let (Some(cost), Some(currency)) = (reported, reported_currency.clone()) {
            let slot = self.currencies.entry(currency).or_default();
            slot.reported = Some(slot.reported.unwrap_or(0.0) + cost);
        }
        if let (Some(cost), Some(currency)) = (estimated, estimated_currency.clone()) {
            let slot = self.currencies.entry(currency).or_default();
            slot.estimated = Some(slot.estimated.unwrap_or(0.0) + cost);
        }
        if let Some(currency) = reported_currency.or(estimated_currency) {
            let slot = self.currencies.entry(currency).or_default();
            slot.tokens = slot.tokens.saturating_add(total);
        }
        // Same unpriced rule as the usage report: a reported charge covers the request; an
        // estimate covers known splits; unknown splits and unrated tokens stay unpriced.
        let unpriced = if reported.is_some() {
            0
        } else if estimated.is_some() {
            entry.unknown
        } else {
            total
        };
        self.unpriced = self.unpriced.saturating_add(unpriced);
    }

    fn one_estimated(&self) -> (Option<f64>, Option<String>) {
        let mut found: Option<(String, f64)> = None;
        for (currency, acc) in &self.currencies {
            let Some(cost) = acc.estimated else { continue };
            if found.is_some() {
                return (None, None);
            }
            found = Some((currency.clone(), cost));
        }
        found.map_or((None, None), |(currency, cost)| {
            (Some(cost), Some(currency))
        })
    }

    fn one_reported(&self) -> (Option<f64>, Option<String>) {
        let mut found: Option<(String, f64)> = None;
        for (currency, acc) in &self.currencies {
            let Some(cost) = acc.reported else { continue };
            if found.is_some() {
                return (None, None);
            }
            found = Some((currency.clone(), cost));
        }
        found.map_or((None, None), |(currency, cost)| {
            (Some(cost), Some(currency))
        })
    }

    fn finish(self, agent: Option<String>) -> AgentUsage {
        let (estimated_cost, cost_currency) = self.one_estimated();
        let (reported_cost, reported_currency) = self.one_reported();
        let mut coverage = Vec::new();
        if self.thread_missing > 0 {
            coverage.push(format!(
                "{} counted request{} have no run or thread attribution; turns and threads stay Unknown.",
                self.thread_missing,
                if self.thread_missing == 1 { "" } else { "s" }
            ));
        }
        if self.unknown > 0 {
            coverage.push(format!(
                "{} tokens reported without a token-type split are counted in totals but not as input and cannot be priced from a rate card.",
                self.unknown
            ));
        }
        let known_activity = self.thread_missing == 0;
        let costs_by_currency = self
            .currencies
            .into_iter()
            .map(|(currency, acc)| CurrencyUsage {
                currency,
                tokens: acc.tokens,
                estimated_cost: acc.estimated,
                reported_cost: acc.reported,
            })
            .collect();
        AgentUsage {
            agent,
            engine: self.engines.into_iter().collect::<Vec<_>>().join(", "),
            account: self.accounts.into_iter().collect::<Vec<_>>().join(", "),
            threads: known_activity.then_some(self.threads.len() as u32),
            turns: known_activity.then_some(self.turns.len() as u32),
            steps: self.steps,
            tokens: self.tokens,
            input_tokens: self.input,
            output_tokens: self.output,
            cache_read_tokens: self.cache_read,
            cache_write_tokens: self.cache_write,
            reasoning_tokens: self.reasoning,
            unknown_tokens: self.unknown,
            unpriced_tokens: self.unpriced,
            estimated_cost,
            reported_cost,
            cost_currency,
            reported_currency,
            costs_by_currency,
            models: self.models.into_iter().collect(),
            coverage,
        }
    }
}

impl UsageCenter {
    /// Per-agent totals over effective local request rows. Dedupe mirrors the usage report:
    /// rows already counted under a parent, local history (when the scan covers the day), or
    /// account billing are not added; unreconciled overlaps count on both sides; rows without a
    /// bot identity stay in a separate `agent: None` bucket. Aggregated history and account
    /// statements have no request rows or bot identity and are not attributed here.
    pub async fn agent_page(
        &self,
        store: &Store,
        settings: &ServerSettings,
        days: Option<u32>,
        engine: Option<&str>,
    ) -> Result<AgentUsagePage> {
        let since = days.map(period_start);
        let engine = nonempty(engine);
        // The local history scan covers a day or it does not; `included_in_history` rows follow
        // the same rule as the usage report (counted when the scan has no entry for that day).
        let scans = self.scans().await?;
        let mut scan_days: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for (name, outcome) in scans.iter() {
            let mut covered = BTreeSet::new();
            for (day, _, _) in outcome.totals.keys() {
                covered.insert(day.clone());
            }
            for (day, _, _) in outcome.reported_costs.keys() {
                covered.insert(day.clone());
            }
            scan_days.insert((*name).to_owned(), covered);
        }
        let cursor_account_read = store.account_read(CURSOR)?.is_some();
        let has_billed = cursor_account_read || store.billed_event_count(CURSOR)? > 0;
        let billed_days: HashSet<String> = if has_billed {
            store
                .billed_totals(CURSOR, None)?
                .into_iter()
                .map(|total| total.day)
                .collect()
        } else {
            HashSet::new()
        };

        let mut run_thread: HashMap<String, Option<String>> = HashMap::new();
        let mut thread_bot: HashMap<String, Option<String>> = HashMap::new();
        let mut agents: BTreeMap<Option<String>, AgentAcc> = BTreeMap::new();
        let mut skipped_included = 0usize;
        let mut skipped_cursor_billed = 0usize;
        let mut counted_history_uncovered = 0usize;
        let mut unreconciled = 0usize;
        let mut unattributed_steps = 0usize;
        let mut cursor_statement = false;

        for row in store.effective_usage_requests_iter(since.as_deref()) {
            let row = row?;
            if row.operation != "billable" {
                continue;
            }
            if engine.as_deref().is_some_and(|only| only != row.harness) {
                continue;
            }
            if row.harness == CURSOR && has_billed && billed_days.contains(&row.day) {
                skipped_included += 1;
                skipped_cursor_billed += 1;
                cursor_statement = true;
                continue;
            }
            let history_covered = scan_covers(&scan_days, &row.harness, &row.day);
            let included = match row.overlap.as_str() {
                "included_in_parent" | "included_in_account" => true,
                "included_in_history" => history_covered,
                _ => false,
            };
            if included {
                skipped_included += 1;
                continue;
            }
            if row.overlap == "included_in_history" && !history_covered {
                counted_history_uncovered += 1;
            }
            if row.overlap == "unreconciled" {
                unreconciled += 1;
            }

            let run = nonempty(row.run.as_deref());
            let thread = run.as_ref().and_then(|run| {
                run_thread
                    .entry(run.clone())
                    .or_insert_with(|| store.run(run).ok().map(|record| record.thread_id))
                    .clone()
            });
            let bot = nonempty(row.bot.as_deref()).or_else(|| {
                thread.as_ref().and_then(|thread| {
                    thread_bot
                        .entry(thread.clone())
                        .or_insert_with(|| {
                            store
                                .crew_task_for_worker(thread)
                                .ok()
                                .flatten()
                                .and_then(|(_, run)| nonempty(Some(run.member.as_str())))
                        })
                        .clone()
                })
            });
            let acc = agents.entry(bot.clone()).or_default();
            acc.add_row(settings, &row);
            match (run, thread) {
                (Some(run), Some(thread)) => {
                    acc.turns.insert(run);
                    acc.threads.insert(thread);
                }
                _ => acc.thread_missing = acc.thread_missing.saturating_add(1),
            }
            if bot.is_none() {
                unattributed_steps += 1;
            }
        }

        // Coverage: scope first, then the dedupe/attribution caveats that apply this window.
        let mut coverage: Vec<String> = Vec::new();
        let mut note = |text: String| {
            if !coverage.contains(&text) {
                coverage.push(text);
            }
        };
        note("Per-agent totals cover effective local request rows only; aggregated local history, stored run usage without request rows, and account statements are not attributed to an agent.".to_owned());
        if skipped_included > 0 {
            note(format!(
                "{} request row{} already counted under a parent, local history, or account billing are not added to any agent.",
                skipped_included,
                if skipped_included == 1 { "" } else { "s" }
            ));
        }
        if cursor_statement || skipped_cursor_billed > 0 {
            note(
                "Cursor account billing is a separate statement and is not attributed to an agent."
                    .to_owned(),
            );
        }
        if counted_history_uncovered > 0 {
            note(format!(
                "{} stored request{} on a day local history does not cover are counted.",
                counted_history_uncovered,
                if counted_history_uncovered == 1 {
                    ""
                } else {
                    "s"
                }
            ));
        }
        if unreconciled > 0 {
            note(format!(
                "{} request{} overlap a parent without reconciliation; both sides are counted.",
                unreconciled,
                if unreconciled == 1 { "" } else { "s" }
            ));
        }
        if unattributed_steps > 0 {
            note(format!(
                "{} request{} {} no bot identity and {} shown as Unattributed, never folded into a bot.",
                unattributed_steps,
                if unattributed_steps == 1 { "" } else { "s" },
                if unattributed_steps == 1 {
                    "has"
                } else {
                    "have"
                },
                if unattributed_steps == 1 { "is" } else { "are" }
            ));
        }

        let mut rows: Vec<AgentUsage> = agents
            .into_iter()
            .map(|(agent, acc)| acc.finish(agent))
            .collect();
        rows.sort_by(|a, b| {
            let rank = |agent: &Option<String>| if agent.is_some() { 0 } else { 1 };
            rank(&a.agent)
                .cmp(&rank(&b.agent))
                .then_with(|| b.tokens.cmp(&a.tokens))
                .then_with(|| a.agent.cmp(&b.agent))
        });
        Ok(AgentUsagePage {
            agents: rows,
            coverage,
        })
    }
}
