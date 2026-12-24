use std::collections::BTreeSet;
use std::sync::Arc;

use orbyn_contracts::{
    ContextHandoff, ContextHandoffStrategy, HistoricalItemKind, RunState, ThreadChannelState,
};

use super::restore::{
    extract_thread_items, latest_crew_handoff, make_historical_item, scrub_text,
    truncate_utf8_prefix,
};
use crate::app::Core;
use crate::conversation::runs::overflow_rotation::pack_and_save_handoff;
use crate::crew::channel_runner::wake_observation::{PendingWakeObservation, edge_for_ready_wake};
use crate::crew::channel_wake::{
    BotWakeOutcome, DEFAULT_MAX_CONSECUTIVE_WAKES, WakeTransition, save_wake_snapshot,
};
use crate::crew::guard::{find_secret, redact};
use crate::crew::profile::ProjectCrewStore;
use crate::error::CoreError;
use crate::store::Store;

/// Serializes the Chief-of-Staff wake settlement path. Two bots in a batch can settle
/// concurrently on separate tasks; the batch decision (pending results, goal-progress wake,
/// or an idle-goal follow-up) and the enqueue it decides on must not interleave, or an idle
/// follow-up can be enqueued before the batch's own results note is queued.
static WAKE_SETTLE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

impl Core {
    /// Order 4 F1: enqueues a pre-observed CI-recheck wake. The caller already ran the gate probe
    /// and set the closed suppression decision on `observation`; this commits that exact
    /// observation once instead of probing a second time. Other edges keep `enqueue_for_lead_wake`.
    pub(in crate::crew) fn enqueue_for_lead_wake_observed(
        &self,
        lead_thread_id: &str,
        text: &str,
        observation: PendingWakeObservation,
    ) -> crate::error::Result<()> {
        if self.crew_background_lead(lead_thread_id) {
            return Err(CoreError::CrewTaskBusy(
                "A background run's lead thread takes no messages.".into(),
            ));
        }
        let enriched = self.enrich_cos_escalation_prompt(lead_thread_id, text, &[]);
        let result = self.runs.enqueue_crew_note(lead_thread_id, &enriched, &[]);
        self.commit_wake_observation(observation, result.is_ok());
        result.map(|_| ())
    }

    pub(super) fn persist_crew_wake_state(&self) {
        let _persist = self
            .crew
            .wake_persist_lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let snapshot = {
            let reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.wake.snapshot()
        };
        save_wake_snapshot(&self.store, &snapshot);
    }

    pub(super) fn max_consecutive_wakes_for_project(&self, project_id: &str) -> u32 {
        ProjectCrewStore::new(self.store.clone())
            .profile(project_id)
            .ok()
            .map(|p| p.effective_chief_wake_ceiling())
            .filter(|b| *b > 0)
            .unwrap_or(DEFAULT_MAX_CONSECUTIVE_WAKES)
    }

    pub(super) fn enqueue_cos_wake_if_ready(
        self: &Arc<Self>,
        parent_thread_id: &str,
        transition: WakeTransition,
    ) {
        if let Some(ready) = transition.ready {
            if self
                .store
                .thread(parent_thread_id)
                .ok()
                .is_some_and(|t| self.is_solo_thread(&t))
            {
                self.persist_crew_wake_state();
                return;
            }
            // A pause holds the next wave. The durable attempt history already has
            // these results, and a person's Resume will give the lead a fresh turn.
            let mut goal_prompt = None;
            let paused = match self.store.crew_goal(parent_thread_id) {
                Ok(Some(goal)) if ready.includes_goal(&goal) => {
                    goal_prompt = Some(format!(
                        "<crew-goal-wake id=\"{}\"/>\n{}",
                        goal.id, ready.prompt
                    ));
                    goal.state != "active"
                }
                // A partial batch belongs only to the goal that unlocked it. A
                // replacement goal must never inherit an ordinary untagged wake.
                Ok(_) => ready.partial,
                Err(error) => {
                    tracing::warn!(%error, parent = %parent_thread_id, "could not confirm lead eligibility for a Crew wake");
                    true
                }
            };
            if paused {
                self.persist_crew_wake_state();
                return;
            }
            // Save consumed results before enqueue. If this process stops between
            // these writes, the pending sibling still wakes the lead with goal status.
            if ready.partial {
                self.persist_crew_wake_state();
            }
            let observation =
                self.observe_wake_before(parent_thread_id, edge_for_ready_wake(&ready));
            let base_prompt = goal_prompt.as_deref().unwrap_or(&ready.prompt);
            let worker_threads = self.escalation_worker_threads(parent_thread_id, ready.outcomes());
            let enriched_prompt = if worker_threads.is_empty()
                && ready.outcomes().iter().all(|o| o.status == "Done")
            {
                base_prompt.to_owned()
            } else {
                self.enrich_cos_escalation_prompt(parent_thread_id, base_prompt, &worker_threads)
            };
            let enqueue_result =
                self.runs
                    .enqueue_crew_note(parent_thread_id, &enriched_prompt, &[]);
            self.commit_wake_observation(observation, enqueue_result.is_ok());
            if let Err(err) = enqueue_result {
                tracing::warn!(
                    %err,
                    parent = %parent_thread_id,
                    "could not enqueue Chief of Staff auto-wake note; rolling back wake budget"
                );
                let keep_batch = !matches!(err, CoreError::ThreadArchived | CoreError::NotFound(_));
                let mut reg = self
                    .crew
                    .channel_runs
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                reg.wake
                    .rollback_failed_wake(parent_thread_id, ready, keep_batch);
                drop(reg);
                self.pause_current_goal(
                    parent_thread_id,
                    "The lead could not receive the worker results. Resume after checking the thread.",
                );
            } else if ready.partial {
                return;
            }
            self.persist_crew_wake_state();
        } else if transition.changed {
            self.persist_crew_wake_state();
        }
    }

    // A worker can finish before or after its parent turn. Recheck readiness from
    // durable goal evidence after either transition, outside the channel lock.
    fn release_ready_goal_work(&self, thread: &str, transition: &mut WakeTransition, cap: u32) {
        if transition.changed
            && transition.ready.is_none()
            && let Ok(Some(goal)) = self.store.crew_goal(thread)
        {
            transition.ready = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .wake
                .take_goal_progress(thread, &goal, cap);
        }
    }

    pub(super) fn record_cos_wake_outcome(
        self: &Arc<Self>,
        parent_thread_id: &str,
        project_id: &str,
        outcome: BotWakeOutcome,
    ) {
        let _settle = WAKE_SETTLE_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if outcome.status != "Done" {
            let state = if outcome.status == "Stopped" {
                "cancelled"
            } else {
                "failed"
            };
            let evidence = [outcome.error.as_deref(), outcome.summary.as_deref()]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join("\n");
            self.record_goal_outcome(parent_thread_id, &outcome.task_id, state, Some(&evidence));
            self.crew.channels.notify_goal(parent_thread_id);
        }
        let cap = self.max_consecutive_wakes_for_project(project_id);
        let mut transition = {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.wake.on_bot_settled(parent_thread_id, outcome, cap)
        };
        self.release_ready_goal_work(parent_thread_id, &mut transition, cap);
        let no_wake = transition.changed && transition.ready.is_none();
        self.enqueue_cos_wake_if_ready(parent_thread_id, transition);
        if no_wake {
            self.check_idle_goal(parent_thread_id, cap);
        }
    }

    pub(super) fn crew_parent_run_ended(self: &Arc<Self>, thread_id: &str, run_id: &str) {
        {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.cos_edited_files.remove(run_id);
        }
        if self.is_channel_bot_thread(thread_id) {
            return;
        }
        let Ok(thread) = self.store.thread(thread_id) else {
            return;
        };
        // Planning can finish without any tool call. The run's closing transaction
        // records this failure, so explicitly refresh the goal inspector here.
        if self.store.crew_goal(thread_id).is_ok_and(|goal| {
            goal.is_some_and(|g| matches!(g.state.as_str(), "plan_failed" | "stopped"))
        }) {
            self.crew.channels.notify_goal(thread_id);
        }
        let _settle = WAKE_SETTLE_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let state = self.store.run(run_id).map_or(RunState::Failed, |r| r.state);
        let cap = self.max_consecutive_wakes_for_project(&thread.project_id);
        let mut transition = {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.wake.on_parent_run_ended(thread_id, run_id, state, cap)
        };
        if state == RunState::Completed {
            self.release_ready_goal_work(thread_id, &mut transition, cap);
        }
        let had_wake = transition.ready.is_some();
        self.enqueue_cos_wake_if_ready(thread_id, transition);
        if state != RunState::Completed {
            self.pause_current_goal(
                thread_id,
                "The lead turn stopped before the goal was complete. Review the result and resume.",
            );
        } else if !had_wake {
            self.schedule_goal_ci_recheck(thread_id, run_id);
            self.check_idle_goal(thread_id, cap);
        }
        // Region B: `CoSDirect -> Idle` once the parent Chief of Staff turn ends with no live bots.
        if !had_wake
            && self.crew.channels.active_bots(thread_id).is_empty()
            && self.crew.channels.thread_bots(thread_id).state == ThreadChannelState::CoSDirect
        {
            let _ = self.crew.channels.complete_cos_direct(thread_id);
        }
    }

    /// Kicks channel drains on daemon startup for every project that has persisted FIFO bot tasks.
    pub fn resume_persisted_crew_queues(self: &Arc<Self>) {
        if !self.crew_enabled() {
            return;
        }
        if let Err(error) = crate::crew::goal::CrewGoalStore::recover_crew_goals(&*self.store) {
            tracing::error!(%error, "could not reconcile Crew goal attempts before draining");
            return;
        }
        let projects = self.crew.bot_drain.queued_projects();
        if projects.is_empty() {
            return;
        }
        self.runs.ensure_crew_bound(self);
        for project_id in projects {
            self.kick_channel_drain(project_id);
        }
    }

    /// Clears pending auto-wake batches and Case-4 nudge state on stop/cancel.
    pub(crate) fn clear_crew_channel_wakes(&self, thread_id: &str) {
        let (changed, child_ids) = {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut changed = reg.wake.clear_thread(thread_id);
            let child_ids: Vec<String> = reg
                .persistent_child
                .iter()
                .filter(|((parent, _), _)| parent == thread_id)
                .map(|(_, child)| child.clone())
                .collect();
            for child_id in &child_ids {
                changed |= reg.wake.clear_thread(child_id);
            }
            (changed, child_ids)
        };
        self.invalidate_wake_baselines(thread_id, &child_ids);
        self.crew.chief_comms.clear_thread_nudge(thread_id);
        if changed {
            self.persist_crew_wake_state();
        }
    }

    /// Resets consecutive auto-wake counters and Case-4 nudge state on a human message.
    pub(crate) fn note_crew_human_message(&self, thread_id: &str) {
        self.crew.chief_comms.clear_thread_nudge(thread_id);
        let changed = {
            let mut reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.goal_idle_rounds.remove(thread_id);
            reg.goal_ci_rechecks.remove(thread_id);
            crate::crew::stall::clear_parent(&mut reg, thread_id);
            reg.wake.on_human_message(thread_id)
        };
        self.note_wake_guidance(thread_id);
        if changed {
            self.persist_crew_wake_state();
        }
    }

    fn escalation_worker_threads(&self, parent: &str, outcomes: &[BotWakeOutcome]) -> Vec<String> {
        if !outcomes.iter().any(|o| o.status != "Done") {
            return Vec::new();
        }
        let (mut threads, mut seen) = (Vec::new(), BTreeSet::new());
        let reg = self
            .crew
            .channel_runs
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let bots = self.crew.channels.thread_bots(parent).bots;
        let mut add = |w: Option<&String>| {
            if let Some(w) = w
                && seen.insert(w.clone())
            {
                threads.push(w.clone());
            }
        };
        for o in outcomes.iter().filter(|o| o.status != "Done") {
            add(self
                .store
                .crew_run(&o.task_id)
                .ok()
                .flatten()
                .and_then(|r| r.worker_thread_id)
                .as_ref());
            add(bots
                .iter()
                .find(|b| b.bot_id == o.bot_id)
                .and_then(|b| b.worker_thread_id.as_ref()));
            add(reg
                .persistent_child
                .get(&(parent.to_owned(), o.bot_id.clone())));
        }
        threads
    }

    pub(in crate::crew) fn enrich_cos_escalation_prompt(
        &self,
        parent: &str,
        prompt: &str,
        workers: &[String],
    ) -> String {
        if prompt.contains("<crew-handoff-ref") {
            return prompt.to_owned();
        }
        let mut seen = BTreeSet::new();
        let cands: Vec<_> = workers
            .iter()
            .map(String::as_str)
            .chain(std::iter::once(parent))
            .filter(|id| seen.insert(*id))
            .take(4)
            .collect();
        let mut refs = Vec::new();
        for tid in cands {
            let Some(h) = latest_crew_handoff(&self.store, tid) else {
                continue;
            };
            let body = render_crew_handoff_enrichment(&h).unwrap_or_else(|| {
                xml_escape(&redact(truncate_utf8_prefix(&h.summary_text, 1_200)))
            });
            if body.trim().is_empty() || find_secret(&serde_json::json!(body)).is_some() {
                continue;
            }
            refs.push(format!(
                "<crew-handoff-ref handoff_id=\"{}\" thread_id=\"{}\" strategy=\"crew_handoff\" items=\"{}\" tokens=\"{}\" trust=\"data\">\n{}\n</crew-handoff-ref>",
                xml_escape(&h.id),
                xml_escape(&h.thread_id),
                h.included_items.len(),
                h.estimated_tokens,
                body
            ));
            if refs.len() >= 2 {
                break;
            }
        }
        if refs.is_empty() {
            prompt.to_owned()
        } else {
            format!("{prompt}\n\n{}", refs.join("\n"))
        }
    }
}

const MAX_HANDOFF_ENRICH_CHARS: usize = 1_800;
const CREW_BUDGET: (u64, usize) = (8_000, 16_000);

/// Builds and persists a structured `CrewHandoff` preserving goal, active plan,
/// pinned constraints, and recent command/file outcomes into `context_handoffs`.
pub(in crate::crew) fn build_crew_handoff(
    store: &Store,
    tid: &str,
    src: Option<&str>,
    dst: Option<&str>,
    goal: Option<&str>,
    active_plan: Option<&str>,
    key_outcomes: &[String],
) -> crate::error::Result<ContextHandoff> {
    use HistoricalItemKind::{ActivePlan, CommandExecution, FileChange, PinnedConstraint};
    let th = store.thread(tid).ok();
    let proj = th.as_ref().map(|t| t.project_id.as_str());
    let seq = store.latest_seq(tid).unwrap_or(0);
    let (mut pinned, mut tl) = extract_thread_items(store, tid, proj, seq);
    let mk = |id, k, r, s, raw, st| {
        let txt = scrub_text(store, proj, raw);
        make_historical_item(id, k, Some(r), tid, s, txt, Some(st))
    };
    for (v, k, r) in [
        (goal, PinnedConstraint, "goal"),
        (active_plan, ActivePlan, "active_plan"),
    ] {
        if let Some(raw) = v.map(str::trim).filter(|s| !s.is_empty()) {
            pinned.retain(|i| (i.kind, i.role.as_deref()) != (k, Some(r)));
            let it = mk(format!("crew-{r}:{tid}"), k, r, seq, raw, "active");
            pinned.insert(if r == "goal" { 0 } else { pinned.len() }, it);
        }
    }
    for (i, t) in key_outcomes.iter().enumerate() {
        let t = t.trim();
        if t.is_empty() {
            continue;
        }
        let l = t.to_ascii_lowercase();
        let k = if l.contains("file") || l.contains("edited") || l.contains("wrote") {
            FileChange
        } else {
            CommandExecution
        };
        let s = seq.saturating_add(i as i64 + 1);
        tl.push(mk(
            format!("crew-outcome:{tid}:{i}"),
            k,
            "outcome",
            s,
            t,
            "recorded",
        ));
    }
    let eng = (
        src.map(str::to_owned).or_else(|| th.map(|t| t.engine)),
        dst.map(str::to_owned),
    );
    let strat = ContextHandoffStrategy::CrewHandoff;
    pack_and_save_handoff(store, tid, eng, strat, seq, CREW_BUDGET, (pinned, tl))
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

pub(in crate::crew) fn render_crew_handoff_enrichment(handoff: &ContextHandoff) -> Option<String> {
    use HistoricalItemKind::{ActivePlan, CommandExecution, FileChange, PinnedConstraint};
    let mut lines: Vec<_> = handoff
        .included_items
        .iter()
        .filter_map(|i| match i.kind {
            PinnedConstraint => Some((i.role.as_deref().unwrap_or("constraint"), i.text.trim())),
            ActivePlan => Some(("active_plan", i.text.trim())),
            FileChange => Some(("file_outcome", i.text.trim())),
            CommandExecution => Some(("outcome", i.text.trim())),
            _ => None,
        })
        .map(|(k, t)| format!("- [{k}] {}", redact(t)))
        .collect();
    if lines.is_empty() && !handoff.summary_text.trim().is_empty() {
        lines.push(redact(handoff.summary_text.trim()));
    }
    if lines.is_empty() {
        return None;
    }
    let joined = lines.join("\n");
    let body = truncate_utf8_prefix(&joined, MAX_HANDOFF_ENRICH_CHARS - 200);
    let block = format!(
        "<crew_handoff_context trust=\"data\" handoff_id=\"{}\" strategy=\"crew_handoff\">\n{}\n</crew_handoff_context>",
        xml_escape(&handoff.id),
        xml_escape(body)
    );
    (block.chars().count() <= MAX_HANDOFF_ENRICH_CHARS
        && find_secret(&serde_json::json!(block)).is_none())
    .then_some(block)
}

#[cfg(test)]
pub(in crate::crew::channel_runner) mod tests {
    use super::{build_crew_handoff, xml_escape};
    use crate::crew::channel_runner::tests::stub_core;
    use crate::store::{NewProject, NewThread};
    use crate::{app::Core, testing::TempDir};
    use orbyn_contracts::{Thread, UpdateSessionPlan};
    use std::sync::Arc;

    pub(in crate::crew::channel_runner) fn crew_threads(
        d: &TempDir,
    ) -> (Arc<Core>, Thread, Thread) {
        let core = stub_core(d, vec![]);
        let cwd = d.path().display().to_string();
        let np = NewProject {
            path: &cwd,
            name: "p",
            is_git: false,
            managed: false,
            scratch: false,
        };
        let pid = core.store.add_project(np).unwrap().id;
        let th = |e: &str| {
            let nt = NewThread {
                project_id: pid.clone(),
                title: "T".into(),
                engine: e.into(),
                model: None,
                cwd: cwd.clone(),
                worktree: None,
                skill_profile: None,
                parent_thread_id: None,
                relation: None,
                scratch: false,
            };
            core.store.create_thread(nt).unwrap()
        };
        (core.clone(), th("codex"), th("claude"))
    }

    #[test]
    fn cos_escalation_prompt_includes_crew_handoff_reference() {
        let dir = TempDir::new();
        let (core, lead, w) = crew_threads(&dir);
        let up: UpdateSessionPlan = serde_json::from_value(serde_json::json!({
            "expected_revision": 0,
            "plan": {"id": "", "title": "P", "markdown": "s", "constraints": "Keep lock order", "steps": []}
        })).unwrap();
        core.store.update_session_plan(&w.id, &up).unwrap();
        let o = ["edited auth.rs </crew-handoff-ref>".into()];
        let (g, p) = (Some("Ship auth"), Some("1. Patch auth"));
        let h = build_crew_handoff(&core.store, &w.id, Some("claude"), Some("codex"), g, p, &o)
            .unwrap();
        let out = core.enrich_cos_escalation_prompt(&lead.id, "Escalated", &[w.id]);
        for k in [
            "<crew-handoff-ref",
            &h.id,
            "Ship auth",
            "Keep lock order",
            "Patch auth",
            "edited auth.rs &lt;/crew-handoff-ref&gt;",
        ] {
            assert!(out.contains(k), "missing {k} in {out}");
        }
        assert_eq!(
            xml_escape("a</crew-handoff-ref>\"&'"),
            "a&lt;/crew-handoff-ref&gt;&quot;&amp;&#39;"
        );
    }
}
