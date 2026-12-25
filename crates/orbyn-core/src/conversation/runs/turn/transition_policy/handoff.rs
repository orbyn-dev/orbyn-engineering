//! Watermark persistence and `RunManager` turn transition wiring.

use std::path::PathBuf;

use orbyn_contracts::{
    AgUiEvent, ContextHandoff, ContextHandoffStrategy, HandoffStatus, HistoricalItem,
    ModelSelection, ProviderThreadSessionWatermark, Thread,
};
use serde_json::{Value, json};

use super::{
    DEFAULT_HANDOFF_BUDGET_CHARS, DEFAULT_HANDOFF_TOKEN_BUDGET, HandoffPayload,
    ProviderSessionTransition, ProviderTransitionCapabilities, TransitionInput,
    build_delta_handoff_items, build_delta_handoff_with_omissions, decide_session_transition,
    render_handoff_for_driver, render_summary_text,
};
use crate::agents::driver::{EngineDriver, RunKind, StructuredHistoricalMessage};
use crate::agents::engines::warm::WarmEntry;
use crate::agents::selection;
use crate::conversation::runs::RunManager;
use crate::error::{CoreError, Result};
use crate::governance::approvals::RunScope;
use crate::store::Store;
use crate::util::{new_id, now};

/// Records the established provider session id on the thread/engine watermark without
/// advancing `last_seen_seq` past an in-progress turn.
pub(in crate::conversation::runs::turn) fn record_session_watermark(
    store: &Store,
    thread_id: &str,
    engine: &str,
    session: &str,
) {
    let prev = store
        .provider_session_watermark(thread_id, engine)
        .ok()
        .flatten();
    if prev.as_ref().and_then(|w| w.engine_session.as_deref()) == Some(session) {
        return;
    }
    if let Err(error) = store.upsert_provider_session_watermark(&ProviderThreadSessionWatermark {
        thread_id: thread_id.to_owned(),
        engine: engine.to_owned(),
        engine_session: Some(session.to_owned()),
        last_seen_run_ordinal: prev.as_ref().map_or(0, |w| w.last_seen_run_ordinal),
        last_seen_seq: prev.as_ref().map_or(0, |w| w.last_seen_seq),
        last_used_tokens: prev.as_ref().and_then(|w| w.last_used_tokens),
        last_max_tokens: prev.as_ref().and_then(|w| w.last_max_tokens),
        auto_compact_threshold: prev.as_ref().and_then(|w| w.auto_compact_threshold),
        updated_at: String::new(),
    }) {
        tracing::debug!(%error, %thread_id, %engine, "could not record provider session watermark");
    }
}

/// Updates the per-provider session watermark when a turn completes.
pub(in crate::conversation::runs::turn) fn record_completed_watermark(
    store: &Store,
    thread: &Thread,
    scope: &RunScope,
) {
    if !store.run_owns_engine(&scope.run_id).unwrap_or(false) {
        return;
    }
    let prev = store
        .provider_session_watermark(&thread.id, &scope.engine)
        .ok()
        .flatten();
    let latest_seq = store.latest_seq(&thread.id).unwrap_or(0);
    let session = store
        .run_engine_session(&scope.run_id)
        .ok()
        .flatten()
        .or_else(|| prev.as_ref().and_then(|w| w.engine_session.clone()));
    let usage = store.usage(&thread.id).ok().flatten();
    if let Err(error) = store.upsert_provider_session_watermark(&ProviderThreadSessionWatermark {
        thread_id: thread.id.clone(),
        engine: scope.engine.clone(),
        engine_session: session,
        last_seen_run_ordinal: prev
            .as_ref()
            .map_or(1, |w| w.last_seen_run_ordinal.saturating_add(1)),
        last_seen_seq: latest_seq.max(prev.as_ref().map_or(0, |w| w.last_seen_seq)),
        last_used_tokens: usage
            .as_ref()
            .and_then(|u| u.total_tokens)
            .or_else(|| prev.as_ref().and_then(|w| w.last_used_tokens)),
        last_max_tokens: usage
            .as_ref()
            .and_then(|u| u.context_window)
            .or_else(|| prev.as_ref().and_then(|w| w.last_max_tokens)),
        auto_compact_threshold: prev.as_ref().and_then(|w| w.auto_compact_threshold),
        updated_at: String::new(),
    }) {
        tracing::debug!(%error, thread = %thread.id, engine = %scope.engine, "could not record completed watermark");
    }
}

fn run_engine(store: &Store, run_id: &str) -> Option<String> {
    store
        .reader()
        .query_row("SELECT engine FROM runs WHERE id = ?1", [run_id], |row| {
            row.get::<_, String>(0)
        })
        .ok()
}

pub(super) fn last_model_for_engine(
    store: &Store,
    thread_id: &str,
    engine: &str,
) -> Option<Option<String>> {
    let conn = store.reader();
    if let Ok(model) = conn.query_row(
        "SELECT ruc.model
         FROM runs r
         JOIN run_usage_context ruc ON ruc.run_id = r.id
         WHERE r.thread_id = ?1
           AND r.engine = ?2
           AND r.state = 'completed'
         ORDER BY r.rowid DESC
         LIMIT 1",
        rusqlite::params![thread_id, engine],
        |row| row.get::<_, Option<String>>(0),
    ) {
        return Some(model);
    }
    let mut stmt = conn
        .prepare(
            "SELECT te.event, te.run_id
             FROM thread_events te
             WHERE te.thread_id = ?1
               AND json_extract(te.event, '$.type') = 'CUSTOM'
               AND json_extract(te.event, '$.name') = 'engine.selection'
             ORDER BY te.seq DESC",
        )
        .ok()?;
    let rows = stmt
        .query_map([thread_id], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
        })
        .ok()?;
    for row in rows.flatten() {
        let Some(run_id) = row.1.as_deref() else {
            continue;
        };
        if run_engine(store, run_id).as_deref() == Some(engine)
            && let Ok(event) = serde_json::from_str::<AgUiEvent>(&row.0)
            && let AgUiEvent::Custom { value, .. } = event
        {
            return Some(
                value
                    .get("model")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            );
        }
    }
    None
}

struct LedgerEntry<'a> {
    thread_id: &'a str,
    source_engine: Option<String>,
    target_engine: &'a str,
    strategy: ContextHandoffStrategy,
    through_seq: i64,
    summary_text: String,
    included_items: Vec<HistoricalItem>,
    omitted_item_ids: Vec<String>,
}

fn persist_handoff_ledger(store: &Store, entry: LedgerEntry<'_>) {
    let estimated_tokens = (entry.summary_text.chars().count() as u64).div_ceil(4);
    let omitted_count = entry.omitted_item_ids.len() as u64;
    let record = ContextHandoff {
        id: new_id(),
        thread_id: entry.thread_id.to_owned(),
        source_engine: entry.source_engine,
        target_engine: Some(entry.target_engine.to_owned()),
        strategy: entry.strategy,
        status: HandoffStatus::Ready,
        through_seq: entry.through_seq,
        summary_text: entry.summary_text,
        included_items: entry.included_items,
        omitted_item_ids: entry.omitted_item_ids,
        omitted_count,
        estimated_tokens,
        token_budget: DEFAULT_HANDOFF_TOKEN_BUDGET,
        created_at: now(),
        consumed_at: None,
        consumed_by_run_id: None,
    };
    if let Err(error) = store.create_context_handoff(&record) {
        tracing::debug!(%error, thread_id = %entry.thread_id, "could not persist structured context handoff");
    }
}

impl RunManager {
    fn mask_handoff_items(&self, project_id: &str, items: &mut [HistoricalItem]) -> Result<()> {
        for item in items {
            item.text = self.mask_for_engine(project_id, &item.text)?;
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::conversation::runs::turn) fn resolve_turn_transition(
        &self,
        thread: &Thread,
        driver: &dyn EngineDriver,
        scope: &RunScope,
        chosen: &ModelSelection,
        kind: &RunKind,
        retry: bool,
        warm: &mut Option<WarmEntry>,
        resume: &mut Option<String>,
        handoff: &mut Option<String>,
    ) -> Result<Option<Vec<StructuredHistoricalMessage>>> {
        if !self.store.run_owns_engine(&scope.run_id)? {
            return Ok(None);
        }
        let family = driver.family();
        let capabilities = ProviderTransitionCapabilities::for_driver(driver);
        let source_engine = if retry {
            Some(scope.engine.clone())
        } else {
            self.store
                .previous_run(&thread.id, &scope.run_id)?
                .and_then(|id| run_engine(&self.store, &id))
        };
        let previous_model = self.store.last_session_model(&thread.id)?;
        let target_watermark = self
            .store
            .provider_session_watermark(&thread.id, &thread.engine)?;
        let latest_seq = self.store.latest_seq(&thread.id)?;
        let excluded = [scope.run_id.clone()];
        let effective_events = self
            .store
            .effective_handoff_events(&thread.id, latest_seq, &excluded)?;
        let all_items = build_delta_handoff_items(&effective_events, None, 0);
        let current_through_seq = all_items.iter().map(|i| i.seq).max().unwrap_or(0);
        let engine_changed = source_engine
            .as_deref()
            .is_some_and(|src| src != thread.engine);

        let transition = decide_session_transition(&TransitionInput {
            thread_id: thread.id.clone(),
            source_engine: source_engine.clone(),
            target_engine: thread.engine.clone(),
            target_family: family,
            current_session: resume.clone(),
            has_warm_process: warm.is_some(),
            previous_model: previous_model.clone(),
            target_model: chosen.model.clone(),
            pending_handoff: handoff.clone(),
            target_watermark: target_watermark.clone(),
            current_through_seq,
            is_retry: retry,
            session_lost: retry,
            is_compact: *kind == RunKind::Compact,
            require_resume: false,
            capabilities,
        });

        match transition {
            ProviderSessionTransition::Reject { reason } => Err(CoreError::Invalid(reason)),
            ProviderSessionTransition::Reuse
            | ProviderSessionTransition::SwitchModelInSession { .. } => Ok(None),
            ProviderSessionTransition::RestartAndResume { engine_session } => {
                *warm = None;
                *resume = Some(engine_session);
                if engine_changed {
                    *handoff = None;
                }
                Ok(None)
            }
            ProviderSessionTransition::CreateWithHandoff {
                strategy: ContextHandoffStrategy::DeltaSinceTargetLastSeen,
                delta_after_seq,
            } => {
                let model_compatible_for_resume = capabilities.supports_in_session_model_switch
                    || last_model_for_engine(&self.store, &thread.id, &thread.engine).is_none_or(
                        |prev| {
                            selection::explicit_model(prev.as_deref())
                                == selection::explicit_model(chosen.model.as_deref())
                        },
                    );
                let can_resume_prior = resume.is_none()
                    && !retry
                    && *kind == RunKind::Turn
                    && capabilities.supports_resume
                    && model_compatible_for_resume;
                if can_resume_prior
                    && let Some(wm) = &target_watermark
                    && let Some(prior_session) = &wm.engine_session
                {
                    *resume = Some(prior_session.clone());
                }
                let effective_after = if resume.is_none() {
                    None
                } else {
                    delta_after_seq
                };
                let effective_strategy = if effective_after.is_some() {
                    ContextHandoffStrategy::DeltaSinceTargetLastSeen
                } else {
                    ContextHandoffStrategy::FullThreadSummary
                };
                let (mut items, omitted_item_ids) = build_delta_handoff_with_omissions(
                    &effective_events,
                    effective_after,
                    DEFAULT_HANDOFF_BUDGET_CHARS,
                );
                if items.is_empty() {
                    if !all_items.is_empty() {
                        *handoff = None;
                    }
                    return Ok(None);
                }
                self.mask_handoff_items(&thread.project_id, &mut items)?;
                let summary = render_summary_text(&items);
                persist_handoff_ledger(
                    &self.store,
                    LedgerEntry {
                        thread_id: &thread.id,
                        source_engine,
                        target_engine: &thread.engine,
                        strategy: effective_strategy,
                        through_seq: current_through_seq,
                        summary_text: summary.clone(),
                        included_items: items.clone(),
                        omitted_item_ids,
                    },
                );
                match render_handoff_for_driver(&capabilities, &items) {
                    HandoffPayload::NativeMessages(messages) => {
                        *handoff = Some(summary);
                        Ok(Some(messages))
                    }
                    HandoffPayload::AttributedText(text) => {
                        *handoff = Some(text);
                        Ok(None)
                    }
                }
            }
            ProviderSessionTransition::CreateWithHandoff { strategy, .. } => {
                let model_changed = previous_model.as_ref().is_some_and(|prev| {
                    selection::explicit_model(prev.as_deref())
                        != selection::explicit_model(chosen.model.as_deref())
                });
                let rotated_for_model = !engine_changed
                    && model_changed
                    && resume.is_some()
                    && !retry
                    && *kind == RunKind::Turn
                    && !capabilities.supports_in_session_model_switch;
                if rotated_for_model {
                    let from_model = previous_model.flatten();
                    let rotated = self.reset_session_with_handoff(
                        thread,
                        &scope.run_id,
                        "engine.session_rotated",
                        json!({
                            "reason": "model_changed",
                            "from": from_model,
                            "to": chosen.model,
                        }),
                    )?;
                    *warm = None;
                    *resume = None;
                    *handoff = Some(rotated);
                }

                if (engine_changed || rotated_for_model) && !all_items.is_empty() {
                    let (mut items, omitted_item_ids) = build_delta_handoff_with_omissions(
                        &effective_events,
                        None,
                        DEFAULT_HANDOFF_BUDGET_CHARS,
                    );
                    if items.is_empty() {
                        return Ok(None);
                    }
                    self.mask_handoff_items(&thread.project_id, &mut items)?;
                    let summary = render_summary_text(&items);
                    persist_handoff_ledger(
                        &self.store,
                        LedgerEntry {
                            thread_id: &thread.id,
                            source_engine,
                            target_engine: &thread.engine,
                            strategy,
                            through_seq: current_through_seq,
                            summary_text: summary.clone(),
                            included_items: items.clone(),
                            omitted_item_ids,
                        },
                    );
                    match render_handoff_for_driver(&capabilities, &items) {
                        HandoffPayload::NativeMessages(messages) => {
                            if !rotated_for_model {
                                *handoff = Some(summary);
                            }
                            Ok(Some(messages))
                        }
                        HandoffPayload::AttributedText(text) => {
                            *handoff = Some(text);
                            Ok(None)
                        }
                    }
                } else {
                    Ok(None)
                }
            }
        }
    }

    /// Resolves provider session transition / delta handoff and then runs the
    /// pre-turn overflow rotation check so both Phase 3 and Phase 6 compose cleanly.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::conversation::runs::turn) async fn prepare_turn_session(
        &self,
        thread: &Thread,
        driver: &dyn EngineDriver,
        scope: &RunScope,
        chosen: &ModelSelection,
        kind: &RunKind,
        retry: bool,
        prompt_text: &str,
        files: &[PathBuf],
        warm: &mut Option<WarmEntry>,
        resume: &mut Option<String>,
        handoff: &mut Option<String>,
    ) -> Result<Option<Vec<StructuredHistoricalMessage>>> {
        let mut native_handoff = self.resolve_turn_transition(
            thread, driver, scope, chosen, kind, retry, warm, resume, handoff,
        )?;
        let had_resume = resume.is_some();
        self.prepare_pre_turn_rotation(
            thread,
            &scope.run_id,
            kind,
            retry,
            driver,
            chosen,
            prompt_text,
            files,
            warm,
            resume,
            handoff,
        )
        .await?;
        if had_resume && resume.is_none() && native_handoff.is_some() {
            native_handoff = None;
        }
        Ok(native_handoff)
    }
}
