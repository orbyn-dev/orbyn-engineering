//! Restart reconciliation (`StepReceiptCoordinator`) and usage/unknown-price
//! fail-closed conformance operations.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use orbyn_harness::{
    BudgetStopReason, CacheInputAccounting, HostPort, NormalizedUsage, PriceCard, ProviderProtocol,
    ReconciliationAction, RunBudgetLimits, RunBudgetTracker, StepReceiptKey, StepReceiptState,
    ToolOutcome, ToolProposal, TurnOutcome,
};
use orbyn_store::{Admission, NewProject, NewThread, Store};
use tokio_util::sync::CancellationToken;

use crate::agents::driver::harness::StepReceiptCoordinator;

use super::ConformanceProfileKind;
use super::fixture::{self, FixtureServer};
use super::runner::{RecordingHost, run_turn_collect, setup_profile, turn_input};

struct ConformanceTempDir(PathBuf);

impl ConformanceTempDir {
    fn new() -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!(
            "orbyn-harness-conformance-{}",
            ulid::Ulid::generate()
        ));
        std::fs::create_dir_all(&path).map_err(|e| format!("temp dir failed: {e}"))?;
        Ok(Self(path))
    }
}

impl Drop for ConformanceTempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct CrashOnDispatchHost {
    coord: StepReceiptCoordinator,
    run_id: String,
    cancel: CancellationToken,
    recorded_error: Mutex<Option<String>>,
}

#[async_trait]
impl HostPort for CrashOnDispatchHost {
    async fn execute_tool(&self, p: ToolProposal, _cancel: CancellationToken) -> ToolOutcome {
        let key = StepReceiptKey {
            run_id: self.run_id.clone(),
            step_index: 0,
            call_id: p.call_id.clone(),
        };
        let res = self
            .coord
            .persist_intent(key.clone(), &p.name, &p.arguments, 1, Some("rev-0".into()))
            .and_then(|i| self.coord.mark_dispatched(&key, &i.request_digest));
        if let Err(err) = res
            && let Ok(mut g) = self.recorded_error.lock()
        {
            *g = Some(format!("receipt dispatch failed: {err}"));
        }
        self.cancel.cancel();
        ToolOutcome::Cancelled
    }
}

pub(super) async fn op_restart_reconciliation(kind: ConformanceProfileKind) -> Result<(), String> {
    let srv = FixtureServer::start(move |_, _| fixture::single_write_tool_call(kind)).await?;
    let (_, _, transport) = setup_profile(kind, &srv)?;
    let temp_dir = ConformanceTempDir::new()?;
    let db_path = temp_dir.0.join("conformance.sqlite3");
    let map_e = |e: crate::error::CoreError| e.to_string();

    let store = Arc::new(Store::open(&db_path, "conformance-epoch-1").map_err(map_e)?);
    let project = store
        .add_project(NewProject {
            path: "/conformance-repo",
            name: "conformance-repo",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .map_err(map_e)?;
    store
        .trust_project(&project.id, "conformance")
        .map_err(map_e)?;
    let thread = store
        .create_thread(NewThread {
            project_id: project.id,
            title: "conformance-restart".into(),
            engine: "codex".into(),
            model: None,
            cwd: "/conformance-repo".into(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .map_err(map_e)?;
    let run = store
        .admit_run(Admission {
            thread_id: &thread.id,
            prompt: "write out.txt",
            actor: "conformance",
        })
        .map_err(map_e)?;
    store
        .mark_starting(&run.id)
        .and_then(|_| store.mark_running(&run.id))
        .map_err(map_e)?;

    let coord = StepReceiptCoordinator::new(Arc::clone(&store));
    let cancel = CancellationToken::new();
    let crash_host = Arc::new(CrashOnDispatchHost {
        coord: coord.clone(),
        run_id: run.id.clone(),
        cancel: cancel.clone(),
        recorded_error: Mutex::new(None),
    });
    let _ = run_turn_collect(
        &transport,
        Arc::clone(&crash_host) as Arc<dyn HostPort>,
        turn_input(&run.id, "write out.txt"),
        cancel,
    )
    .await;
    if let Ok(g) = crash_host.recorded_error.lock()
        && let Some(err) = g.as_ref()
    {
        return Err(err.clone());
    }
    drop((crash_host, coord, store));

    let reopened = Arc::new(Store::open(&db_path, "conformance-epoch-2").map_err(map_e)?);
    let reopened_coord = StepReceiptCoordinator::new(reopened);
    let actions = reopened_coord
        .reconcile_run(&run.id)
        .map_err(|e| e.to_string())?;
    let receipts = reopened_coord
        .list_receipts(&run.id)
        .map_err(|e| e.to_string())?;
    if receipts.len() != 1 || receipts[0].state != StepReceiptState::Unknown {
        return Err(format!("expected 1 Unknown receipt, got {receipts:?}"));
    }
    if !matches!(actions.as_slice(), [ReconciliationAction::HoldUnknown(_)]) {
        return Err(format!("expected HoldUnknown action, got {actions:?}"));
    }
    Ok(())
}

pub(super) async fn op_usage_and_unknown_price(kind: ConformanceProfileKind) -> Result<(), String> {
    let srv = FixtureServer::start(move |_, _| fixture::usage_turn(kind)).await?;
    let (_, _, transport) = setup_profile(kind, &srv)?;
    let host = Arc::new(RecordingHost::default()) as Arc<dyn HostPort>;
    let (_, outcome) = run_turn_collect(
        &transport,
        host,
        turn_input("usage", "measure"),
        CancellationToken::new(),
    )
    .await;
    if outcome != Some(TurnOutcome::Completed) {
        return Err(format!("usage turn did not complete: {outcome:?}"));
    }
    let delta = transport
        .last_usage_delta()
        .ok_or_else(|| "no usage delta".to_owned())?;

    let card = |i, o, cr, cw, reas, acct| PriceCard {
        input_usd_per_million: Some(i),
        output_usd_per_million: Some(o),
        cached_read_usd_per_million: Some(cr),
        cache_write_usd_per_million: cw,
        reasoning_usd_per_million: reas,
        cache_input_accounting: acct,
        price_source: Some("conformance-fixture".into()),
        currency: Some("USD".into()),
        price_effective_date: Some("2026-01-01".into()),
    };
    let (pricing, expected_cost, expected_total) = match kind.protocol() {
        ProviderProtocol::AnthropicMessages => (
            card(
                3.0,
                15.0,
                0.3,
                Some(3.75),
                None,
                CacheInputAccounting::ExclusiveOfInput,
            ),
            0.001284_f64,
            290_u64,
        ),
        ProviderProtocol::OpenAiChatCompletions | ProviderProtocol::OpenAiResponses => (
            card(
                2.0,
                8.0,
                0.5,
                None,
                Some(12.0),
                CacheInputAccounting::InclusiveOfInput,
            ),
            0.00076_f64,
            250_u64,
        ),
    };

    let mut normalized = NormalizedUsage::default();
    normalized.merge_turn_usage_with_accounting(&delta, pricing.cache_input_accounting);
    if normalized.total_tokens != Some(expected_total) {
        return Err(format!(
            "expected total_tokens={expected_total}, got {:?}",
            normalized.total_tokens
        ));
    }
    let cost = normalized
        .apply_pricing(&pricing)
        .ok_or_else(|| "cost not computable".to_owned())?;
    if (cost - expected_cost).abs() > 1e-9 {
        return Err(format!(
            "cost mismatch: expected {expected_cost}, got {cost}"
        ));
    }
    let mut tracker = RunBudgetTracker::new(RunBudgetLimits {
        max_spend_usd: Some(1.0),
        ..Default::default()
    });
    let stop = tracker.record_usage(&delta, None);
    if stop != Some(BudgetStopReason::UnknownPriceCannotSatisfyCap) {
        return Err(format!("unknown price did not fail closed: got {stop:?}"));
    }
    Ok(())
}
