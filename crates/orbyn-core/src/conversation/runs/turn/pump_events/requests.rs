use super::*;
use crate::agents::usage::is_history_engine;
use crate::agents::usage::provider_usage::{CanonicalTokens, Provider, parse_usage};
use crate::agents::usage::requests::{RequestIdentity, ledger_request_from_parsed};

#[derive(Clone, Default)]
pub(in super::super) struct RequestUsage {
    usage_sequence: u32,
    last_usage_fingerprint: Option<String>,
    acp: Option<AcpTotals>,
    raw_only: bool,
    replay_session: Option<String>,
}

// Only the ledger knows whether an identified update is new. Keep the running sum
// bounded, without another set of IDs or a scan of the session on every update.
#[derive(Clone, Default)]
struct AcpTotals {
    session: Option<String>,
    input: Option<u64>,
    output: Option<u64>,
    read: Option<u64>,
    write: Option<u64>,
    total: Option<u64>,
}

impl AcpTotals {
    fn add(&mut self, tokens: &CanonicalTokens) {
        fn add(sum: &mut Option<u64>, value: Option<u64>) {
            if let Some(n) = value {
                *sum = Some(sum.unwrap_or(0).saturating_add(n));
            }
        }
        add(&mut self.input, tokens.effective_input());
        add(&mut self.output, tokens.output);
        add(&mut self.read, tokens.cache_read);
        add(&mut self.write, tokens.cache_write);
        add(&mut self.total, tokens.total());
    }

    fn summary(&self) -> ThreadUsage {
        let mut raw = json!({ "runSummaryOnly": true });
        if self.input.is_some() || self.output.is_some() {
            raw["inputTokens"] = json!(self.input);
            raw["outputTokens"] = json!(self.output);
            raw["cacheReadTokens"] = json!(self.read);
            raw["cacheWriteTokens"] = json!(self.write);
        }
        ThreadUsage {
            total_tokens: self.total,
            context_window: None,
            raw,
        }
    }
}

// The generic parser supplies zero for missing output. Preserve unknowns instead.
fn has_output(raw: &Value) -> bool {
    let keys: &[&str] = if raw.get("prompt_tokens").is_some() {
        &["completion_tokens", "output_tokens"]
    } else {
        &["outputTokens", "output_tokens", "output"]
    };
    keys.iter().any(|key| raw[*key].is_u64())
}

// An ignored insert can also be imported history or an ID collision. Only suppress a
// leading reading when a completed live request on this same thread already owns it.
fn prior_live_request(
    runs: &RunManager,
    thread: &Thread,
    row: &crate::store::NewUsageRequest,
) -> bool {
    let Some(session) = row.session.as_deref().filter(|id| !id.trim().is_empty()) else {
        return false;
    };
    let Ok(Some(prior)) = runs.store.usage_request(&row.request_key) else {
        return false;
    };
    let Some(owner) = prior.run.as_deref() else {
        return false;
    };
    let Some(raw) = prior
        .raw_usage
        .as_deref()
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
    else {
        return false;
    };
    raw["sessionUpdate"] == "usage_update"
        && (prior.output_tokens.is_none() || has_output(&raw))
        && prior.run != row.run
        && prior.session == row.session
        && prior.workspace == row.workspace
        && prior.account == row.account
        && prior.harness == row.harness
        && prior.request_id == row.request_id
        && prior.attempt == row.attempt
        && prior.evidence == "provider_response"
        && prior.activity == "user"
        && prior.operation == "billable"
        && prior.semantics == "increment"
        && prior.input_tokens == row.input_tokens
        && prior.output_tokens == row.output_tokens
        && prior.cache_read_tokens == row.cache_read_tokens
        && prior.cache_write_tokens == row.cache_write_tokens
        && prior.prompt_tokens == row.prompt_tokens
        && prior.reasoning_tokens == row.reasoning_tokens
        && prior.reasoning_in_output == row.reasoning_in_output
        && prior.total_tokens == row.total_tokens
        && runs
            .store
            .run(owner)
            .is_ok_and(|run| run.thread_id == thread.id && run.ended_at.is_some())
        && runs
            .store
            .run_usage_session(owner)
            .ok()
            .flatten()
            .as_deref()
            == Some(session)
}

struct PendingRequest {
    row: crate::store::NewUsageRequest,
    fingerprint: String,
    tokens: CanonicalTokens,
    prior: bool,
}

impl RequestUsage {
    pub(super) fn replay_only(&self) -> bool {
        self.replay_session.is_some()
    }

    // Never restart a partial sum after a gap, changed identity scope or failed write.
    fn fallback(&mut self) -> Option<ThreadUsage> {
        self.raw_only = true;
        self.replay_session = None;
        self.acp = None;
        None
    }

    fn aggregate(
        &mut self,
        inserted: Option<bool>,
        session: Option<String>,
        tokens: &CanonicalTokens,
    ) -> Option<ThreadUsage> {
        if self.raw_only || inserted.is_none() || (inserted == Some(false) && self.acp.is_none()) {
            return self.fallback();
        }
        if inserted == Some(true) {
            self.replay_session = None;
            let totals = self.acp.get_or_insert_with(|| AcpTotals {
                session,
                ..Default::default()
            });
            totals.add(tokens);
        }
        self.acp.as_ref().map(AcpTotals::summary)
    }

    fn finish_request(
        &mut self,
        pending: Option<&PendingRequest>,
        inserted: Option<bool>,
    ) -> Option<ThreadUsage> {
        let Some(pending) = pending else {
            return self.acp.as_ref().map(AcpTotals::summary);
        };
        if inserted.is_some() {
            self.usage_sequence = self.usage_sequence.saturating_add(1);
            self.last_usage_fingerprint = Some(pending.fingerprint.clone());
        }
        if inserted == Some(false) && pending.prior {
            self.replay_session = pending.row.session.clone();
            return None;
        }
        self.aggregate(inserted, pending.row.session.clone(), &pending.tokens)
    }

    /// Stage the running total until SQLite confirms that every part of the reading committed.
    pub(super) fn record_stream(
        &mut self,
        runs: &RunManager,
        thread: &Thread,
        scope: &RunScope,
        usage: &ThreadUsage,
        activity: &str,
        gauge: Option<&ThreadUsage>,
    ) -> Result<()> {
        use crate::store::RunUsageUpdate;
        use std::borrow::Cow;

        let was_replay = self.replay_only();
        let mut next = self.clone();
        let pending = next.prepare(runs, thread, scope, usage, activity);
        runs.store.record_stream_usage(
            &scope.run_id,
            pending.as_ref().map(|p| &p.row),
            gauge,
            |inserted| {
                let summary = next.finish_request(pending.as_ref(), inserted);
                if next.replay_only() {
                    // Context can arrive before a replay is identified. Only clear that
                    // provisional reading, never a billable total already on the run.
                    if !was_replay && gauge.is_none() {
                        return RunUsageUpdate::ClearIf(|stored| {
                            crate::agents::usage::provider_usage::is_context_reading(&stored.raw)
                        });
                    }
                    return RunUsageUpdate::Keep;
                }
                RunUsageUpdate::Set(summary.map_or(Cow::Borrowed(usage), Cow::Owned))
            },
        )?;
        *self = next;
        Ok(())
    }

    /// Records the provider's own usage for this call in the request-level ledger, so a live
    /// run has the same identity, canonical counters, dedupe and cost evidence as imported rows.
    /// Context-occupancy readings and compaction snapshots never add billable evidence; a repeat
    /// of the same terminal reading inside one run is skipped.
    fn prepare(
        &mut self,
        runs: &RunManager,
        thread: &Thread,
        scope: &RunScope,
        usage: &ThreadUsage,
        activity: &str,
    ) -> Option<PendingRequest> {
        if usage.raw.get("runSummaryOnly").and_then(Value::as_bool) == Some(true) {
            let _ = self.fallback();
            return None;
        }
        let provider = Provider::from_harness(&scope.family);
        let Some(parsed) = parse_usage(provider, &usage.raw) else {
            if usage.total_tokens.is_some() {
                let _ = self.fallback();
                return None;
            }
            return None;
        };
        if parsed.operation != "billable" {
            // A later occupancy reading belongs to the composer, not the run total.
            return None;
        }
        let request_id = raw_request_id(&usage.raw);
        let session = runs.store.run_usage_session(&scope.run_id);
        let identified = session.is_ok()
            && provider == Provider::Acp
            && activity == "user"
            && usage.raw.get("sessionUpdate").and_then(Value::as_str) == Some("usage_update")
            && request_id.is_some()
            && parsed.semantics == "increment"
            && parsed.tokens.total().is_some()
            && (parsed.tokens.total_only.is_some() || has_output(&usage.raw));
        let session = session.ok().flatten();
        if !identified
            || (self.replay_only() && self.replay_session != session)
            || self.acp.as_ref().is_some_and(|sum| {
                sum.session != session
                    || sum.input.is_some() != parsed.tokens.effective_input().is_some()
                    || sum.read.is_some() != parsed.tokens.cache_read.is_some()
                    || sum.write.is_some() != parsed.tokens.cache_write.is_some()
            })
        {
            let _ = self.fallback();
        }
        let fingerprint = match &request_id {
            Some(id) if provider == Provider::Acp => {
                format!("id:{session:?}:{id}:{:?}", parsed.tokens)
            }
            Some(id) => format!("id:{id}"),
            None => format!("{}:{:?}", parsed.semantics, parsed.tokens),
        };
        if self.last_usage_fingerprint.as_deref() == Some(fingerprint.as_str()) {
            return None;
        }
        let sequence = self.usage_sequence;
        let context = runs
            .store
            .run_usage_context(&scope.run_id)
            .ok()
            .flatten()
            .unwrap_or_default();
        let bot = runs
            .store
            .crew_task_for_worker(&thread.id)
            .ok()
            .flatten()
            .map(|(_, run)| run.member);
        let overlap = if is_history_engine(&scope.family) && scope.engine == scope.family {
            Some("included_in_history".to_owned())
        } else {
            None
        };
        let evidence = if parsed.semantics == "cumulative" {
            "stream_final"
        } else {
            "provider_response"
        };
        let identity = RequestIdentity {
            request_key: None,
            workspace: Some(scope.project_id.clone()),
            account: scope.engine.clone(),
            harness: scope.family.clone(),
            backend: context.backend.clone(),
            endpoint: context.endpoint.clone(),
            runtime_version: context.runtime_version.clone(),
            session,
            run: Some(scope.run_id.clone()),
            bot,
            attempt: 0,
            request_id,
            sequence,
            at: crate::util::now(),
            day: String::new(),
            evidence: evidence.to_owned(),
            activity: activity.to_owned(),
            model: context.model.clone(),
            tier: None,
            semantics: None,
            operation: None,
            reported_cost: None,
            reported_currency: None,
            parent_key: None,
            overlap,
        };
        let row = ledger_request_from_parsed(&identity, provider, &parsed);
        // Resolve replay metadata before entering the serialized writer.
        let prior = !self.raw_only && self.acp.is_none() && prior_live_request(runs, thread, &row);
        Some(PendingRequest {
            row,
            fingerprint,
            tokens: parsed.tokens,
            prior,
        })
    }
}

#[cfg(test)]
#[test]
fn failed_ledger_or_replay_without_a_baseline_never_starts_a_partial_sum() {
    let tokens = CanonicalTokens {
        total_only: Some(42),
        ..Default::default()
    };
    for inserted in [None, Some(false)] {
        let mut requests = RequestUsage::default();
        if inserted.is_none() {
            assert!(requests.aggregate(Some(true), None, &tokens).is_some());
        }
        assert!(requests.aggregate(inserted, None, &tokens).is_none());
        assert!(requests.aggregate(Some(true), None, &tokens).is_none());
    }
}
