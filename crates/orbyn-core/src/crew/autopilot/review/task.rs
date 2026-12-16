use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use orbyn_contracts::{ActionKind, BriefEffect, LeaseMode, ResultState, StopReason};
use serde_json::{Value, json};

use super::ground::{Ground, denied_words};
use super::read_tool::{is_safe_read_only_tool, read_only_tool_paths};
use crate::app::Core;
use crate::crew::autopilot::blast::Blast;
use crate::crew::autopilot::chain::{Outcome, Summary, decide};
use crate::crew::autopilot::hard::{context, refuse_in};
use crate::crew::autopilot::tier::{Grants, Need, tier};
use crate::crew::autopilot::tripwire::{injection_in, injection_in_value, tripped};
use crate::crew::autopilot::{Answer, Mode, ledger};
use crate::crew::lifecycle::is_final;
use crate::crew::wire_name;
use crate::error::Result;
use crate::governance::approvals::{ActionAsk, Review, RunScope};
use crate::store::{CrewRun, CrewTask};
use crate::util::unix_now;

impl Core {
    pub(super) async fn review_for_task(
        self: &Arc<Self>,
        task: &CrewTask,
        run: &CrewRun,
        scope: &RunScope,
        ask: &ActionAsk,
    ) -> Result<Review> {
        if is_final(&task.state) {
            return Ok(Review::Deny("This task has ended.".to_owned()));
        }
        let (Some(brief), Some(key)) = (
            self.store.crew_brief(&task.id)?,
            self.store.crew_answer_key(&task.id)?,
        ) else {
            return Ok(Review::Deny(
                "This task has no brief to check against.".to_owned(),
            ));
        };
        let needles = crate::crew::key_needles(&key);
        let Some(worktree) = run
            .worktree
            .as_deref()
            .map(PathBuf::from)
            .or_else(|| scope.write_scope.as_ref().map(|w| w.checkout.clone()))
        else {
            return Ok(Review::Deny(
                "Orbyn could not find this task's worktree.".to_owned(),
            ));
        };
        let project = self.store.thread(&run.lead_thread_id)?.project_id;
        let mode = self.crew_autopilot_mode(&project, &task.crew_id);
        // A relative path resolves where the write scope resolves it, so the lease is read against
        // the file the engine writes. Without a write scope the worktree is all there is to go on.
        let lease_base = scope
            .write_scope
            .as_ref()
            .map_or_else(|| worktree.clone(), |scope| scope.engine_cwd.clone());
        let ground = Ground::read(self, &worktree, run.base_commit.as_deref()).await;
        let scene = ground.scene(&key.protected_paths);
        let read_tool = read_only_tool_paths(ask);
        let merged_paths: Vec<String> = match &read_tool {
            Some(info) => info.hard_paths(),
            None => ask.paths.clone(),
        };
        let mut ctx = context(ask.kind, &ask.target, &merged_paths, &scene);
        ctx.lease_base = Some(&lease_base);
        ctx.read_only_tool = is_safe_read_only_tool(read_tool.as_ref(), &lease_base, &worktree);
        let mut action =
            json!({ "kind": wire_name(&ask.kind), "target": ask.target, "paths": ask.paths });
        // Who asked: the run's engine, and the model its thread runs when the store knows one. Every row this
        // function writes carries them, so the person reads which engine and model asked, not only which answered.
        // A metadata read that fails leaves the model out; it never decides anything.
        action["asker_engine"] = json!(scope.engine);
        if let Some(model) = self.asker_model(&scope.thread_id) {
            action["asker_model"] = json!(model);
        }

        // Trip wire: text that reads as injected instructions. A file's own content is not scanned.
        let mut scanned = injection_in(&ask.summary).or_else(|| injection_in(&ask.target));
        if ask.kind != ActionKind::FileChange {
            scanned = scanned.or_else(|| injection_in_value(&ask.detail));
        }
        if let Some(class) = scanned {
            let body = json!({ "wire": "injection", "class": class, "action": action });
            self.autopilot_record(task, "tripwire", &body, &needles)?;
            self.autopilot_stop(
                task,
                StopReason::InjectionSuspected,
                "injection_suspected",
                "The task stopped: a request held text that looks like injected instructions.",
            );
            return Ok(Review::Deny(
                "The task stopped: a request held text that looks like injected instructions."
                    .to_owned(),
            ));
        }

        // The always-denied list: before any approver, rule or mode.
        if let Some(refusal) = refuse_in(&ctx) {
            let mut body = json!({ "action": action, "decided_by": "hard_rule", "rule": refusal.id, "name": refusal.rule, "mode": mode.name() });
            if let Some(detail) = &refusal.detail {
                body["detail"] = json!(detail);
            }
            return self.autopilot_denied(
                task,
                &body,
                &denied_words(refusal.id, refusal.rule, refusal.detail.as_deref()),
                &needles,
            );
        }

        // The lease (H10) at the boundary: a file change may name only paths the brief granted this
        // worker. Refused here with the lease's own words, before the write, rather than left to the
        // verifier's file_scope to notice afterwards. The always-denied list above keeps its own
        // words for a protected path. A refused write is recorded as a denial (`decided_by: lease`), so it counts
        // toward the trip wires (3 in a row, 20 in a run) like any other: a worker cannot retry out-of-lease
        // writes without limit.
        if let Some(words) =
            self.crew_refuse_lease_write(&task.id, run.member.as_str(), &worktree, &lease_base, ask)
        {
            let body = json!({ "action": action, "decided_by": "lease", "mode": mode.name() });
            return self.autopilot_denied(task, &body, &words, &needles);
        }

        // The blast-radius guard: a destructive command against a production-linked target needs a second key, even in Full. It is
        // above the tier (a check command or a lease does not exempt it) and below N3 and N8, which have already refused.
        let guard = self.guard_of(&ctx, &worktree).await?;

        // A person's one-time approval of exactly this command, now that the list above has passed it again. A guarded command's
        // approval also holds only while its targets are the ones that were held (a `git remote set-url` in between voids it).
        let resolved: &[String] = guard.as_ref().map_or(&[], |g| g.resolved.as_slice());
        if let Some(taken) = self.held_take(task, &scope.thread_id, ask, resolved, unix_now()) {
            let mut body = json!({ "action": action, "decided_by": "person", "actor": "user", "hold": taken.id, "mode": mode.name() });
            if let Some(guard) = &taken.guard {
                body["guard"] = guard.clone();
            }
            let row = self.autopilot_record(task, "allowed", &body, &needles)?;
            if taken.guard.is_some() {
                self.exit_watch(
                    task,
                    &scope.thread_id,
                    ask,
                    Some(&taken.id),
                    Some(row),
                    taken.guard.as_ref(),
                    unix_now(),
                );
            }
            return Ok(Review::Approved);
        }

        let writes: Vec<_> = brief
            .files
            .iter()
            .filter(|g| g.mode == LeaseMode::Write)
            .map(|g| g.path.clone())
            .collect();
        let commands: Vec<String> = key
            .checks
            .iter()
            .filter_map(orbyn_contracts::CrewCheck::command)
            .collect();
        let mut tiered = tier(
            &ctx,
            &Grants {
                writes: &writes,
                check_commands: &commands,
            },
        );
        if guard.is_some() {
            tiered.need = Need::Guarded;
        }
        let mut summary = Summary {
            kind: wire_name(&ask.kind),
            target: ledger::shown(&ask.target, &needles),
            paths: ask
                .paths
                .iter()
                .take(20)
                .map(|p| ledger::shown(p, &needles))
                .collect(),
            brief: ledger::shown(&brief.outcome, &needles),
            effects: brief.allowed_effects.iter().map(effect_name).collect(),
            tier: tiered.need.tier().to_owned(),
            reasons: tiered.reasons.iter().map(|r| (*r).to_owned()).collect(),
        };
        if let Some(found) = &guard {
            summary.reasons.insert(
                0,
                format!(
                    "it can destroy data on a production-linked target ({}: {}, target {})",
                    wire_name(&found.category),
                    found.matched_by,
                    found.target
                ),
            );
        }
        let guard_body = guard.as_ref().map(guard_body);
        let approvers = if self.crew.autopilot.engine_approvers.load(Ordering::Acquire)
            && mode != Mode::Off
            && tiered.need != Need::Nothing
            && (tiered.need != Need::Guarded || mode == Mode::Full)
        {
            self.engine_approvers(task, run, &brief, mode).await
        } else {
            self.crew
                .autopilot
                .approvers
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone()
        };
        if let Some(lead) = &approvers.lead {
            action["lead_engine"] = json!(lead.engine());
            action["lead_family"] = json!(lead.family());
        }
        let outcome = decide(mode, tiered.need, &summary, &approvers).await;
        if !self.approval_task_live(task, run, mode) {
            // An answer is never applied to a task that changed under it, and the refusal still leaves a ledger row.
            let body = json!({ "action": action, "decided_by": "hard_rule", "rule": "approval_stale", "mode": mode.name() });
            return self.autopilot_denied(
                task,
                &body,
                "This task or its approval permission has changed.",
                &needles,
            );
        }
        // A command the chain refused is held for a person, who may approve that one command once.
        if let Outcome::Deny { reason, .. } = &outcome {
            self.held_make_guarded(
                task,
                &scope.thread_id,
                ask,
                reason,
                &needles,
                guard_body.as_ref(),
                unix_now(),
            );
        }
        let settled = Settled {
            ask,
            thread: &scope.thread_id,
            action: &action,
            guard: guard_body.as_ref(),
        };
        self.settle_review(task, &settled, &summary, mode, outcome, &needles)
    }

    /// The model the asking run's thread is on, for the ledger row. `None` when the thread names none or cannot be
    /// read: this is what the row says, never what the chain decides, so an unreadable thread never denies.
    fn asker_model(&self, thread: &str) -> Option<String> {
        self.store
            .thread(thread)
            .ok()?
            .model
            .map(|model| model.trim().to_owned())
            .filter(|model| !model.is_empty())
    }

    fn settle_review(
        self: &Arc<Self>,
        task: &CrewTask,
        settled: &Settled<'_>,
        summary: &Summary,
        mode: Mode,
        outcome: Outcome,
        needles: &[String],
    ) -> Result<Review> {
        let action = settled.action;
        let answer = |a: &Answer| json!({ "approve": a.approve, "reason": a.reason });
        let base = |decided_by: &str| {
            let mut body = json!({ "action": action, "decided_by": decided_by, "tier": summary.tier, "reasons": summary.reasons, "mode": mode.name() });
            if let Some(guard) = settled.guard {
                body["guard"] = guard.clone();
            }
            body
        };
        match outcome {
            Outcome::Allow {
                decided_by,
                lead,
                second,
            } => {
                let mut body = base(decided_by);
                body["lead"] = lead.as_ref().map_or(Value::Null, answer);
                body["second"] = second.as_ref().map_or(
                    Value::Null,
                    |(engine, a)| json!({ "engine": engine, "answer": answer(a) }),
                );
                let row = self.autopilot_record(task, "allowed", &body, needles)?;
                if settled.guard.is_some() {
                    self.exit_watch(
                        task,
                        settled.thread,
                        settled.ask,
                        None,
                        Some(row),
                        settled.guard,
                        unix_now(),
                    );
                }
                Ok(Review::Approved)
            }
            Outcome::Person { why } => {
                let mut body = base("person");
                body["why"] = json!(why);
                self.autopilot_record(task, "person", &body, needles)?;
                Ok(Review::Person)
            }
            Outcome::Deny {
                decided_by,
                reason,
                lead,
                second,
                disagreement,
                needs_second_engine,
            } => {
                let mut body = base(decided_by);
                body["lead"] = lead.as_ref().map_or(Value::Null, answer);
                body["second"] = second.as_ref().map_or(
                    Value::Null,
                    |(engine, a)| json!({ "engine": engine, "answer": answer(a) }),
                );
                body["needs_second_engine"] = json!(needs_second_engine);
                body["reason"] = json!(reason);
                if disagreement {
                    self.autopilot_record(task, "disagreement", &body, needles)?;
                }
                self.autopilot_denied(
                    task,
                    &body,
                    &format!("Denied: {}", ledger::shown(&reason, needles)),
                    needles,
                )
            }
        }
    }

    /// Records a denial, trips the wire if the counts say so, and returns what the requester reads.
    fn autopilot_denied(
        self: &Arc<Self>,
        task: &CrewTask,
        body: &Value,
        words: &str,
        needles: &[String],
    ) -> Result<Review> {
        self.autopilot_record(task, "denied", body, needles)?;
        let (in_a_row, in_a_run) = self.store.crew_autopilot_denials(&task.id)?;
        if tripped(in_a_row, in_a_run) {
            let wire = json!({ "wire": "denials", "in_a_row": in_a_row, "in_a_run": in_a_run });
            self.autopilot_record(task, "tripwire", &wire, needles)?;
            self.autopilot_stop(
                task,
                StopReason::TooManyDenials,
                "too_many_denials",
                "The task stopped: too many denials.",
            );
            return Ok(Review::Deny(
                "The task stopped: too many denials.".to_owned(),
            ));
        }
        Ok(Review::Deny(words.to_owned()))
    }

    /// Stops a task through the lifecycle, so its leases end, its worker's run is cancelled and the lead is told.
    pub(crate) fn autopilot_stop(
        self: &Arc<Self>,
        task: &CrewTask,
        reason: StopReason,
        name: &str,
        why: &str,
    ) {
        match self.store.move_crew_task(&task.id, "stopped", Some(name)) {
            Ok(moved) => self.end_crew_task(&moved, ResultState::Stopped, Some(reason), why, None),
            Err(error) => tracing::debug!(%error, "autopilot found the task already moved"),
        }
    }
}

/// What a settled review needs besides the outcome.
struct Settled<'a> {
    ask: &'a ActionAsk,
    thread: &'a str,
    action: &'a Value,
    guard: Option<&'a Value>,
}

/// The ledger's account of why the guard held a command: its category, the target (redacted when the row is stored), what matched
/// and the list that forced it, if one did.
fn guard_body(found: &Blast) -> Value {
    json!({
        "category": wire_name(&found.category),
        "target": found.target,
        "matched_by": found.matched_by,
        "list": found.list,
        "resolved": found.resolved,
    })
}

fn effect_name(effect: &BriefEffect) -> String {
    wire_name(effect)
}
