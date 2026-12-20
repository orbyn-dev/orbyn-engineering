use super::*;
use crate::agents::usage::is_history_engine;
use crate::agents::usage::provider_usage::{CanonicalTokens, Provider, parse_usage};
use crate::agents::usage::requests::{RequestIdentity, ledger_request_from_parsed};

#[derive(Default)]
pub(in super::super) struct RequestUsage {
    usage_sequence: u32,
    last_usage_fingerprint: Option<String>,
    acp: Option<AcpTotals>,
    raw_only: bool,
}

// Only the ledger knows whether an identified update is new. Keep the running sum
// bounded, without another set of IDs or a scan of the session on every update.
#[derive(Default)]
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

impl RequestUsage {
    // Never restart a partial sum after a gap, changed identity scope or failed write.
    fn fallback(&mut self) -> Option<ThreadUsage> {
        self.raw_only = true;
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
            let totals = self.acp.get_or_insert_with(|| AcpTotals {
                session,
                ..Default::default()
            });
            totals.add(tokens);
        }
        self.acp.as_ref().map(AcpTotals::summary)
    }

    /// Records the provider's own usage for this call in the request-level ledger, so a live
    /// run has the same identity, canonical counters, dedupe and cost evidence as imported rows.
    /// Context-occupancy readings and compaction snapshots never add billable evidence; a repeat
    /// of the same terminal reading inside one run is skipped.
    pub(super) fn record(
        &mut self,
        runs: &RunManager,
        thread: &Thread,
        scope: &RunScope,
        usage: &ThreadUsage,
        activity: &str,
    ) -> Option<ThreadUsage> {
        if usage.raw.get("runSummaryOnly").and_then(Value::as_bool) == Some(true) {
            return self.fallback();
        }
        let provider = Provider::from_harness(&scope.family);
        let Some(parsed) = parse_usage(provider, &usage.raw) else {
            if usage.total_tokens.is_some() {
                return self.fallback();
            }
            return self.acp.as_ref().map(AcpTotals::summary);
        };
        if parsed.operation != "billable" {
            // A later occupancy reading belongs to the composer, not the run total.
            return self.acp.as_ref().map(AcpTotals::summary);
        }
        let request_id = raw_request_id(&usage.raw);
        let session = runs.store.run_usage_session(&scope.run_id);
        // The generic parser supplies zero for missing output. Preserve unknowns instead.
        let output_keys: &[&str] = if usage.raw.get("prompt_tokens").is_some() {
            &["completion_tokens", "output_tokens"]
        } else {
            &["outputTokens", "output_tokens", "output"]
        };
        let has_output = output_keys.iter().any(|key| usage.raw[*key].is_u64());
        let identified = session.is_ok()
            && provider == Provider::Acp
            && activity == "user"
            && usage.raw.get("sessionUpdate").and_then(Value::as_str) == Some("usage_update")
            && request_id.is_some()
            && parsed.semantics == "increment"
            && parsed.tokens.total().is_some()
            && (parsed.tokens.total_only.is_some() || has_output);
        let session = session.ok().flatten();
        if !identified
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
            Some(id) if provider == Provider::Acp => format!("id:{session:?}:{id}"),
            Some(id) => format!("id:{id}"),
            None => format!("{}:{:?}", parsed.semantics, parsed.tokens),
        };
        if self.last_usage_fingerprint.as_deref() == Some(fingerprint.as_str()) {
            return self.acp.as_ref().map(AcpTotals::summary);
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
        let inserted = runs
            .store
            .record_usage_request(&row)
            .map_err(|error| {
                tracing::debug!(%error, "could not record request usage");
            })
            .ok();
        if inserted.is_some() {
            self.usage_sequence = sequence.saturating_add(1);
            self.last_usage_fingerprint = Some(fingerprint);
        }
        self.aggregate(inserted, identity.session, &parsed.tokens)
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
