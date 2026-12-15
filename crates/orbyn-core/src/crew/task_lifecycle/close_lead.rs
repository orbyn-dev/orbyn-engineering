//! Closing a lead Crew thread (Crew Preview, KC2): the live tasks it leads, read for the confirm, and the person's cancel run
//! for each of them, one by one, when the thread settles or archives. Nothing here is stored: the live set is a view of
//! `crew_runs.lead_thread_id` and the task states, and every cancel is the existing audited one, with a fixed reason.
//!
//! One rule for both routes: `live_tasks_led_by` is the only choice of what a close tries, so the confirm's count is what the
//! close tries when nothing starts or ends in between. The close chooses again when it runs: a task that started after the
//! confirm was read is tried too, and one that ended meanwhile is skipped. A try can fail, so `closed` and `failed` say which. The thread's own close/archive is the caller's and proceeds whatever this answers; a task that
//! could not be stopped keeps its state and appears in the person's "needs you" inbox as `could_not_stop`.
//!
//! The lead is not told about the tasks this close cancelled: `tell_lead` skips a cancelled result whose cancel says
//! [`REASON`], because a note would start the thread the person is closing. A cancel with another reason still tells it.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use orbyn_contracts::{self as wire, BotSessionState};
use serde_json::json;

use crate::app::Core;
use crate::crew::channel_runner::ActiveChannelBotRun;
use crate::crew::flow::scrub::Scrub;
use crate::crew::{lifecycle, valid_id};
use crate::error::{CoreError, Result};
use crate::store::{AuditRecord, CrewTask};

/// The reason every task a lead's close cancels is stored with. The cancel audits it like any other reason.
pub const REASON: &str = "The lead thread was closed.";

/// The longest task name a confirm shows, in characters: the Flow board's card name is cut the same way.
const NAME_MAX: usize = 160;

/// How many times a close reads the live set again for a task admitted while it was cancelling the others.
const PASSES: usize = 3;
/// How many rounds to verify a channel bot's worker run and queue are completely stopped.
const CHANNEL_STOP_ROUNDS: usize = 3;

fn channel_bot_display_name(bot_name: &str, bot_id: &str) -> String {
    let trimmed = bot_name.trim();
    if trimmed.is_empty() {
        format!("@{bot_id}")
    } else {
        format!("{trimmed} (@{bot_id})")
    }
}

impl Core {
    /// The tasks a close of `thread_id` tries to cancel: the non-final tasks this thread leads, oldest first. The one selection
    /// both the live read and the close use.
    fn live_tasks_led_by(&self, thread_id: &str) -> Result<Vec<CrewTask>> {
        Ok(self
            .store
            .crew_tasks_led_by(thread_id)?
            .into_iter()
            .filter(|task| !lifecycle::is_final(&task.state))
            .collect())
    }

    /// Live `crew_delegate` channel bot runs owned by `thread_id`, sorted deterministically.
    fn live_channel_bots_led_by(&self, thread_id: &str) -> Vec<(String, ActiveChannelBotRun)> {
        let mut active: Vec<(String, ActiveChannelBotRun)> = {
            let reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            reg.active_by_child
                .iter()
                .filter(|(_, run)| run.parent_thread_id == thread_id)
                .map(|(child_id, run)| (child_id.clone(), run.clone()))
                .collect()
        };
        active.sort_by(|(child_a, run_a), (child_b, run_b)| {
            run_a
                .task_id
                .cmp(&run_b.task_id)
                .then_with(|| child_a.cmp(child_b))
        });
        active
    }

    /// Queued or acquiring channel bots for `thread_id` that do not yet have an `active_by_child` entry.
    fn queued_channel_bots_led_by(
        &self,
        thread_id: &str,
        exclude_task_ids: &BTreeSet<String>,
    ) -> Vec<(String, String, String, String)> {
        let mut queued: Vec<(String, String, String, String)> = self
            .crew
            .channels
            .active_bots(thread_id)
            .into_iter()
            .filter(|bot| {
                matches!(
                    bot.state,
                    BotSessionState::Queued | BotSessionState::Acquiring
                )
            })
            .filter_map(|bot| {
                let task_id = bot.active_task_id?;
                if exclude_task_ids.contains(&task_id) {
                    return None;
                }
                let state = match bot.state {
                    BotSessionState::Queued => "queued",
                    BotSessionState::Acquiring => "starting",
                    _ => "running",
                };
                Some((
                    task_id,
                    bot.bot_id.clone(),
                    channel_bot_display_name(&bot.bot_name, &bot.bot_id),
                    state.to_owned(),
                ))
            })
            .collect();
        queued.sort_by(|a, b| a.0.cmp(&b.0));
        queued
    }

    async fn stop_channel_bot_worker(&self, child_thread_id: &str, actor: &str) -> Result<()> {
        for _ in 0..CHANNEL_STOP_ROUNDS {
            let thread = match self.store.thread(child_thread_id) {
                Ok(thread) => thread,
                Err(CoreError::NotFound(_)) => return Ok(()),
                Err(error) => return Err(error),
            };
            for queued in self.store.list_queue(child_thread_id)? {
                match self.store.remove_queued(&queued.id) {
                    Ok(()) | Err(CoreError::NotFound(_)) => {}
                    Err(error) => return Err(error),
                }
            }
            if thread.active_run.is_some() {
                self.runs.force_stop(child_thread_id, actor).await?;
            }
            let now = match self.store.thread(child_thread_id) {
                Ok(thread) => thread,
                Err(CoreError::NotFound(_)) => return Ok(()),
                Err(error) => return Err(error),
            };
            if now.active_run.is_none() && self.store.list_queue(child_thread_id)?.is_empty() {
                return Ok(());
            }
        }
        Err(CoreError::Internal(
            "The channel bot's run did not stop.".into(),
        ))
    }

    /// The live tasks of a lead thread, as the confirm before closing or archiving it lists them. Preview, and a read only.
    pub fn crew_lead_live(&self, thread_id: &str) -> Result<wire::CrewLeadLive> {
        self.crew_preview_only()?;
        valid_id(thread_id)?;
        let tasks = self.live_tasks_led_by(thread_id)?;
        let ids: Vec<String> = tasks.iter().map(|task| task.id.clone()).collect();
        let briefs = self.store.crew_briefs_of_tasks(&ids)?;
        let person = self.display_redactor()?;
        let mut scrubs: BTreeMap<String, Scrub> = BTreeMap::new();
        let mut live = Vec::with_capacity(tasks.len());
        let mut seen_ids = BTreeSet::new();
        for task in tasks {
            seen_ids.insert(task.id.clone());
            let scrub = match scrubs.entry(task.crew_id.clone()) {
                Entry::Occupied(entry) => entry.into_mut(),
                Entry::Vacant(entry) => entry.insert(Scrub::of_crew(self, &person, &task.crew_id)?),
            };
            live.push(wire::CrewLiveTask {
                name: briefs
                    .get(&task.id)
                    .map_or_else(String::new, |brief| scrub.text(&brief.outcome, NAME_MAX)),
                id: task.id,
                state: task.state,
            });
        }
        for (_, bot) in self.live_channel_bots_led_by(thread_id) {
            if !seen_ids.insert(bot.task_id.clone()) {
                continue;
            }
            live.push(wire::CrewLiveTask {
                id: bot.task_id,
                name: channel_bot_display_name(&bot.bot_name, &bot.bot_id),
                state: if bot.waiting_approval {
                    "waiting_approval".to_owned()
                } else {
                    "running".to_owned()
                },
            });
        }
        for (task_id, _, name, state) in self.queued_channel_bots_led_by(thread_id, &seen_ids) {
            if !seen_ids.insert(task_id.clone()) {
                continue;
            }
            live.push(wire::CrewLiveTask {
                id: task_id,
                name,
                state,
            });
        }
        Ok(wire::CrewLeadLive { tasks: live })
    }

    /// Cancels the live tasks a lead thread leads, one by one, when the thread is closed or archived. Preview, local and
    /// audited: each task goes through the audited cancel with a fixed reason. `Ok` is a task closed; one that ended meanwhile is
    /// skipped; any other refusal is a task that could not be stopped, and the loop goes on. The caller closes the thread
    /// whatever this answers.
    pub async fn crew_close_lead(
        self: &Arc<Self>,
        thread_id: &str,
        actor: &str,
    ) -> Result<wire::CrewLeadClosed> {
        self.crew_preview_only()?;
        valid_id(thread_id)?;
        let mut closed = Vec::new();
        let mut failed = Vec::new();
        // Each cancel awaits the worker's stop, and a task may be admitted on the thread meanwhile. A few passes read the live set
        // again and try only what was not tried yet; a task admitted after the last pass is the person's to stop (it shows on the
        // board and is cancelled by its own Stop), never silently left behind by a loop that cannot end.
        let mut tried = BTreeSet::new();
        let mut stopped_any_channel = false;
        for _ in 0..PASSES {
            let tasks: Vec<CrewTask> = self
                .live_tasks_led_by(thread_id)?
                .into_iter()
                .filter(|task| !tried.contains(&task.id))
                .collect();
            let active_bots: Vec<(String, ActiveChannelBotRun)> = self
                .live_channel_bots_led_by(thread_id)
                .into_iter()
                .filter(|(_, bot)| !tried.contains(&bot.task_id))
                .collect();
            let mut active_task_ids = tried.clone();
            for (_, bot) in &active_bots {
                active_task_ids.insert(bot.task_id.clone());
            }
            let queued_bots = self.queued_channel_bots_led_by(thread_id, &active_task_ids);
            if tasks.is_empty() && active_bots.is_empty() && queued_bots.is_empty() {
                break;
            }
            for task in tasks {
                tried.insert(task.id.clone());
                match self.crew_cancel_task(&task.id, Some(REASON), actor).await {
                    Ok(_) => closed.push(task.id),
                    // It ended between the read and the try: already over is not a failure.
                    Err(CoreError::TaskEnded) => {}
                    Err(error) => {
                        tracing::warn!(task = %task.id, %error, "a lead thread's close could not stop a crew task");
                        failed.push(task.id);
                    }
                }
            }
            if !active_bots.is_empty() || !queued_bots.is_empty() {
                stopped_any_channel = true;
                let source = if actor.starts_with("system") {
                    "system"
                } else {
                    "user"
                };
                // Architecture rule 6: append intent audit rows before stopping workers or queues.
                for (child_thread_id, bot) in &active_bots {
                    self.store.append_audit(&AuditRecord {
                        actor: actor.to_owned(),
                        action: "crew.channel_bot.cancel".into(),
                        target: bot.task_id.clone(),
                        decision: None,
                        source: source.to_owned(),
                        thread_id: Some(thread_id.to_owned()),
                        run_id: None,
                        detail: json!({
                            "reason": REASON,
                            "bot_id": bot.bot_id,
                            "child_thread_id": child_thread_id,
                        }),
                    })?;
                }
                for (task_id, bot_id, _, _) in &queued_bots {
                    self.store.append_audit(&AuditRecord {
                        actor: actor.to_owned(),
                        action: "crew.channel_bot.cancel".into(),
                        target: task_id.clone(),
                        decision: None,
                        source: source.to_owned(),
                        thread_id: Some(thread_id.to_owned()),
                        run_id: None,
                        detail: json!({
                            "reason": REASON,
                            "bot_id": bot_id,
                            "queued": true,
                        }),
                    })?;
                }
                self.clear_crew_channel_wakes(thread_id);
                self.crew.channels.stop_all(thread_id);
                for (child_thread_id, bot) in active_bots {
                    tried.insert(bot.task_id.clone());
                    match self.stop_channel_bot_worker(&child_thread_id, actor).await {
                        Ok(()) => {
                            let mut reg = self
                                .crew
                                .channel_runs
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            if reg
                                .active_by_child
                                .get(&child_thread_id)
                                .is_some_and(|entry| entry.task_id == bot.task_id)
                            {
                                reg.active_by_child.remove(&child_thread_id);
                            }
                            closed.push(bot.task_id);
                        }
                        Err(error) => {
                            tracing::warn!(
                                task = %bot.task_id,
                                bot = %bot.bot_id,
                                %error,
                                "a lead thread's close could not stop a channel bot"
                            );
                            failed.push(bot.task_id);
                        }
                    }
                }
                for (task_id, _, _, _) in queued_bots {
                    if tried.insert(task_id.clone()) {
                        closed.push(task_id);
                    }
                }
            }
        }
        if stopped_any_channel {
            self.clear_crew_channel_wakes(thread_id);
        }
        Ok(wire::CrewLeadClosed { closed, failed })
    }
}
