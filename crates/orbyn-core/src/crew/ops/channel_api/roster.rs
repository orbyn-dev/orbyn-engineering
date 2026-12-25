use std::collections::{BTreeSet, HashMap, HashSet};

use orbyn_contracts::{
    BotFaceStyle, BotSessionState, CrewBotConfig, DelegatedBotSummary, FlowSubagents, RunState,
    SessionWorkspaceLease, SessionWorkspaceMode, Thread, ThreadBotsResponse, ThreadChannelEvent,
};
use tokio::sync::broadcast;

use super::{
    is_newer_worker_candidate, parse_crew_subagent_bot_id, require_non_empty_id,
    resolve_persisted_bot_identity,
};
use crate::app::Core;
use crate::crew::guard::redact;
use crate::crew::policy_read::goal_status_read;
use crate::error::{CoreError, Result};

impl Core {
    fn rosters_for_thread(
        &self,
        thread_id: &str,
    ) -> (Vec<CrewBotConfig>, Vec<CrewBotConfig>, BotFaceStyle) {
        let crew_store = self.project_crew_store();
        let parent_project_id = self.store.thread(thread_id).ok().map(|t| t.project_id);
        let project_roster = parent_project_id
            .as_deref()
            .and_then(|pid| crew_store.profile(pid).ok())
            .map(|p| p.roster)
            .unwrap_or_default();
        let global = crew_store.global_settings().ok();
        let default_face_style = global
            .as_ref()
            .map(|g| g.default_face_style)
            .unwrap_or(BotFaceStyle::Mochi);
        let global_roster = global.map(|g| g.default_roster).unwrap_or_default();
        (project_roster, global_roster, default_face_style)
    }

    pub(super) fn persisted_channel_bots(
        &self,
        thread_id: &str,
    ) -> Result<Vec<DelegatedBotSummary>> {
        let child_ids = self.store.child_threads(thread_id)?;
        if child_ids.is_empty() {
            return Ok(Vec::new());
        }
        let (project_roster, global_roster, default_face_style) =
            self.rosters_for_thread(thread_id);

        let mut best_by_key: HashMap<String, (String, Thread)> = HashMap::new();
        for child_id in child_ids {
            let child = match self.store.thread(&child_id) {
                Ok(child) => child,
                Err(CoreError::NotFound(_)) => continue,
                Err(error) => return Err(error),
            };
            if child
                .lifecycle
                .as_ref()
                .and_then(|l| l.archived_at.as_ref())
                .is_some()
            {
                continue;
            }
            let Some(raw_id) = parse_crew_subagent_bot_id(&child.title) else {
                continue;
            };
            let key = raw_id.to_ascii_lowercase();
            let replace = best_by_key
                .get(&key)
                .is_none_or(|(_, existing)| is_newer_worker_candidate(&child, existing));
            if replace {
                best_by_key.insert(key, (raw_id, child));
            }
        }

        let parent_cwd = self
            .store
            .thread(thread_id)
            .ok()
            .map(|t| t.cwd.trim().to_owned())
            .unwrap_or_default();
        let mut summaries = Vec::with_capacity(best_by_key.len());
        for (_, (raw_id, child)) in best_by_key {
            let (bot_id, bot_name, role, face_shape, face_style, face_color) =
                resolve_persisted_bot_identity(
                    &raw_id,
                    &project_roster,
                    &global_roster,
                    default_face_style,
                );
            let latest_run = self.store.latest_run(&child.id).ok().flatten();
            let latest_error = latest_run
                .as_ref()
                .and_then(|r| r.error.as_deref())
                .map(redact)
                .filter(|s| !s.trim().is_empty());

            let (state, status_label, last_error) = match child.active_run.as_ref() {
                Some(run) => match run.state {
                    RunState::AwaitingApproval => (
                        BotSessionState::Paused,
                        "Waiting on approval".to_owned(),
                        None,
                    ),
                    RunState::Admitted => (BotSessionState::Queued, "Queued".to_owned(), None),
                    RunState::Starting => (BotSessionState::Acquiring, "Starting".to_owned(), None),
                    RunState::Running
                    | RunState::Completed
                    | RunState::Failed
                    | RunState::Cancelled
                    | RunState::Interrupted => {
                        (BotSessionState::Executing, "Working".to_owned(), None)
                    }
                },
                None => {
                    let last_state = child
                        .last_run_state
                        .or_else(|| latest_run.as_ref().map(|r| r.state));
                    match last_state {
                        Some(RunState::Completed) => {
                            (BotSessionState::Dormant, "Done".to_owned(), None)
                        }
                        Some(RunState::Failed) => {
                            (BotSessionState::Dormant, "Failed".to_owned(), latest_error)
                        }
                        Some(RunState::Cancelled | RunState::Interrupted) => {
                            (BotSessionState::Dormant, "Stopped".to_owned(), latest_error)
                        }
                        Some(
                            RunState::Admitted
                            | RunState::Starting
                            | RunState::Running
                            | RunState::AwaitingApproval,
                        )
                        | None => (BotSessionState::Dormant, "Idle".to_owned(), None),
                    }
                }
            };

            let started_at = latest_run
                .as_ref()
                .map(|r| r.started_at.clone())
                .filter(|s| !s.trim().is_empty());
            let ended_at = latest_run
                .as_ref()
                .and_then(|r| r.ended_at.clone())
                .filter(|s| !s.trim().is_empty());
            let workspace = child.worktree.as_ref().and_then(|wt| {
                let checkout = wt.path.trim();
                (!checkout.is_empty() && checkout != parent_cwd.as_str()).then(|| {
                    SessionWorkspaceLease {
                        workspace_id: format!("ws:code:{}", bot_id.to_ascii_lowercase()),
                        mode: SessionWorkspaceMode::Code,
                        generation: 1,
                        checkout: Some(checkout.to_owned()),
                        profile_id: None,
                        preview_tab_id: None,
                        expires_at: None,
                        policy_revision: None,
                    }
                })
            });

            summaries.push(DelegatedBotSummary {
                thread_id: thread_id.to_owned(),
                bot_id,
                bot_name,
                role,
                face_shape,
                face_style,
                face_color,
                state,
                status_label,
                active_task_id: None,
                queue_depth: 0,
                worker_thread_id: Some(child.id),
                worktree: child.worktree.map(|w| w.branch),
                owned_paths: Vec::new(),
                context_percent: None,
                active_tool_calls: Vec::new(),
                last_error,
                last_summary: None,
                subagents: None,
                helpers: Vec::new(),
                attempt_id: None,
                attempt_number: None,
                started_at,
                ended_at,
                workspace,
            });
        }
        Ok(summaries)
    }

    fn attach_bot_helpers(&self, thread_id: &str, bots: &mut [DelegatedBotSummary]) -> Result<()> {
        use crate::crew::flow::helpers::{
            ActiveCrewHelper, HELPERS_MAX, NativeSubagentTracker, project_crew_outcomes,
            project_linked_subagents, scrub_display_text,
        };
        use crate::crew::flow::map::reports_subagents;

        if bots.is_empty() {
            return Ok(());
        }
        let (project_roster, global_roster, _) = self.rosters_for_thread(thread_id);
        let mut engines = Vec::with_capacity(bots.len());
        let mut reported = Vec::with_capacity(bots.len());
        let mut all_worker_ids = Vec::new();
        let mut reported_worker_ids = Vec::new();

        for bot in bots.iter_mut() {
            let engine = bot
                .worker_thread_id
                .as_deref()
                .and_then(|wid| self.store.thread(wid).ok().map(|t| t.engine))
                .or_else(|| {
                    [&project_roster, &global_roster]
                        .into_iter()
                        .flatten()
                        .find(|cfg| {
                            cfg.id.eq_ignore_ascii_case(&bot.bot_id)
                                || cfg.name.eq_ignore_ascii_case(&bot.bot_name)
                        })
                        .map(|cfg| cfg.provider.clone())
                })
                .unwrap_or_default();
            let is_reported = !engine.is_empty()
                && self
                    .engines
                    .engine_tier_and_family(&engine)
                    .is_some_and(|(tier, family)| reports_subagents(tier, &family));
            bot.subagents = Some(if is_reported {
                FlowSubagents::Reported
            } else {
                FlowSubagents::NotReported
            });
            if let Some(wid) = bot.worker_thread_id.as_ref() {
                all_worker_ids.push(wid.clone());
                if is_reported {
                    reported_worker_ids.push(wid.clone());
                }
            }
            engines.push(engine);
            reported.push(is_reported);
        }

        if all_worker_ids.is_empty() {
            for bot in bots.iter_mut() {
                bot.helpers.clear();
            }
            return Ok(());
        }

        let latest_runs = self.store.threads_latest_runs(&all_worker_ids)?;
        let reported_thread_runs: Vec<(String, String)> = reported_worker_ids
            .iter()
            .filter_map(|wid| {
                latest_runs
                    .get(wid)
                    .map(|run_id| (wid.clone(), run_id.clone()))
            })
            .collect();
        let native_events = self
            .store
            .run_subagent_activity_events(&reported_thread_runs)?;
        let subagents_by_parent = self.store.thread_subagents(&reported_worker_ids)?;
        let mut token_threads = Vec::new();
        for sub_rows in subagents_by_parent.values() {
            for sub in sub_rows {
                token_threads.push(sub.thread_id.clone());
            }
        }
        let tokens = self.store.threads_cumulative_tokens(&token_threads)?;
        let crew_outcomes = self.store.thread_crew_helper_outcomes(&all_worker_ids)?;

        struct OwnedActiveHelper {
            task_id: String,
            bot_name: String,
            engine: String,
            state: &'static str,
            caller_run_id: Option<String>,
        }
        let (live_trackers, active_by_caller) = {
            let worker_set: HashSet<&str> = all_worker_ids.iter().map(String::as_str).collect();
            let reg = self
                .crew
                .channel_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut trackers = HashMap::new();
            for wid in &reported_worker_ids {
                if let Some(active) = reg.active_by_child.get(wid)
                    && active.reports_subagents
                {
                    trackers.insert(wid.clone(), active.native_subagents.clone());
                }
            }
            let mut by_caller: HashMap<String, Vec<OwnedActiveHelper>> = HashMap::new();
            for run in reg.active_by_child.values() {
                if let Some(caller) = run.caller_thread_id.as_deref()
                    && worker_set.contains(caller)
                {
                    by_caller
                        .entry(caller.to_owned())
                        .or_default()
                        .push(OwnedActiveHelper {
                            task_id: run.task_id.clone(),
                            bot_name: run.bot_name.clone(),
                            engine: run.engine.clone(),
                            state: if run.waiting_approval {
                                "waiting_approval"
                            } else {
                                "running"
                            },
                            caller_run_id: run.batch_run_id.clone(),
                        });
                }
            }
            (trackers, by_caller)
        };

        let person = self.display_redactor()?;
        let scrub_title = |raw: &str| scrub_display_text(Some(&person), raw, 160);
        let scrub_engine = |raw: &str| scrub_display_text(Some(&person), raw, 60);

        for (idx, bot) in bots.iter_mut().enumerate() {
            let Some(wid) = bot.worker_thread_id.as_deref() else {
                bot.helpers.clear();
                continue;
            };
            let latest_run_id = latest_runs.get(wid).map(String::as_str);
            let mut seen_ids = BTreeSet::new();
            let mut combined = Vec::new();
            let engine = &engines[idx];

            if reported[idx] {
                let tracker = if let Some(raw_events) = native_events.get(wid)
                    && !raw_events.is_empty()
                {
                    let mut parsed = NativeSubagentTracker::default();
                    for raw in raw_events {
                        parsed.observe_json(raw);
                    }
                    parsed
                } else {
                    live_trackers.get(wid).cloned().unwrap_or_default()
                };
                seen_ids.extend(tracker.agent_thread_ids().map(str::to_owned));
                combined.extend(tracker.to_rows(engine, &scrub_title, &scrub_engine));
            }

            let active_refs: Vec<ActiveCrewHelper<'_>> = active_by_caller
                .get(wid)
                .map(|list| {
                    list.iter()
                        .map(|h| ActiveCrewHelper {
                            task_id: &h.task_id,
                            bot_name: &h.bot_name,
                            engine: &h.engine,
                            state: h.state,
                            caller_run_id: h.caller_run_id.as_deref(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            let persisted_outcomes = crew_outcomes.get(wid).map(Vec::as_slice).unwrap_or(&[]);
            if !persisted_outcomes.is_empty() || !active_refs.is_empty() {
                combined.extend(project_crew_outcomes(
                    persisted_outcomes,
                    &active_refs,
                    latest_run_id,
                    &mut seen_ids,
                    &scrub_title,
                    &scrub_engine,
                    engine,
                ));
            }

            if reported[idx]
                && let Some(sub_rows) = subagents_by_parent.get(wid)
            {
                combined.extend(project_linked_subagents(
                    sub_rows,
                    latest_run_id,
                    &tokens,
                    &mut seen_ids,
                    &scrub_title,
                    &scrub_engine,
                    &|title| parse_crew_subagent_bot_id(title).is_some(),
                ));
            }

            combined.truncate(HELPERS_MAX);
            bot.helpers = combined;
        }
        Ok(())
    }

    pub fn crew_thread_bots(&self, thread_id: &str) -> Result<ThreadBotsResponse> {
        self.crew_preview_only()?;
        require_non_empty_id("thread_id", thread_id)?;
        let persisted = self.persisted_channel_bots(thread_id)?;
        let mut snapshot = self
            .crew
            .channels
            .merge_persisted_bots(thread_id, persisted);
        self.attach_bot_helpers(thread_id, &mut snapshot.bots)?;
        snapshot.goal = self.crew_goal_snapshot(thread_id)?;
        let thread = self.store.thread(thread_id).ok();
        let profile = thread
            .as_ref()
            .and_then(|thread| self.project_crew_store().profile(&thread.project_id).ok());
        snapshot.policy = profile.as_ref().map(|profile| profile.policy_read());
        snapshot.goal_status = snapshot.goal.as_ref().map(goal_status_read);
        if let Some(thread) = thread.as_ref() {
            let resolved = self.resolve_chief_comms_mode(thread);
            snapshot.chief_comms_mode = self
                .store
                .crew_thread_chief_comms_mode(thread_id)
                .ok()
                .flatten();
            snapshot.effective_chief_comms_mode = Some(resolved.effective);
            snapshot.chief_comms_downgrade_reason = resolved.downgrade_reason;
        }
        Ok(snapshot)
    }

    pub fn crew_thread_channel_snapshot(&self, thread_id: &str) -> Result<ThreadChannelEvent> {
        self.crew_preview_only()?;
        require_non_empty_id("thread_id", thread_id)?;
        let persisted = self.persisted_channel_bots(thread_id)?;
        let (mut current, seq) = self
            .crew
            .channels
            .merge_persisted_bots_with_seq(thread_id, persisted);
        self.attach_bot_helpers(thread_id, &mut current.bots)?;
        Ok(ThreadChannelEvent {
            handoff: None,
            thread_id: current.thread_id,
            state: current.state,
            bots: current.bots,
            timestamp: crate::util::now(),
            seq: Some(seq),
        })
    }

    pub fn crew_subscribe_thread_channel(&self) -> Result<broadcast::Receiver<ThreadChannelEvent>> {
        self.crew_preview_only()?;
        Ok(self.crew.channels.subscribe())
    }

    pub fn crew_subscribe_thread_channel_for(
        &self,
        thread_id: &str,
    ) -> Result<broadcast::Receiver<ThreadChannelEvent>> {
        self.crew_preview_only()?;
        require_non_empty_id("thread_id", thread_id)?;
        Ok(self.crew.channels.subscribe_thread(thread_id))
    }
}
