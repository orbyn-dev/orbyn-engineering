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

pub(super) enum PreparedUsage {
    Ready(Option<ThreadUsage>),
    Insert(
        Box<crate::store::NewUsageRequest>,
        CanonicalTokens,
        Option<String>,
        String,
        u32,
    ),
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

    /// Prepares one provider usage reading for single-transaction persistence.
    pub(super) fn prepare(
        &mut self,
        runs: &RunManager,
        thread: &Thread,
        scope: &RunScope,
        usage: &ThreadUsage,
        activity: &str,
    ) -> PreparedUsage {
        if usage.raw.get("runSummaryOnly").and_then(Value::as_bool) == Some(true) {
            return PreparedUsage::Ready(self.fallback());
        }
        let provider = Provider::from_harness(&scope.family);
        let Some(parsed) = parse_usage(provider, &usage.raw) else {
            return PreparedUsage::Ready(if usage.total_tokens.is_some() {
                self.fallback()
            } else {
                self.acp.as_ref().map(AcpTotals::summary)
            });
        };
        if parsed.operation != "billable" {
            // A later occupancy reading belongs to the composer, not the run total.
            return PreparedUsage::Ready(self.acp.as_ref().map(AcpTotals::summary));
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
            return PreparedUsage::Ready(self.acp.as_ref().map(AcpTotals::summary));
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
            session: session.clone(),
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
        PreparedUsage::Insert(
            Box::new(ledger_request_from_parsed(&identity, &parsed)),
            parsed.tokens,
            session,
            fingerprint,
            sequence,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn persist_usage(
        &mut self,
        runs: &RunManager,
        thread: &Thread,
        scope: &RunScope,
        usage: &ThreadUsage,
        activity: &str,
        thread_usage: Option<&ThreadUsage>,
        event: Option<&AgUiEvent>,
        gate: bool,
    ) -> crate::Result<bool> {
        use crate::store::{UsageLedgerWrite, UsageSnapshotWrite};
        let was_replay = self.replay_only();
        let mut base = self.clone();
        let prep = base.prepare(runs, thread, scope, usage, activity);
        let is_ctx: fn(&ThreadUsage) -> bool =
            |s| crate::agents::usage::provider_usage::is_context_reading(&s.raw);
        fn mk_sn<'a>(
            thread_usage: Option<&'a ThreadUsage>,
            run_usage: Option<&'a ThreadUsage>,
            event: Option<&'a AgUiEvent>,
            clear_if: Option<fn(&ThreadUsage) -> bool>,
        ) -> UsageSnapshotWrite<'a> {
            UsageSnapshotWrite {
                thread_usage,
                run_usage,
                event,
                clear_run_usage_if: clear_if,
            }
        }
        let clear = |st: &Self| (gate && st.replay_only() && !was_replay).then_some(is_ctx);
        if let PreparedUsage::Ready(sum) = prep {
            let ru = (!base.replay_only()).then(|| sum.unwrap_or_else(|| usage.clone()));
            let sn = mk_sn(thread_usage, ru.as_ref(), event, clear(&base));
            let (_, emitted) =
                runs.store
                    .record_usage_and_emit(&scope.run_id, None, &sn, None, None)?;
            *self = base;
            return Ok(emitted.is_some());
        }
        let PreparedUsage::Insert(row, tokens, session, fp, seq) = &prep else {
            unreachable!()
        };
        let prior = !base.raw_only && base.acp.is_none() && prior_live_request(runs, thread, row);
        let out = [(Some(true), false), (Some(false), prior), (None, false)].map(|(ins, pr)| {
            let mut st = base.clone();
            if ins.is_some() {
                st.usage_sequence = seq.saturating_add(1);
                st.last_usage_fingerprint = Some(fp.clone());
            }
            let sum = if ins == Some(false) && !st.raw_only && st.acp.is_none() && pr {
                st.replay_session = session.clone();
                None
            } else {
                st.aggregate(ins, session.clone(), tokens)
            };
            let ru = (!st.replay_only()).then(|| sum.unwrap_or_else(|| usage.clone()));
            (st, ru)
        });
        let snaps =
            [0, 1, 2].map(|i| mk_sn(thread_usage, out[i].1.as_ref(), event, clear(&out[i].0)));
        let (l, emitted) = runs.store.record_usage_and_emit(
            &scope.run_id,
            Some(row),
            &snaps[0],
            Some(&snaps[1]),
            Some(&snaps[2]),
        )?;
        let [ins, dup, err] = out.map(|(st, _)| st);
        *self = match l {
            UsageLedgerWrite::Inserted | UsageLedgerWrite::Skipped => ins,
            UsageLedgerWrite::Duplicate => dup,
            UsageLedgerWrite::Failed => err,
        };
        Ok(emitted.is_some())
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
