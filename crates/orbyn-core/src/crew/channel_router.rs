//! Region B — Thread & Chief of Staff Router (`ThreadChannelService`).
//!
//! Enforces:
//! - `NoSilentModelSwap` + `SetupGate`: Team threads with `profile.state != Ready` enter
//!   `SetupGate` unless the user explicitly sets `run_solo_once` (`SetupGate -> CoSDirect`).
//! - `DeterministicFirst` (`llm_routing_calls == 0`): `@Name` (single or multiple), `@everyone`,
//!   `reply_to_task_id`, and `"continue"` / `"resume"` route with zero LLM routing calls.
//! - `IndependentReviewGate`: substantial Builder diffs (including direct `@builder` dispatches)
//!   cannot close without an independent `Reviewer`-role `Approve` verdict + passing `AnswerKey`
//!   checks, with bounded review rounds (`MAX_REVIEW_ROUNDS`).
//! - `NoSidebarSpam`: delegated bot sessions belong strictly to `parent_thread_id` and are
//!   surfaced only via per-thread `DelegatedBotSummary` records + SSE broadcasts.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use orbyn_contracts::{
    BotQueueItem, BotSessionState, CrewBotConfig, CrewBotRole, CrewGlobalSettings, CrewThreadMode,
    DelegatedBotSummary, ProjectCrewProfile, ProjectCrewProfileState, ThreadBotsResponse,
    ThreadChannelEvent, ThreadChannelState, ThreadPostDecision, ThreadPostRequest,
    ThreadRouteTarget,
};
use tokio::sync::broadcast;

use crate::conversation::automations::rfc3339;
use crate::crew::bot_drain::BotDrainScheduler;
use crate::error::{CoreError, Result};
use crate::util::{new_id, unix_now};

const CHANNEL_BROADCAST_CAPACITY: usize = 256;
/// Maximum bounded `Reviewer REQUEST_CHANGES -> Dispatched` fix rounds before human escalation.
pub const MAX_REVIEW_ROUNDS: u32 = 3;

/// Reviewer verdict for `IndependentReviewGate`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewVerdict {
    Approve,
    RequestChanges,
}

#[derive(Clone, Debug)]
struct TrackedTask {
    task_id: String,
    bot_id: String,
    is_builder_root: bool,
    paused: bool,
    reported: bool,
}

#[derive(Clone, Debug, Default)]
struct ThreadChannelRecord {
    state: ThreadChannelState,
    bots: HashMap<String, DelegatedBotSummary>,
    known_roles: HashMap<String, CrewBotRole>,
    tasks: Vec<TrackedTask>,
    has_substantial_builder_diff: bool,
    reviewer_approved: bool,
    checks_passed: bool,
    review_rounds: u32,
}

impl ThreadChannelRecord {
    fn sorted_bots(&self) -> Vec<DelegatedBotSummary> {
        let mut list: Vec<DelegatedBotSummary> = self.bots.values().cloned().collect();
        list.sort_by(|a, b| a.bot_id.cmp(&b.bot_id));
        list
    }

    fn is_in_active_engineering_flow(&self) -> bool {
        matches!(
            self.state,
            ThreadChannelState::Dispatched
                | ThreadChannelState::Reviewing
                | ThreadChannelState::Verifying
        )
    }

    fn sync_roles_from(&mut self, profile: &ProjectCrewProfile) {
        for bot in &profile.roster {
            self.known_roles.insert(bot.id.clone(), bot.role);
        }
    }
}

fn status_label_for(state: BotSessionState) -> String {
    match state {
        BotSessionState::Dormant => "Idle".to_owned(),
        BotSessionState::Queued => "Queued".to_owned(),
        BotSessionState::Acquiring => "Starting".to_owned(),
        BotSessionState::Executing => "Working".to_owned(),
        BotSessionState::Compacting => "Compacting".to_owned(),
        BotSessionState::Paused => "Waiting on you".to_owned(),
        BotSessionState::Retired => "Retired".to_owned(),
    }
}

fn summary_from_config(
    thread_id: &str,
    bot: &CrewBotConfig,
    state: BotSessionState,
    active_task_id: Option<String>,
    queue_depth: u32,
) -> DelegatedBotSummary {
    DelegatedBotSummary {
        thread_id: thread_id.to_owned(),
        bot_id: bot.id.clone(),
        bot_name: bot.name.clone(),
        role: bot.role,
        face_shape: bot.face_shape,
        face_color: bot.face_color.clone(),
        state,
        status_label: status_label_for(state),
        active_task_id,
        queue_depth,
    }
}

/// Extracts `@token` mentions in order from message text (lowercased, without leading `@`).
fn extract_mentions(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.split_whitespace() {
        if let Some(rest) = raw.strip_prefix('@') {
            let cleaned = rest
                .trim_end_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '-')
                .to_ascii_lowercase();
            if !cleaned.is_empty() {
                out.push(cleaned);
            }
        }
    }
    out
}

fn is_continue_command(text: &str) -> bool {
    let normalized = text
        .trim()
        .trim_end_matches(['.', '!', '?'])
        .to_ascii_lowercase();
    matches!(normalized.as_str(), "continue" | "resume")
}

fn is_question_or_small_edit(request: &ThreadPostRequest) -> bool {
    // Explicit substantial-change hints always force CoSPlan even if phrased as a question.
    if request.requires_new_test {
        return false;
    }
    if let Some(files) = request.estimated_files {
        return files <= 2;
    }
    let trimmed = request.text.trim();
    if trimmed.ends_with('?') {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    const QUESTION_PREFIXES: &[&str] = &[
        "what ",
        "why ",
        "how ",
        "where ",
        "when ",
        "who ",
        "explain ",
        "summarize ",
        "can you explain",
    ];
    QUESTION_PREFIXES
        .iter()
        .any(|prefix| lower.starts_with(prefix))
}

fn is_builder_writer(cfg: &CrewBotConfig) -> bool {
    cfg.role == CrewBotRole::Builder || cfg.worktree_isolated
}

/// Owner of Region B (`ThreadChannelState`), deterministic-first routing, and `IndependentReviewGate`.
pub struct ThreadChannelService {
    threads: Mutex<HashMap<String, ThreadChannelRecord>>,
    scheduler: Arc<BotDrainScheduler>,
    events: broadcast::Sender<ThreadChannelEvent>,
}

impl ThreadChannelService {
    pub fn new(scheduler: Arc<BotDrainScheduler>) -> Self {
        let (events, _) = broadcast::channel(CHANNEL_BROADCAST_CAPACITY);
        Self {
            threads: Mutex::new(HashMap::new()),
            scheduler,
            events,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<ThreadChannelEvent> {
        self.events.subscribe()
    }

    fn emit(&self, thread_id: &str, state: ThreadChannelState, bots: Vec<DelegatedBotSummary>) {
        let event = ThreadChannelEvent {
            thread_id: thread_id.to_owned(),
            state,
            bots,
            timestamp: rfc3339(unix_now()).unwrap_or_default(),
        };
        let _ = self.events.send(event);
    }

    /// Reads the current channel state and nested delegated bot summaries for `thread_id`.
    pub fn thread_bots(&self, thread_id: &str) -> ThreadBotsResponse {
        let threads = self.threads.lock().expect("channel_router mutex poisoned");
        match threads.get(thread_id) {
            Some(rec) => ThreadBotsResponse {
                thread_id: thread_id.to_owned(),
                state: rec.state,
                bots: rec.sorted_bots(),
            },
            None => ThreadBotsResponse {
                thread_id: thread_id.to_owned(),
                state: ThreadChannelState::Idle,
                bots: Vec::new(),
            },
        }
    }

    /// Builds a fresh snapshot `ThreadChannelEvent` with a real RFC 3339 timestamp for SSE streams.
    pub fn snapshot_event(&self, thread_id: &str) -> ThreadChannelEvent {
        let current = self.thread_bots(thread_id);
        ThreadChannelEvent {
            thread_id: current.thread_id,
            state: current.state,
            bots: current.bots,
            timestamp: rfc3339(unix_now()).unwrap_or_default(),
        }
    }

    /// Transitions `SetupGate -> Routing` once the project's profile becomes `Ready`.
    pub fn on_profile_ready(&self, thread_id: &str) -> Result<ThreadChannelState> {
        let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
        let rec = threads.entry(thread_id.to_owned()).or_default();
        if rec.state != ThreadChannelState::SetupGate {
            return Err(CoreError::Invalid(format!(
                "thread '{thread_id}' is in state {:?}, expected SetupGate",
                rec.state
            )));
        }
        rec.state = ThreadChannelState::Routing;
        let bots = rec.sorted_bots();
        drop(threads);
        self.emit(thread_id, ThreadChannelState::Routing, bots);
        Ok(ThreadChannelState::Routing)
    }

    /// Routes a posted message through Region B, enforcing `NoSilentModelSwap`, `SetupGate`,
    /// `DeterministicFirst`, and `NoSidebarSpam`.
    pub fn post(
        &self,
        thread_id: &str,
        request: &ThreadPostRequest,
        profile: &ProjectCrewProfile,
        global: &CrewGlobalSettings,
    ) -> Result<ThreadPostDecision> {
        if thread_id.trim().is_empty() {
            return Err(CoreError::Invalid("thread_id must not be empty".into()));
        }
        if request.text.trim().is_empty() {
            return Err(CoreError::Invalid("message text must not be empty".into()));
        }

        let effective_mode = request
            .mode
            .or(profile.default_thread_mode)
            .unwrap_or(global.default_thread_mode);

        // Solo mode bypasses Crew setup gate and routes directly to CoSDirect.
        // Never overwrite an active Dispatched/Reviewing/Verifying flow.
        if effective_mode == CrewThreadMode::Solo {
            let (state, bots) = {
                let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
                let rec = threads.entry(thread_id.to_owned()).or_default();
                rec.sync_roles_from(profile);
                if !rec.is_in_active_engineering_flow() {
                    rec.state = ThreadChannelState::CoSDirect;
                }
                (rec.state, rec.sorted_bots())
            };
            self.emit(thread_id, state, bots.clone());
            return Ok(ThreadPostDecision {
                thread_id: thread_id.to_owned(),
                state,
                target: ThreadRouteTarget::CoSDirect,
                llm_routing_calls: 0,
                stale_reasons: Vec::new(),
                delegated_bots: bots,
            });
        }

        // Team mode: enforce SetupGate & NoSilentModelSwap when profile != Ready.
        if profile.state != ProjectCrewProfileState::Ready {
            let (target, desired_state) = if request.run_solo_once {
                (ThreadRouteTarget::CoSDirect, ThreadChannelState::CoSDirect)
            } else {
                (ThreadRouteTarget::SetupGate, ThreadChannelState::SetupGate)
            };
            let (state, bots) = {
                let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
                let rec = threads.entry(thread_id.to_owned()).or_default();
                rec.sync_roles_from(profile);
                if !rec.is_in_active_engineering_flow() {
                    rec.state = desired_state;
                }
                (rec.state, rec.sorted_bots())
            };
            self.emit(thread_id, state, bots.clone());
            return Ok(ThreadPostDecision {
                thread_id: thread_id.to_owned(),
                state,
                target,
                llm_routing_calls: 0,
                stale_reasons: profile.stale_reasons.clone(),
                delegated_bots: bots,
            });
        }

        let enabled_bots: Vec<&CrewBotConfig> =
            profile.roster.iter().filter(|b| b.enabled).collect();

        // 1. DeterministicFirst: reply_to_task_id (0 LLM calls).
        if let Some(reply_task_id) = request
            .reply_to_task_id
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            let (bot_id, bots) = {
                let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
                let rec = threads.get_mut(thread_id).ok_or_else(|| {
                    CoreError::NotFound(format!("task '{reply_task_id}' in thread '{thread_id}'"))
                })?;
                rec.sync_roles_from(profile);
                let found_bot_id = rec
                    .tasks
                    .iter()
                    .rev()
                    .find(|t| t.task_id == reply_task_id)
                    .map(|t| t.bot_id.clone())
                    .ok_or_else(|| {
                        CoreError::NotFound(format!(
                            "task '{reply_task_id}' in thread '{thread_id}'"
                        ))
                    })?;

                let cfg = enabled_bots
                    .iter()
                    .find(|b| b.id == found_bot_id)
                    .copied()
                    .ok_or_else(|| {
                        CoreError::Invalid(format!(
                            "bot '{found_bot_id}' for task '{reply_task_id}' is disabled or removed"
                        ))
                    })?;

                let snap = self.enqueue_for_bot(
                    thread_id,
                    &profile.project_id,
                    cfg,
                    reply_task_id.to_owned(),
                    &request.text,
                )?;
                rec.bots.insert(
                    cfg.id.clone(),
                    summary_from_config(
                        thread_id,
                        cfg,
                        snap.state,
                        snap.active_task_id.or(Some(reply_task_id.to_owned())),
                        snap.queue_depth,
                    ),
                );
                rec.state = ThreadChannelState::Dispatched;
                (found_bot_id, rec.sorted_bots())
            };
            self.emit(thread_id, ThreadChannelState::Dispatched, bots.clone());
            return Ok(ThreadPostDecision {
                thread_id: thread_id.to_owned(),
                state: ThreadChannelState::Dispatched,
                target: ThreadRouteTarget::ReplyToTask {
                    task_id: reply_task_id.to_owned(),
                    bot_id,
                },
                llm_routing_calls: 0,
                stale_reasons: Vec::new(),
                delegated_bots: bots,
            });
        }

        // 2. DeterministicFirst: "continue" / "resume" (0 LLM calls).
        if is_continue_command(&request.text) {
            let (task_id, bot_id, bots) = {
                let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
                let rec = threads.entry(thread_id.to_owned()).or_default();
                rec.sync_roles_from(profile);
                let (task_id, bot_id) = rec
                    .tasks
                    .iter()
                    .rev()
                    .find(|t| t.paused)
                    .map(|t| (t.task_id.clone(), t.bot_id.clone()))
                    .ok_or_else(|| {
                        CoreError::Invalid("no paused or stopped task to continue".into())
                    })?;

                // Sync with BotDrainScheduler if the session is Paused (enforces max_parallel_bots & SingleWriteLease).
                let next_bot_state = if let Some(snap) = self.scheduler.snapshot(thread_id, &bot_id)
                {
                    if snap.state == BotSessionState::Paused {
                        self.scheduler
                            .resume(thread_id, &bot_id, profile.max_parallel_bots)?
                            .state
                    } else {
                        BotSessionState::Executing
                    }
                } else {
                    BotSessionState::Executing
                };

                if let Some(paused_task) = rec
                    .tasks
                    .iter_mut()
                    .rev()
                    .find(|t| t.task_id == task_id && t.paused)
                {
                    paused_task.paused = false;
                }
                if let Some(summary) = rec.bots.get_mut(&bot_id) {
                    summary.state = next_bot_state;
                    summary.status_label = status_label_for(next_bot_state);
                }
                rec.state = ThreadChannelState::Dispatched;
                (task_id, bot_id, rec.sorted_bots())
            };
            self.emit(thread_id, ThreadChannelState::Dispatched, bots.clone());
            return Ok(ThreadPostDecision {
                thread_id: thread_id.to_owned(),
                state: ThreadChannelState::Dispatched,
                target: ThreadRouteTarget::Continue { task_id, bot_id },
                llm_routing_calls: 0,
                stale_reasons: Vec::new(),
                delegated_bots: bots,
            });
        }

        // 3. DeterministicFirst: @everyone and @Name (single or multiple, 0 LLM calls).
        let mentions = extract_mentions(&request.text);
        if mentions.iter().any(|m| m == "everyone") {
            if enabled_bots.is_empty() {
                return Err(CoreError::Invalid(
                    "no enabled bots in project crew profile".into(),
                ));
            }
            let (bot_ids, bots) =
                self.dispatch_to_bots(thread_id, profile, &enabled_bots, &request.text)?;
            self.emit(thread_id, ThreadChannelState::Dispatched, bots.clone());
            return Ok(ThreadPostDecision {
                thread_id: thread_id.to_owned(),
                state: ThreadChannelState::Dispatched,
                target: ThreadRouteTarget::Everyone { bot_ids },
                llm_routing_calls: 0,
                stale_reasons: Vec::new(),
                delegated_bots: bots,
            });
        }

        let mut matched_bots: Vec<&CrewBotConfig> = Vec::new();
        let mut seen_bot_ids: HashSet<String> = HashSet::new();
        for mention in &mentions {
            if let Some(cfg) = enabled_bots.iter().find(|b| {
                b.id.to_ascii_lowercase() == *mention || b.name.to_ascii_lowercase() == *mention
            }) && seen_bot_ids.insert(cfg.id.clone())
            {
                matched_bots.push(cfg);
            }
        }
        if !matched_bots.is_empty() {
            let (bot_ids, bots) =
                self.dispatch_to_bots(thread_id, profile, &matched_bots, &request.text)?;
            let target = if bot_ids.len() == 1 {
                ThreadRouteTarget::DirectBot {
                    bot_id: bot_ids.into_iter().next().expect("checked len == 1"),
                }
            } else {
                ThreadRouteTarget::DirectBots { bot_ids }
            };
            self.emit(thread_id, ThreadChannelState::Dispatched, bots.clone());
            return Ok(ThreadPostDecision {
                thread_id: thread_id.to_owned(),
                state: ThreadChannelState::Dispatched,
                target,
                llm_routing_calls: 0,
                stale_reasons: Vec::new(),
                delegated_bots: bots,
            });
        }

        // 4. Non-deterministic prompts: CoS routing (1 LLM routing call).
        if is_question_or_small_edit(request) {
            let (state, bots) = {
                let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
                let rec = threads.entry(thread_id.to_owned()).or_default();
                rec.sync_roles_from(profile);
                if !rec.is_in_active_engineering_flow() {
                    rec.state = ThreadChannelState::CoSDirect;
                }
                (rec.state, rec.sorted_bots())
            };
            self.emit(thread_id, state, bots.clone());
            return Ok(ThreadPostDecision {
                thread_id: thread_id.to_owned(),
                state,
                target: ThreadRouteTarget::CoSDirect,
                llm_routing_calls: 1,
                stale_reasons: Vec::new(),
                delegated_bots: bots,
            });
        }

        // Substantial engineering request -> CoSPlan -> Dispatched.
        let builder_cfg = enabled_bots
            .iter()
            .find(|b| b.role == CrewBotRole::Builder)
            .or_else(|| enabled_bots.first())
            .copied()
            .ok_or_else(|| {
                CoreError::Invalid("no enabled builder bot in project crew profile".into())
            })?;

        let (_, bots) = self.dispatch_to_bots(thread_id, profile, &[builder_cfg], &request.text)?;
        self.emit(thread_id, ThreadChannelState::Dispatched, bots.clone());
        Ok(ThreadPostDecision {
            thread_id: thread_id.to_owned(),
            state: ThreadChannelState::Dispatched,
            target: ThreadRouteTarget::CoSPlan,
            llm_routing_calls: 1,
            stale_reasons: Vec::new(),
            delegated_bots: bots,
        })
    }

    /// Atomically validates and dispatches tasks to `targets`, updating `IndependentReviewGate`
    /// tracking whenever any builder/writer bot is dispatched.
    fn dispatch_to_bots(
        &self,
        thread_id: &str,
        profile: &ProjectCrewProfile,
        targets: &[&CrewBotConfig],
        prompt: &str,
    ) -> Result<(Vec<String>, Vec<DelegatedBotSummary>)> {
        // Pre-validate that no target session is Retired before enqueueing any of them.
        for cfg in targets {
            if let Some(snap) = self.scheduler.snapshot(thread_id, &cfg.id)
                && snap.state == BotSessionState::Retired
            {
                return Err(CoreError::Invalid(format!(
                    "bot session ({thread_id}, {}) is retired and cannot accept new tasks",
                    cfg.id
                )));
            }
        }

        let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
        let rec = threads.entry(thread_id.to_owned()).or_default();
        rec.sync_roles_from(profile);

        let mut bot_ids = Vec::with_capacity(targets.len());
        for cfg in targets {
            let task_id = format!("task-{}", new_id());
            let snap =
                self.enqueue_for_bot(thread_id, &profile.project_id, cfg, task_id.clone(), prompt)?;
            let builder_root = is_builder_writer(cfg);
            rec.tasks.push(TrackedTask {
                task_id: task_id.clone(),
                bot_id: cfg.id.clone(),
                is_builder_root: builder_root,
                paused: false,
                reported: false,
            });
            if builder_root {
                rec.has_substantial_builder_diff = true;
                rec.reviewer_approved = false;
                rec.checks_passed = false;
            }
            rec.bots.insert(
                cfg.id.clone(),
                summary_from_config(
                    thread_id,
                    cfg,
                    snap.state,
                    snap.active_task_id.or(Some(task_id)),
                    snap.queue_depth,
                ),
            );
            bot_ids.push(cfg.id.clone());
        }
        rec.state = ThreadChannelState::Dispatched;
        Ok((bot_ids, rec.sorted_bots()))
    }

    fn enqueue_for_bot(
        &self,
        thread_id: &str,
        project_id: &str,
        cfg: &CrewBotConfig,
        task_id: String,
        prompt: &str,
    ) -> Result<orbyn_contracts::BotDrainSnapshot> {
        self.scheduler.enqueue(BotQueueItem {
            task_id,
            thread_id: thread_id.to_owned(),
            project_id: project_id.to_owned(),
            bot_id: cfg.id.clone(),
            prompt: prompt.to_owned(),
            cursor: 0,
            owned_paths: Vec::new(),
            worktree_path: None,
            is_writer: cfg.worktree_isolated,
            depth: 0,
            provider: Some(cfg.provider.clone()),
            model: Some(cfg.model.clone()),
            effort: Some(cfg.effort),
            enqueued_at: rfc3339(unix_now()).unwrap_or_default(),
        })
    }

    /// Marks a tracked task as paused/stopped so deterministic `"continue"` can resume it,
    /// syncing with `BotDrainScheduler` if the bot is currently `Executing`.
    pub fn mark_task_paused(&self, thread_id: &str, task_id: &str) -> Result<()> {
        let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
        let rec = threads
            .get_mut(thread_id)
            .ok_or_else(|| CoreError::NotFound(format!("thread '{thread_id}'")))?;
        let bot_id = rec
            .tasks
            .iter()
            .find(|t| t.task_id == task_id)
            .map(|t| t.bot_id.clone())
            .ok_or_else(|| CoreError::NotFound(format!("task '{task_id}'")))?;

        if let Some(snap) = self.scheduler.snapshot(thread_id, &bot_id)
            && snap.state == BotSessionState::Executing
        {
            self.scheduler.pause(thread_id, &bot_id)?;
        }

        if let Some(task) = rec.tasks.iter_mut().find(|t| t.task_id == task_id) {
            task.paused = true;
        }
        if let Some(bot) = rec.bots.get_mut(&bot_id) {
            bot.state = BotSessionState::Paused;
            bot.status_label = status_label_for(BotSessionState::Paused);
        }
        Ok(())
    }

    /// Reports a builder root task done; when all builder root tasks are reported, transitions
    /// `Dispatched -> Reviewing`.
    pub fn report_builder_task(
        &self,
        thread_id: &str,
        task_id: &str,
    ) -> Result<ThreadChannelState> {
        let (state, bots) = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let rec = threads
                .get_mut(thread_id)
                .ok_or_else(|| CoreError::NotFound(format!("thread '{thread_id}'")))?;
            if rec.state != ThreadChannelState::Dispatched {
                return Err(CoreError::Invalid(format!(
                    "cannot report builder task in state {:?}",
                    rec.state
                )));
            }
            let task = rec
                .tasks
                .iter_mut()
                .find(|t| t.task_id == task_id && t.is_builder_root)
                .ok_or_else(|| CoreError::NotFound(format!("builder task '{task_id}'")))?;
            task.reported = true;
            let all_reported = rec
                .tasks
                .iter()
                .filter(|t| t.is_builder_root)
                .all(|t| t.reported);
            if all_reported {
                rec.state = ThreadChannelState::Reviewing;
            }
            (rec.state, rec.sorted_bots())
        };
        self.emit(thread_id, state, bots);
        Ok(state)
    }

    /// Records an independent `Reviewer` verdict (`IndependentReviewGate`).
    ///
    /// - Verifies `reviewer_bot_id` has `CrewBotRole::Reviewer`.
    /// - Rejects self-review (a builder bot cannot review its own root task).
    /// - Enforces bounded review rounds (`MAX_REVIEW_ROUNDS`).
    /// - `RequestChanges` -> `Reviewing -> Dispatched` (bounded fix turn).
    /// - `Approve` -> `Reviewing -> Verifying`.
    pub fn record_review_verdict(
        &self,
        thread_id: &str,
        reviewer_bot_id: &str,
        verdict: ReviewVerdict,
    ) -> Result<ThreadChannelState> {
        let (state, bots) = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let rec = threads
                .get_mut(thread_id)
                .ok_or_else(|| CoreError::NotFound(format!("thread '{thread_id}'")))?;
            if rec.state != ThreadChannelState::Reviewing {
                return Err(CoreError::Invalid(format!(
                    "cannot record review verdict in state {:?}; expected Reviewing",
                    rec.state
                )));
            }
            let is_author = rec
                .tasks
                .iter()
                .any(|t| t.is_builder_root && t.bot_id == reviewer_bot_id);
            if is_author {
                return Err(CoreError::Invalid(format!(
                    "IndependentReviewGate: bot '{reviewer_bot_id}' authored the builder diff and cannot approve its own review"
                )));
            }
            let role = rec.known_roles.get(reviewer_bot_id).copied();
            if role != Some(CrewBotRole::Reviewer) {
                return Err(CoreError::Invalid(format!(
                    "IndependentReviewGate: bot '{reviewer_bot_id}' is not a Reviewer (role = {role:?})"
                )));
            }
            match verdict {
                ReviewVerdict::RequestChanges => {
                    if rec.review_rounds >= MAX_REVIEW_ROUNDS {
                        return Err(CoreError::Invalid(format!(
                            "IndependentReviewGate: bounded review limit ({MAX_REVIEW_ROUNDS} rounds) reached; escalate to human"
                        )));
                    }
                    rec.review_rounds += 1;
                    rec.reviewer_approved = false;
                    rec.checks_passed = false;
                    for task in rec.tasks.iter_mut().filter(|t| t.is_builder_root) {
                        task.reported = false;
                    }
                    rec.state = ThreadChannelState::Dispatched;
                }
                ReviewVerdict::Approve => {
                    rec.review_rounds += 1;
                    rec.reviewer_approved = true;
                    rec.state = ThreadChannelState::Verifying;
                }
            }
            (rec.state, rec.sorted_bots())
        };
        self.emit(thread_id, state, bots);
        Ok(state)
    }

    /// Records `AnswerKey` verification result (`Verifying -> Idle` on pass, `Verifying -> Dispatched` on failure).
    pub fn record_verification_result(
        &self,
        thread_id: &str,
        checks_passed: bool,
    ) -> Result<ThreadChannelState> {
        let (state, bots) = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let rec = threads
                .get_mut(thread_id)
                .ok_or_else(|| CoreError::NotFound(format!("thread '{thread_id}'")))?;
            if rec.state != ThreadChannelState::Verifying {
                return Err(CoreError::Invalid(format!(
                    "cannot record verification in state {:?}; expected Verifying",
                    rec.state
                )));
            }
            if !rec.reviewer_approved {
                return Err(CoreError::Invalid(
                    "IndependentReviewGate: cannot verify before independent Reviewer APPROVE"
                        .into(),
                ));
            }
            if checks_passed {
                rec.checks_passed = true;
                rec.state = ThreadChannelState::Idle;
            } else {
                rec.checks_passed = false;
                rec.reviewer_approved = false;
                for task in rec.tasks.iter_mut().filter(|t| t.is_builder_root) {
                    task.reported = false;
                }
                rec.state = ThreadChannelState::Dispatched;
            }
            (rec.state, rec.sorted_bots())
        };
        self.emit(thread_id, state, bots);
        Ok(state)
    }

    /// Enforces `IndependentReviewGate` when closing a substantial builder diff.
    pub fn close_substantial_work(&self, thread_id: &str) -> Result<ThreadChannelState> {
        let threads = self.threads.lock().expect("channel_router mutex poisoned");
        let rec = threads
            .get(thread_id)
            .ok_or_else(|| CoreError::NotFound(format!("thread '{thread_id}'")))?;
        if rec.has_substantial_builder_diff && (!rec.reviewer_approved || !rec.checks_passed) {
            return Err(CoreError::Invalid(
                "IndependentReviewGate: substantial builder diff cannot close without independent Reviewer APPROVE and passing AnswerKey checks"
                    .into(),
            ));
        }
        Ok(rec.state)
    }

    /// Completes a `CoSDirect` reply (`CoSDirect -> Idle`).
    pub fn complete_cos_direct(&self, thread_id: &str) -> Result<ThreadChannelState> {
        let (state, bots) = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let rec = threads
                .get_mut(thread_id)
                .ok_or_else(|| CoreError::NotFound(format!("thread '{thread_id}'")))?;
            if rec.state != ThreadChannelState::CoSDirect {
                return Err(CoreError::Invalid(format!(
                    "expected CoSDirect, found {:?}",
                    rec.state
                )));
            }
            rec.state = ThreadChannelState::Idle;
            (rec.state, rec.sorted_bots())
        };
        self.emit(thread_id, state, bots);
        Ok(state)
    }

    /// Stops all delegated work in a thread (`Dispatched -> Idle`) and releases all scheduler leases/queues.
    pub fn stop_all(&self, thread_id: &str) -> ThreadChannelState {
        self.scheduler.stop_thread(thread_id);
        let bots = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let rec = threads.entry(thread_id.to_owned()).or_default();
            rec.state = ThreadChannelState::Idle;
            for bot in rec.bots.values_mut() {
                bot.state = BotSessionState::Dormant;
                bot.status_label = status_label_for(BotSessionState::Dormant);
                bot.queue_depth = 0;
            }
            rec.sorted_bots()
        };
        self.emit(thread_id, ThreadChannelState::Idle, bots);
        ThreadChannelState::Idle
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_contracts::{BotEffort, BotFaceShape};

    fn ready_profile() -> ProjectCrewProfile {
        let mut p = ProjectCrewProfile::unconfigured("proj-1");
        p.state = ProjectCrewProfileState::Ready;
        p.roster = vec![
            CrewBotConfig {
                id: "builder".to_owned(),
                name: "Builder".to_owned(),
                role: CrewBotRole::Builder,
                face_shape: BotFaceShape::Squircle,
                face_color: "#4F8EF7".to_owned(),
                provider: "codex".to_owned(),
                model: "default".to_owned(),
                effort: BotEffort::High,
                worktree_isolated: true,
                enabled: true,
            },
            CrewBotConfig {
                id: "reviewer".to_owned(),
                name: "Reviewer".to_owned(),
                role: CrewBotRole::Reviewer,
                face_shape: BotFaceShape::Hex,
                face_color: "#22C55E".to_owned(),
                provider: "claude".to_owned(),
                model: "default".to_owned(),
                effort: BotEffort::High,
                worktree_isolated: false,
                enabled: true,
            },
            CrewBotConfig {
                id: "designer".to_owned(),
                name: "Designer".to_owned(),
                role: CrewBotRole::Designer,
                face_shape: BotFaceShape::Circle,
                face_color: "#A855F7".to_owned(),
                provider: "claude".to_owned(),
                model: "default".to_owned(),
                effort: BotEffort::Medium,
                worktree_isolated: true,
                enabled: true,
            },
        ];
        p
    }

    fn post_req(text: &str) -> ThreadPostRequest {
        ThreadPostRequest {
            project_id: "proj-1".to_owned(),
            text: text.to_owned(),
            mode: None,
            reply_to_task_id: None,
            run_solo_once: false,
            estimated_files: None,
            requires_new_test: false,
        }
    }

    #[test]
    fn setup_gate_blocks_stale_or_unconfigured_unless_run_solo_once() {
        let sched = Arc::new(BotDrainScheduler::new());
        let svc = ThreadChannelService::new(sched);
        let global = CrewGlobalSettings::default();

        let mut stale = ready_profile();
        stale.state = ProjectCrewProfileState::Stale;
        stale.stale_reasons = vec!["bot 'Builder' provider 'codex' is signed out".to_owned()];

        let decision = svc
            .post("th-1", &post_req("Implement auth"), &stale, &global)
            .unwrap();
        assert_eq!(decision.state, ThreadChannelState::SetupGate);
        assert_eq!(decision.target, ThreadRouteTarget::SetupGate);
        assert_eq!(decision.llm_routing_calls, 0);
        assert_eq!(decision.stale_reasons.len(), 1);

        let mut solo_once = post_req("Implement auth");
        solo_once.run_solo_once = true;
        let decision = svc.post("th-1", &solo_once, &stale, &global).unwrap();
        assert_eq!(decision.state, ThreadChannelState::CoSDirect);
        assert_eq!(decision.target, ThreadRouteTarget::CoSDirect);
        assert_eq!(decision.llm_routing_calls, 0);
    }

    #[test]
    fn deterministic_first_routes_single_and_multi_mentions_everyone_reply_and_continue() {
        let sched = Arc::new(BotDrainScheduler::new());
        let svc = ThreadChannelService::new(sched.clone());
        let profile = ready_profile();
        let global = CrewGlobalSettings::default();

        // Single @Name
        let d = svc
            .post("th-1", &post_req("@reviewer check this"), &profile, &global)
            .unwrap();
        assert_eq!(d.llm_routing_calls, 0);
        assert_eq!(d.state, ThreadChannelState::Dispatched);
        assert_eq!(
            d.target,
            ThreadRouteTarget::DirectBot {
                bot_id: "reviewer".to_owned()
            }
        );
        assert_eq!(d.delegated_bots[0].thread_id, "th-1");

        // Multiple @Name mentions in one message
        let d_multi = svc
            .post(
                "th-multi",
                &post_req("@builder and @designer align on the header"),
                &profile,
                &global,
            )
            .unwrap();
        assert_eq!(d_multi.llm_routing_calls, 0);
        assert_eq!(
            d_multi.target,
            ThreadRouteTarget::DirectBots {
                bot_ids: vec!["builder".to_owned(), "designer".to_owned()]
            }
        );

        // @everyone
        let d = svc
            .post("th-2", &post_req("@everyone sync up"), &profile, &global)
            .unwrap();
        assert_eq!(d.llm_routing_calls, 0);
        assert_eq!(
            d.target,
            ThreadRouteTarget::Everyone {
                bot_ids: vec![
                    "builder".to_owned(),
                    "reviewer".to_owned(),
                    "designer".to_owned()
                ]
            }
        );

        // Unknown reply_to_task_id -> NotFound (never falls back to first bot!)
        let mut bad_reply = post_req("follow up");
        bad_reply.reply_to_task_id = Some("nonexistent-task".to_owned());
        assert!(matches!(
            svc.post("th-2", &bad_reply, &profile, &global),
            Err(CoreError::NotFound(_))
        ));

        // Valid reply_to_task_id -> ReplyToTask (0 LLM calls)
        let task_id = d
            .delegated_bots
            .iter()
            .find(|b| b.bot_id == "builder")
            .unwrap()
            .active_task_id
            .clone()
            .unwrap();
        let mut reply = post_req("please also update docs");
        reply.reply_to_task_id = Some(task_id.clone());
        let d_reply = svc.post("th-2", &reply, &profile, &global).unwrap();
        assert_eq!(d_reply.llm_routing_calls, 0);
        assert!(matches!(
            d_reply.target,
            ThreadRouteTarget::ReplyToTask { .. }
        ));

        // Sync pause + "continue" with BotDrainScheduler
        sched.try_acquire("th-2", "builder", 4).unwrap();
        sched.grant_execution("th-2", "builder").unwrap();
        svc.mark_task_paused("th-2", &task_id).unwrap();
        assert_eq!(
            sched.snapshot("th-2", "builder").unwrap().state,
            BotSessionState::Paused
        );
        let d_cont = svc
            .post("th-2", &post_req("  Continue! "), &profile, &global)
            .unwrap();
        assert_eq!(d_cont.llm_routing_calls, 0);
        assert!(matches!(d_cont.target, ThreadRouteTarget::Continue { .. }));
        assert_eq!(
            sched.snapshot("th-2", "builder").unwrap().state,
            BotSessionState::Executing
        );

        // stop_all releases scheduler state back to Dormant
        svc.stop_all("th-2");
        assert_eq!(
            sched.snapshot("th-2", "builder").unwrap().state,
            BotSessionState::Dormant
        );
    }

    #[test]
    fn independent_review_gate_enforces_direct_builder_role_and_bounded_rounds_and_preserves_state()
    {
        let sched = Arc::new(BotDrainScheduler::new());
        let svc = ThreadChannelService::new(sched);
        let profile = ready_profile();
        let global = CrewGlobalSettings::default();

        // Direct @builder dispatch MUST still enforce IndependentReviewGate!
        let d = svc
            .post(
                "th-direct",
                &post_req("@builder implement OAuth"),
                &profile,
                &global,
            )
            .unwrap();
        let builder_task = d.delegated_bots[0].active_task_id.clone().unwrap();
        assert!(svc.close_substantial_work("th-direct").is_err());

        // Posting a question while Dispatched must NOT overwrite Dispatched state!
        let q = svc
            .post(
                "th-direct",
                &post_req("What is the ETA?"),
                &profile,
                &global,
            )
            .unwrap();
        assert_eq!(q.target, ThreadRouteTarget::CoSDirect);
        assert_eq!(q.state, ThreadChannelState::Dispatched);

        // Prompt ending in '?' with estimated_files > 2 must NOT route to CoSDirect
        let mut big_q = post_req("Can you refactor the entire auth layer?");
        big_q.estimated_files = Some(5);
        let d_big = svc.post("th-big", &big_q, &profile, &global).unwrap();
        assert_eq!(d_big.target, ThreadRouteTarget::CoSPlan);

        // Report builder task -> Reviewing
        assert_eq!(
            svc.report_builder_task("th-direct", &builder_task).unwrap(),
            ThreadChannelState::Reviewing
        );

        // Designer (non-Reviewer role) CANNOT approve review!
        assert!(
            svc.record_review_verdict("th-direct", "designer", ReviewVerdict::Approve)
                .is_err()
        );

        // Bounded review rounds: 3 RequestChanges succeed, 4th is refused (escalate to human)
        for _ in 0..MAX_REVIEW_ROUNDS {
            assert_eq!(
                svc.record_review_verdict("th-direct", "reviewer", ReviewVerdict::RequestChanges)
                    .unwrap(),
                ThreadChannelState::Dispatched
            );
            assert_eq!(
                svc.report_builder_task("th-direct", &builder_task).unwrap(),
                ThreadChannelState::Reviewing
            );
        }
        let err = svc
            .record_review_verdict("th-direct", "reviewer", ReviewVerdict::RequestChanges)
            .unwrap_err();
        assert!(err.to_string().contains("bounded review limit"));

        // Approve + checks PASS -> Idle -> close succeeds
        assert_eq!(
            svc.record_review_verdict("th-direct", "reviewer", ReviewVerdict::Approve)
                .unwrap(),
            ThreadChannelState::Verifying
        );
        assert_eq!(
            svc.record_verification_result("th-direct", true).unwrap(),
            ThreadChannelState::Idle
        );
        assert_eq!(
            svc.close_substantial_work("th-direct").unwrap(),
            ThreadChannelState::Idle
        );
    }
}
