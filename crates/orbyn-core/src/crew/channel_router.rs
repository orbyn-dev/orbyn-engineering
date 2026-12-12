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
use std::sync::{Arc, Mutex, OnceLock};

use orbyn_contracts::{
    BotDrainSnapshot, BotQueueItem, BotSessionState, BotToolCallKind, BotToolCallSummary,
    CREW_MAX_DEPTH, CrewBotConfig, CrewBotRole, CrewGlobalSettings, CrewThreadMode,
    DelegatedBotSummary, DelegationOrigin, ProjectCrewProfile, ProjectCrewProfileState,
    ThreadBotsResponse, ThreadChannelEvent, ThreadChannelState, ThreadPostDecision,
    ThreadPostRequest, ThreadRouteTarget,
};
use tokio::sync::broadcast;

use crate::conversation::automations::rfc3339;
use crate::crew::bot_drain::BotDrainScheduler;
use crate::error::{CoreError, Result};
use crate::util::{new_id, unix_now};

const CHANNEL_BROADCAST_CAPACITY: usize = 256;
const MAX_ACTIVE_TOOL_CALLS: usize = 12;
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
    #[allow(dead_code)]
    origin: DelegationOrigin,
    #[allow(dead_code)]
    batch_run_id: Option<String>,
    is_builder_root: bool,
    paused: bool,
    reported: bool,
}

#[derive(Clone, Debug, Default)]
struct ThreadChannelRecord {
    state: ThreadChannelState,
    last_mode: Option<CrewThreadMode>,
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
    existing: Option<&DelegatedBotSummary>,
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
        worker_thread_id: existing.and_then(|e| e.worker_thread_id.clone()),
        worktree: existing.and_then(|e| e.worktree.clone()),
        owned_paths: existing.map(|e| e.owned_paths.clone()).unwrap_or_default(),
        context_percent: existing.and_then(|e| e.context_percent),
        active_tool_calls: existing
            .map(|e| e.active_tool_calls.clone())
            .unwrap_or_default(),
        last_error: existing.and_then(|e| e.last_error.clone()),
        last_summary: existing.and_then(|e| e.last_summary.clone()),
    }
}

fn classify_tool_kind(tool_name: &str) -> BotToolCallKind {
    let lower = tool_name.to_ascii_lowercase();
    if lower.contains("edit")
        || lower.contains("write")
        || lower.contains("patch")
        || lower.contains("notebook")
    {
        BotToolCallKind::Edit
    } else if lower.contains("read")
        || lower.contains("grep")
        || lower.contains("glob")
        || lower == "ls"
        || lower.starts_with("ls_")
        || lower.ends_with("_ls")
        || lower.contains("list")
        || lower.contains("search")
        || lower.contains("find")
        || lower.contains("fetch")
        || lower.contains("view")
    {
        BotToolCallKind::Read
    } else {
        BotToolCallKind::Run
    }
}

fn running_tool_status_label(tool_calls: &[BotToolCallSummary]) -> String {
    tool_calls
        .iter()
        .rev()
        .find(|tc| tc.running)
        .map(|tc| format!("Working · {}", tc.label))
        .unwrap_or_else(|| "Working".to_owned())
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

pub(crate) fn is_continue_command(text: &str) -> bool {
    let normalized = text
        .trim()
        .trim_end_matches(['.', '!', '?'])
        .to_ascii_lowercase();
    matches!(normalized.as_str(), "continue" | "resume")
}

fn is_builder_writer(cfg: &CrewBotConfig) -> bool {
    cfg.role == CrewBotRole::Builder || cfg.worktree_isolated
}

type StopAllHook = Arc<dyn Fn(&str) + Send + Sync>;

/// Owner of Region B (`ThreadChannelState`), deterministic-first routing, and `IndependentReviewGate`.
pub struct ThreadChannelService {
    threads: Mutex<HashMap<String, ThreadChannelRecord>>,
    scheduler: Arc<BotDrainScheduler>,
    events: broadcast::Sender<ThreadChannelEvent>,
    on_stop_all: OnceLock<StopAllHook>,
}

impl ThreadChannelService {
    pub fn new(scheduler: Arc<BotDrainScheduler>) -> Self {
        let (events, _) = broadcast::channel(CHANNEL_BROADCAST_CAPACITY);
        Self {
            threads: Mutex::new(HashMap::new()),
            scheduler,
            events,
            on_stop_all: OnceLock::new(),
        }
    }

    /// Registers a callback fired whenever [`Self::stop_all`] stops a thread (used by `Core` to
    /// clear pending Chief-of-Staff auto-wake batches for that thread).
    pub(crate) fn set_on_stop_all(&self, hook: StopAllHook) {
        let _ = self.on_stop_all.set(hook);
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

    /// Reconciles persisted bot summaries into `thread_id` without overwriting live in-memory
    /// summaries or emitting SSE traffic, returning the merged sorted `ThreadBotsResponse`.
    pub fn merge_persisted_bots(
        &self,
        thread_id: &str,
        persisted: Vec<DelegatedBotSummary>,
    ) -> ThreadBotsResponse {
        if persisted.is_empty() {
            return self.thread_bots(thread_id);
        }
        let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
        let rec = threads.entry(thread_id.to_owned()).or_default();
        for bot in persisted {
            if bot.bot_id.eq_ignore_ascii_case("chief") {
                continue;
            }
            let same_bot = rec
                .bots
                .values()
                .any(|existing| existing.bot_id.eq_ignore_ascii_case(&bot.bot_id));
            let same_worker = bot.worker_thread_id.as_deref().is_some_and(|wid| {
                rec.bots
                    .values()
                    .any(|existing| existing.worker_thread_id.as_deref() == Some(wid))
            });
            if same_bot || same_worker {
                continue;
            }
            rec.known_roles
                .entry(bot.bot_id.clone())
                .or_insert(bot.role);
            rec.bots.insert(bot.bot_id.clone(), bot);
        }
        ThreadBotsResponse {
            thread_id: thread_id.to_owned(),
            state: rec.state,
            bots: rec.sorted_bots(),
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

        let effective_mode = request
            .mode
            .or(profile.default_thread_mode)
            .unwrap_or(global.default_thread_mode);
        // An explicit Solo turn may carry no text: the post records the mode (or an
        // attachment-only send), and Team mode still requires a message to route.
        if request.text.trim().is_empty() && effective_mode != CrewThreadMode::Solo {
            return Err(CoreError::Invalid("message text must not be empty".into()));
        }
        let recorded_mode = if request.run_solo_once {
            CrewThreadMode::Solo
        } else {
            effective_mode
        };

        // Solo mode bypasses Crew setup gate and routes directly to CoSDirect.
        // Never overwrite an active Dispatched/Reviewing/Verifying flow.
        if effective_mode == CrewThreadMode::Solo {
            let (state, bots) = {
                let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
                let rec = threads.entry(thread_id.to_owned()).or_default();
                rec.sync_roles_from(profile);
                rec.last_mode = Some(recorded_mode);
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
                rec.last_mode = Some(recorded_mode);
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

        let enabled_bots: Vec<&CrewBotConfig> = profile
            .roster
            .iter()
            .filter(|b| b.enabled && !b.id.eq_ignore_ascii_case("chief"))
            .collect();

        // 0. DeterministicFirst: explicit target_bot_id (direct drawer reply, 0 LLM calls).
        if let Some(target) = request
            .target_bot_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let cfg = enabled_bots
                .iter()
                .find(|b| b.id.eq_ignore_ascii_case(target) || b.name.eq_ignore_ascii_case(target))
                .copied()
                .ok_or_else(|| {
                    CoreError::Invalid(format!(
                        "bot '{target}' is not enabled or not found in project crew profile"
                    ))
                })?;

            if is_continue_command(&request.text)
                && let Some((task_id, bot_id, bots)) =
                    self.resume_paused_task(thread_id, profile, recorded_mode, Some(&cfg.id))?
            {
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

            let (_, bots) = self.dispatch_to_bots(
                thread_id,
                profile,
                &[cfg],
                &request.text,
                Some(recorded_mode),
            )?;
            self.emit(thread_id, ThreadChannelState::Dispatched, bots.clone());
            return Ok(ThreadPostDecision {
                thread_id: thread_id.to_owned(),
                state: ThreadChannelState::Dispatched,
                target: ThreadRouteTarget::DirectBot {
                    bot_id: cfg.id.clone(),
                },
                llm_routing_calls: 0,
                stale_reasons: Vec::new(),
                delegated_bots: bots,
            });
        }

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
                let summary = summary_from_config(
                    thread_id,
                    cfg,
                    snap.state,
                    snap.active_task_id.or(Some(reply_task_id.to_owned())),
                    snap.queue_depth,
                    rec.bots.get(&cfg.id),
                );
                rec.bots.insert(cfg.id.clone(), summary);
                rec.last_mode = Some(recorded_mode);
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
        if is_continue_command(&request.text)
            && let Some((task_id, bot_id, bots)) =
                self.resume_paused_task(thread_id, profile, recorded_mode, None)?
        {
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
            let (bot_ids, bots) = self.dispatch_to_bots(
                thread_id,
                profile,
                &enabled_bots,
                &request.text,
                Some(recorded_mode),
            )?;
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
            let (bot_ids, bots) = self.dispatch_to_bots(
                thread_id,
                profile,
                &matched_bots,
                &request.text,
                Some(recorded_mode),
            )?;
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

        // 4. Non-deterministic prompts: CoSDirect (Chief of Staff decides whether to delegate via crew_delegate).
        let (state, bots) = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let rec = threads.entry(thread_id.to_owned()).or_default();
            rec.sync_roles_from(profile);
            rec.last_mode = Some(recorded_mode);
            if !rec.is_in_active_engineering_flow() {
                rec.state = ThreadChannelState::CoSDirect;
            }
            (rec.state, rec.sorted_bots())
        };
        self.emit(thread_id, state, bots.clone());
        Ok(ThreadPostDecision {
            thread_id: thread_id.to_owned(),
            state,
            target: ThreadRouteTarget::CoSDirect,
            llm_routing_calls: 0,
            stale_reasons: Vec::new(),
            delegated_bots: bots,
        })
    }

    /// Resumes the latest paused task (optionally scoped to `filter_bot_id`), syncing with
    /// `BotDrainScheduler` without emitting while the mutex is held.
    fn resume_paused_task(
        &self,
        thread_id: &str,
        profile: &ProjectCrewProfile,
        recorded_mode: CrewThreadMode,
        filter_bot_id: Option<&str>,
    ) -> Result<Option<(String, String, Vec<DelegatedBotSummary>)>> {
        let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
        let rec = threads.entry(thread_id.to_owned()).or_default();
        rec.sync_roles_from(profile);
        let Some((task_id, bot_id)) = rec
            .tasks
            .iter()
            .rev()
            .find(|t| t.paused && filter_bot_id.is_none_or(|id| t.bot_id == id))
            .map(|t| (t.task_id.clone(), t.bot_id.clone()))
        else {
            return Ok(None);
        };

        // Sync with BotDrainScheduler if the session is Paused (enforces max_parallel_bots & SingleWriteLease).
        let next_bot_state = if let Some(snap) = self.scheduler.snapshot(thread_id, &bot_id) {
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
        rec.last_mode = Some(recorded_mode);
        rec.state = ThreadChannelState::Dispatched;
        Ok(Some((task_id, bot_id, rec.sorted_bots())))
    }

    /// Atomically validates and dispatches tasks to `targets`, updating `IndependentReviewGate`
    /// tracking whenever any builder/writer bot is dispatched.
    fn dispatch_to_bots(
        &self,
        thread_id: &str,
        profile: &ProjectCrewProfile,
        targets: &[&CrewBotConfig],
        prompt: &str,
        last_mode: Option<CrewThreadMode>,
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
        if let Some(mode) = last_mode {
            rec.last_mode = Some(mode);
        }

        let mut bot_ids = Vec::with_capacity(targets.len());
        for cfg in targets {
            let task_id = format!("task-{}", new_id());
            let snap =
                self.enqueue_for_bot(thread_id, &profile.project_id, cfg, task_id.clone(), prompt)?;
            let builder_root = is_builder_writer(cfg);
            rec.tasks.push(TrackedTask {
                task_id: task_id.clone(),
                bot_id: cfg.id.clone(),
                origin: DelegationOrigin::Human,
                batch_run_id: None,
                is_builder_root: builder_root,
                paused: false,
                reported: false,
            });
            if builder_root {
                rec.has_substantial_builder_diff = true;
                rec.reviewer_approved = false;
                rec.checks_passed = false;
            }
            let summary = summary_from_config(
                thread_id,
                cfg,
                snap.state,
                snap.active_task_id.or(Some(task_id)),
                snap.queue_depth,
                rec.bots.get(&cfg.id),
            );
            rec.bots.insert(cfg.id.clone(), summary);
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
    ) -> Result<BotDrainSnapshot> {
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
            origin: DelegationOrigin::Human,
            batch_run_id: None,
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

    /// Returns the last effective `CrewThreadMode` recorded for `thread_id`, if any.
    pub fn thread_mode(&self, thread_id: &str) -> Option<CrewThreadMode> {
        let threads = self.threads.lock().expect("channel_router mutex poisoned");
        threads.get(thread_id).and_then(|rec| rec.last_mode)
    }

    /// Returns sorted summaries for `thread_id` whose state is `Queued`, `Acquiring`,
    /// `Executing`, or `Compacting`.
    pub fn active_bots(&self, thread_id: &str) -> Vec<DelegatedBotSummary> {
        let threads = self.threads.lock().expect("channel_router mutex poisoned");
        let Some(rec) = threads.get(thread_id) else {
            return Vec::new();
        };
        rec.sorted_bots()
            .into_iter()
            .filter(|b| {
                matches!(
                    b.state,
                    BotSessionState::Queued
                        | BotSessionState::Acquiring
                        | BotSessionState::Executing
                        | BotSessionState::Compacting
                )
            })
            .collect()
    }

    /// Dispatches a live bot delegation with explicit `owned_paths` and `depth`, validating
    /// `StrictDepthOne` and non-retired session state, updating `IndependentReviewGate` flags if
    /// needed, and emitting a `ThreadChannelEvent`.
    pub fn dispatch_bot_delegation(
        &self,
        thread_id: &str,
        profile: &ProjectCrewProfile,
        cfg: &CrewBotConfig,
        prompt: &str,
        owned_paths: Vec<String>,
        depth: u8,
    ) -> Result<(String, BotDrainSnapshot, Vec<DelegatedBotSummary>)> {
        self.dispatch_bot_delegation_with_origin(
            thread_id,
            profile,
            cfg,
            prompt,
            owned_paths,
            depth,
            DelegationOrigin::ChiefOfStaff,
            None,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn dispatch_bot_delegation_with_origin(
        &self,
        thread_id: &str,
        profile: &ProjectCrewProfile,
        cfg: &CrewBotConfig,
        prompt: &str,
        owned_paths: Vec<String>,
        depth: u8,
        origin: DelegationOrigin,
        batch_run_id: Option<String>,
    ) -> Result<(String, BotDrainSnapshot, Vec<DelegatedBotSummary>)> {
        let task_id = format!("task-{}", new_id());
        self.dispatch_bot_delegation_with_id(
            task_id,
            thread_id,
            profile,
            cfg,
            prompt,
            owned_paths,
            depth,
            origin,
            batch_run_id,
        )
    }

    /// Enqueues a bot delegation using a caller-generated `task_id` so callers such as
    /// `crew_delegate_tool` can register the task in `ChannelWakeCoordinator` before the task
    /// becomes visible to `BotDrainScheduler`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn dispatch_bot_delegation_with_id(
        &self,
        task_id: String,
        thread_id: &str,
        profile: &ProjectCrewProfile,
        cfg: &CrewBotConfig,
        prompt: &str,
        owned_paths: Vec<String>,
        depth: u8,
        origin: DelegationOrigin,
        batch_run_id: Option<String>,
    ) -> Result<(String, BotDrainSnapshot, Vec<DelegatedBotSummary>)> {
        if depth > CREW_MAX_DEPTH {
            return Err(CoreError::Invalid(format!(
                "StrictDepthOne: cannot dispatch delegation at depth {depth} (max_depth = {CREW_MAX_DEPTH})"
            )));
        }
        if let Some(snap) = self.scheduler.snapshot(thread_id, &cfg.id)
            && snap.state == BotSessionState::Retired
        {
            return Err(CoreError::Invalid(format!(
                "bot session ({thread_id}, {}) is retired and cannot accept new tasks",
                cfg.id
            )));
        }

        let is_writer =
            cfg.worktree_isolated || (cfg.role == CrewBotRole::Builder && !owned_paths.is_empty());

        let (snap, sorted_bots) = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let rec = threads.entry(thread_id.to_owned()).or_default();
            rec.sync_roles_from(profile);

            let snap = self.scheduler.enqueue(BotQueueItem {
                task_id: task_id.clone(),
                thread_id: thread_id.to_owned(),
                project_id: profile.project_id.clone(),
                bot_id: cfg.id.clone(),
                prompt: prompt.to_owned(),
                cursor: 0,
                owned_paths: owned_paths.clone(),
                worktree_path: None,
                is_writer,
                depth,
                origin: origin.clone(),
                batch_run_id: batch_run_id.clone(),
                provider: Some(cfg.provider.clone()),
                model: Some(cfg.model.clone()),
                effort: Some(cfg.effort),
                enqueued_at: rfc3339(unix_now()).unwrap_or_default(),
            })?;

            let builder_root = is_builder_writer(cfg);
            rec.tasks.push(TrackedTask {
                task_id: task_id.clone(),
                bot_id: cfg.id.clone(),
                origin,
                batch_run_id,
                is_builder_root: builder_root,
                paused: false,
                reported: false,
            });
            if builder_root {
                rec.has_substantial_builder_diff = true;
                rec.reviewer_approved = false;
                rec.checks_passed = false;
            }

            let mut summary = summary_from_config(
                thread_id,
                cfg,
                snap.state,
                snap.active_task_id
                    .clone()
                    .or_else(|| Some(task_id.clone())),
                snap.queue_depth,
                rec.bots.get(&cfg.id),
            );
            if snap.active_task_id.is_none() && !owned_paths.is_empty() {
                summary.owned_paths = owned_paths;
            }
            rec.bots.insert(cfg.id.clone(), summary);
            rec.state = ThreadChannelState::Dispatched;
            (snap, rec.sorted_bots())
        };

        self.emit(
            thread_id,
            ThreadChannelState::Dispatched,
            sorted_bots.clone(),
        );
        Ok((task_id, snap, sorted_bots))
    }

    fn update_bot_and_emit(
        &self,
        thread_id: &str,
        bot_id: &str,
        mutate: impl FnOnce(&mut DelegatedBotSummary) -> bool,
    ) {
        let payload = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let Some(rec) = threads.get_mut(thread_id) else {
                return;
            };
            let Some(bot) = rec.bots.get_mut(bot_id) else {
                return;
            };
            if !mutate(bot) {
                return;
            }
            (rec.state, rec.sorted_bots())
        };
        self.emit(thread_id, payload.0, payload.1);
    }

    /// Syncs a bot summary when its session enters `Acquiring` and emits a live SSE event.
    pub fn sync_bot_acquiring(&self, thread_id: &str, bot_id: &str, snap: &BotDrainSnapshot) {
        self.update_bot_and_emit(thread_id, bot_id, |bot| {
            bot.state = snap.state;
            bot.status_label = "Starting".to_owned();
            bot.active_task_id = snap.active_task_id.clone();
            bot.queue_depth = snap.queue_depth;
            true
        });
    }

    /// Syncs a bot summary when rolled back to `Queued` due to a write-lease conflict.
    pub fn sync_bot_waiting_lease(&self, thread_id: &str, bot_id: &str, snap: &BotDrainSnapshot) {
        self.update_bot_and_emit(thread_id, bot_id, |bot| {
            bot.state = snap.state;
            bot.status_label = "Queued · waiting on write lease".to_owned();
            bot.queue_depth = snap.queue_depth;
            true
        });
    }

    /// Syncs a bot summary when execution starts (`Executing`), recording `worker_thread_id`,
    /// `worktree`, and `owned_paths`, clearing stale errors/tool calls, and emitting SSE.
    pub fn sync_bot_executing(
        &self,
        thread_id: &str,
        bot_id: &str,
        snap: &BotDrainSnapshot,
        worker_thread_id: &str,
        worktree: Option<String>,
        owned_paths: Vec<String>,
    ) {
        self.update_bot_and_emit(thread_id, bot_id, |bot| {
            bot.state = snap.state;
            bot.status_label = "Working".to_owned();
            bot.active_task_id = snap.active_task_id.clone();
            bot.queue_depth = snap.queue_depth;
            bot.worker_thread_id = Some(worker_thread_id.to_owned());
            bot.worktree = worktree;
            bot.owned_paths = owned_paths;
            bot.last_error = None;
            bot.active_tool_calls.clear();
            true
        });
    }

    /// Syncs a bot summary entering or leaving `Compacting` state and emits SSE.
    pub fn sync_bot_compacting(&self, thread_id: &str, bot_id: &str, compacting: bool) {
        self.update_bot_and_emit(thread_id, bot_id, |bot| {
            if compacting {
                bot.state = BotSessionState::Compacting;
                bot.status_label = "Compacting".to_owned();
            } else {
                bot.state = BotSessionState::Executing;
                bot.status_label = "Working".to_owned();
            }
            true
        });
    }

    /// Syncs a bot summary waiting on or resuming from approval and emits SSE.
    pub fn sync_bot_approval(&self, thread_id: &str, bot_id: &str, waiting: bool) {
        self.update_bot_and_emit(thread_id, bot_id, |bot| {
            bot.status_label = if waiting {
                "Waiting on approval".to_owned()
            } else {
                running_tool_status_label(&bot.active_tool_calls)
            };
            true
        });
    }

    /// Records the start of a live bot tool call (upserting by `call_id` and capping to 12 entries).
    pub fn record_bot_tool_start(
        &self,
        thread_id: &str,
        bot_id: &str,
        call_id: &str,
        tool_name: &str,
    ) {
        let kind = classify_tool_kind(tool_name);
        self.update_bot_and_emit(thread_id, bot_id, |bot| {
            if let Some(existing) = bot.active_tool_calls.iter_mut().find(|tc| tc.id == call_id) {
                existing.kind = kind;
                existing.label = tool_name.to_owned();
                existing.running = true;
            } else {
                bot.active_tool_calls.push(BotToolCallSummary {
                    id: call_id.to_owned(),
                    kind,
                    label: tool_name.to_owned(),
                    running: true,
                });
                if bot.active_tool_calls.len() > MAX_ACTIVE_TOOL_CALLS {
                    let overflow = bot.active_tool_calls.len() - MAX_ACTIVE_TOOL_CALLS;
                    bot.active_tool_calls.drain(..overflow);
                }
            }
            bot.status_label = format!("Working · {tool_name}");
            true
        });
    }

    /// Marks a tracked bot tool call finished (`running = false`), restores `status_label`, and emits SSE.
    pub fn record_bot_tool_end(&self, thread_id: &str, bot_id: &str, call_id: &str) {
        self.update_bot_and_emit(thread_id, bot_id, |bot| {
            if let Some(existing) = bot.active_tool_calls.iter_mut().find(|tc| tc.id == call_id) {
                existing.running = false;
            }
            bot.status_label = running_tool_status_label(&bot.active_tool_calls);
            true
        });
    }

    /// Updates a bot's context usage percentage (clamped to `0..=100`), emitting SSE only when changed.
    pub fn record_bot_context_percent(&self, thread_id: &str, bot_id: &str, percent: Option<u8>) {
        let clamped = percent.map(|p| p.min(100));
        self.update_bot_and_emit(thread_id, bot_id, |bot| {
            if bot.context_percent == clamped {
                return false;
            }
            bot.context_percent = clamped;
            true
        });
    }

    /// Syncs a bot summary when a turn finishes, marking any leftover running tools stopped,
    /// updating `last_summary` / `last_error`, and emitting SSE.
    pub fn sync_bot_finished(
        &self,
        thread_id: &str,
        bot_id: &str,
        snap: &BotDrainSnapshot,
        status_label: String,
        last_summary: Option<String>,
        last_error: Option<String>,
    ) {
        let payload = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let Some(rec) = threads.get_mut(thread_id) else {
                return;
            };
            let Some(bot) = rec.bots.get_mut(bot_id) else {
                return;
            };
            bot.state = snap.state;
            bot.active_task_id = snap.active_task_id.clone();
            bot.queue_depth = snap.queue_depth;
            bot.status_label = status_label;
            for tc in &mut bot.active_tool_calls {
                tc.running = false;
            }
            bot.last_summary = last_summary;
            bot.last_error = last_error;

            let any_live = rec.bots.values().any(|b| {
                matches!(
                    b.state,
                    BotSessionState::Queued
                        | BotSessionState::Acquiring
                        | BotSessionState::Executing
                        | BotSessionState::Compacting
                        | BotSessionState::Paused
                )
            });
            if rec.state == ThreadChannelState::Dispatched
                && !rec.has_substantial_builder_diff
                && !any_live
            {
                rec.state = ThreadChannelState::Idle;
            }
            (rec.state, rec.sorted_bots())
        };
        self.emit(thread_id, payload.0, payload.1);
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
                for tc in &mut bot.active_tool_calls {
                    tc.running = false;
                }
            }
            rec.sorted_bots()
        };
        self.emit(thread_id, ThreadChannelState::Idle, bots);
        if let Some(hook) = self.on_stop_all.get() {
            hook(thread_id);
        }
        ThreadChannelState::Idle
    }

    /// Retires every bot session on `thread_id` (`Dormant -> Retired`) when the thread is
    /// archived or deleted, returning `(bot_id, worktree)` pairs for optional worktree cleanup.
    pub fn retire_thread(&self, thread_id: &str) -> Vec<(String, Option<String>)> {
        // Transition any queued/executing/paused sessions to Dormant and release leases before retiring.
        self.scheduler.stop_thread(thread_id);
        let removed = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            threads.remove(thread_id)
        };
        let mut retired = Vec::new();
        if let Some(rec) = removed {
            for (bot_id, bot) in rec.bots {
                let _ = self.scheduler.retire_session(thread_id, &bot_id);
                retired.push((bot_id, bot.worktree));
            }
            self.emit(thread_id, ThreadChannelState::Idle, Vec::new());
        }
        retired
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
            target_bot_id: None,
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

        // Substantial prompts without deterministic @mention still route to CoSDirect
        let mut big_q = post_req("Can you refactor the entire auth layer?");
        big_q.estimated_files = Some(5);
        let d_big = svc.post("th-big", &big_q, &profile, &global).unwrap();
        assert_eq!(d_big.target, ThreadRouteTarget::CoSDirect);
        assert_eq!(d_big.state, ThreadChannelState::CoSDirect);
        assert!(d_big.delegated_bots.is_empty());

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

    #[test]
    fn thread_mode_tracks_effective_and_run_solo_once_modes() {
        let sched = Arc::new(BotDrainScheduler::new());
        let svc = ThreadChannelService::new(sched);
        let profile = ready_profile();
        let global = CrewGlobalSettings::default();

        assert_eq!(svc.thread_mode("th-mode"), None);

        let mut req = post_req("What is this repo?");
        req.mode = Some(CrewThreadMode::Solo);
        svc.post("th-mode", &req, &profile, &global).unwrap();
        assert_eq!(svc.thread_mode("th-mode"), Some(CrewThreadMode::Solo));

        let mut team_req = post_req("@reviewer inspect");
        team_req.mode = Some(CrewThreadMode::Team);
        svc.post("th-mode", &team_req, &profile, &global).unwrap();
        assert_eq!(svc.thread_mode("th-mode"), Some(CrewThreadMode::Team));

        let mut stale = ready_profile();
        stale.state = ProjectCrewProfileState::Stale;
        let mut solo_once = post_req("Help quickly");
        solo_once.mode = Some(CrewThreadMode::Team);
        solo_once.run_solo_once = true;
        svc.post("th-solo-once", &solo_once, &stale, &global)
            .unwrap();
        assert_eq!(svc.thread_mode("th-solo-once"), Some(CrewThreadMode::Solo));
    }

    #[test]
    fn solo_accepts_an_empty_message_while_team_still_requires_text() {
        let sched = Arc::new(BotDrainScheduler::new());
        let svc = ThreadChannelService::new(sched);
        let profile = ready_profile();
        let global = CrewGlobalSettings::default();

        let mut solo = post_req("");
        solo.mode = Some(CrewThreadMode::Solo);
        let decision = svc.post("th-empty-solo", &solo, &profile, &global).unwrap();
        assert_eq!(decision.target, ThreadRouteTarget::CoSDirect);
        assert_eq!(svc.thread_mode("th-empty-solo"), Some(CrewThreadMode::Solo));

        let team = post_req("   ");
        let err = svc
            .post("th-empty-team", &team, &profile, &global)
            .unwrap_err();
        assert!(err.to_string().contains("must not be empty"), "{err:?}");
    }

    #[test]
    fn dispatch_bot_delegation_enforces_strict_depth_one_retired_and_preserves_summary_fields() {
        let sched = Arc::new(BotDrainScheduler::new());
        let svc = ThreadChannelService::new(sched.clone());
        let mut rx = svc.subscribe();
        let profile = ready_profile();
        let builder = &profile.roster[0];
        let reviewer = &profile.roster[1];

        // Depth > CREW_MAX_DEPTH (1) rejected
        let err = svc
            .dispatch_bot_delegation(
                "th-del",
                &profile,
                builder,
                "too deep",
                vec!["src/lib.rs".to_owned()],
                2,
            )
            .unwrap_err();
        assert!(err.to_string().contains("StrictDepthOne"));

        // Depth 1 allowed, sets writer & IndependentReviewGate for builder
        let (task_id, snap, bots) = svc
            .dispatch_bot_delegation(
                "th-del",
                &profile,
                builder,
                "fix module",
                vec!["crates/orbyn-core/src/crew/mod.rs".to_owned()],
                1,
            )
            .unwrap();
        assert!(!task_id.is_empty());
        assert_eq!(snap.state, BotSessionState::Queued);
        assert_eq!(bots.len(), 1);
        assert_eq!(
            bots[0].owned_paths,
            vec!["crates/orbyn-core/src/crew/mod.rs"]
        );
        assert!(svc.close_substantial_work("th-del").is_err());
        assert_eq!(svc.active_bots("th-del").len(), 1);
        let ev = rx.try_recv().unwrap();
        assert_eq!(ev.state, ThreadChannelState::Dispatched);

        // Transition builder to Executing and populate live fields, then enqueue another task
        // to verify summary_from_config preserves existing live fields.
        let acq = sched.try_acquire("th-del", "builder", 4).unwrap();
        svc.sync_bot_acquiring("th-del", "builder", &acq);
        let exec = sched.grant_execution("th-del", "builder").unwrap();
        svc.sync_bot_executing(
            "th-del",
            "builder",
            &exec,
            "child-th-1",
            Some("/wt/b".to_owned()),
            vec!["crates/orbyn-core/src/crew/mod.rs".to_owned()],
        );
        svc.record_bot_context_percent("th-del", "builder", Some(55));
        let (_, _, bots2) = svc
            .dispatch_bot_delegation(
                "th-del",
                &profile,
                builder,
                "second queued task",
                vec!["other.rs".to_owned()],
                0,
            )
            .unwrap();
        assert_eq!(bots2[0].worker_thread_id.as_deref(), Some("child-th-1"));
        assert_eq!(bots2[0].worktree.as_deref(), Some("/wt/b"));
        assert_eq!(bots2[0].context_percent, Some(55));
        assert_eq!(
            bots2[0].owned_paths,
            vec!["crates/orbyn-core/src/crew/mod.rs"]
        );

        // Retired session is rejected
        sched.register_dormant("th-ret", "proj-1", "reviewer");
        sched.retire_session("th-ret", "reviewer").unwrap();
        let err = svc
            .dispatch_bot_delegation("th-ret", &profile, reviewer, "review", vec![], 0)
            .unwrap_err();
        assert!(err.to_string().contains("retired"));
    }

    #[test]
    fn live_sync_tool_call_tracking_cap_and_context_percent_work() {
        let sched = Arc::new(BotDrainScheduler::new());
        let svc = ThreadChannelService::new(sched.clone());
        let mut rx = svc.subscribe();
        let profile = ready_profile();
        let reviewer = &profile.roster[1];

        svc.dispatch_bot_delegation("th-live", &profile, reviewer, "audit", vec![], 0)
            .unwrap();
        let _ = rx.try_recv().unwrap();

        let acq = sched.try_acquire("th-live", "reviewer", 4).unwrap();
        svc.sync_bot_acquiring("th-live", "reviewer", &acq);
        let _ = rx.try_recv().unwrap();

        let exec = sched.grant_execution("th-live", "reviewer").unwrap();
        svc.sync_bot_executing("th-live", "reviewer", &exec, "child-rev", None, vec![]);
        let ev = rx.try_recv().unwrap();
        assert_eq!(ev.bots[0].status_label, "Working");
        assert_eq!(ev.bots[0].worker_thread_id.as_deref(), Some("child-rev"));

        // Push 14 tool calls -> capped to latest 12
        for idx in 0..14 {
            let name = match idx % 3 {
                0 => "read_file",
                1 => "edit_file",
                _ => "cargo_test",
            };
            svc.record_bot_tool_start("th-live", "reviewer", &format!("c-{idx}"), name);
            let _ = rx.try_recv().unwrap();
        }
        let bots = svc.thread_bots("th-live").bots;
        assert_eq!(bots[0].active_tool_calls.len(), 12);
        assert_eq!(bots[0].active_tool_calls[0].id, "c-2");
        assert_eq!(bots[0].active_tool_calls[11].id, "c-13");
        assert_eq!(bots[0].active_tool_calls[11].kind, BotToolCallKind::Edit);
        assert_eq!(bots[0].active_tool_calls[10].kind, BotToolCallKind::Read);
        assert_eq!(bots[0].active_tool_calls[9].kind, BotToolCallKind::Run);
        assert_eq!(bots[0].status_label, "Working · edit_file");

        // Approval wait + restore
        svc.sync_bot_approval("th-live", "reviewer", true);
        let _ = rx.try_recv().unwrap();
        assert_eq!(
            svc.thread_bots("th-live").bots[0].status_label,
            "Waiting on approval"
        );
        svc.sync_bot_approval("th-live", "reviewer", false);
        let _ = rx.try_recv().unwrap();
        assert_eq!(
            svc.thread_bots("th-live").bots[0].status_label,
            "Working · edit_file"
        );

        // Ending latest running tool falls back to previous running tool
        svc.record_bot_tool_end("th-live", "reviewer", "c-13");
        let _ = rx.try_recv().unwrap();
        assert_eq!(
            svc.thread_bots("th-live").bots[0].status_label,
            "Working · read_file"
        );

        // Context percent clamps to 100 and suppresses no-op emissions
        svc.record_bot_context_percent("th-live", "reviewer", Some(120));
        let ev = rx.try_recv().unwrap();
        assert_eq!(ev.bots[0].context_percent, Some(100));
        svc.record_bot_context_percent("th-live", "reviewer", Some(100));
        assert!(rx.try_recv().is_err());

        // Finish read-only turn -> clears running tool calls and transitions Dispatched -> Idle
        let done = sched.complete_turn("th-live", "reviewer").unwrap();
        svc.sync_bot_finished(
            "th-live",
            "reviewer",
            &done,
            "Done".to_owned(),
            Some("All clean".to_owned()),
            None,
        );
        let ev = rx.try_recv().unwrap();
        assert_eq!(ev.state, ThreadChannelState::Idle);
        assert_eq!(ev.bots[0].worker_thread_id.as_deref(), Some("child-rev"));
        assert!(ev.bots[0].active_tool_calls.iter().all(|tc| !tc.running));
        assert_eq!(ev.bots[0].last_summary.as_deref(), Some("All clean"));
        assert!(svc.active_bots("th-live").is_empty());
    }

    #[test]
    fn target_bot_id_routes_without_mention_rejects_unknown_or_disabled_and_resumes_bot_continue() {
        let sched = Arc::new(BotDrainScheduler::new());
        let svc = ThreadChannelService::new(sched.clone());
        let mut profile = ready_profile();
        profile.roster[2].enabled = false;
        let global = CrewGlobalSettings::default();

        // Plain text without @mention routes directly by id with 0 LLM calls.
        let mut by_id = post_req("apply the patch directly");
        by_id.target_bot_id = Some("builder".to_owned());
        let d_id = svc.post("th-target", &by_id, &profile, &global).unwrap();
        assert_eq!(d_id.llm_routing_calls, 0);
        assert_eq!(d_id.state, ThreadChannelState::Dispatched);
        assert_eq!(
            d_id.target,
            ThreadRouteTarget::DirectBot {
                bot_id: "builder".to_owned()
            }
        );

        // Case-insensitive bot name also routes directly without @mention.
        let mut by_name = post_req("please audit the change");
        by_name.target_bot_id = Some("rEvIeWeR".to_owned());
        let d_name = svc.post("th-target", &by_name, &profile, &global).unwrap();
        assert_eq!(d_name.llm_routing_calls, 0);
        assert_eq!(
            d_name.target,
            ThreadRouteTarget::DirectBot {
                bot_id: "reviewer".to_owned()
            }
        );

        // Unknown or disabled target_bot_id returns CoreError::Invalid.
        let mut unknown = post_req("hello");
        unknown.target_bot_id = Some("ghost".to_owned());
        assert!(matches!(
            svc.post("th-target", &unknown, &profile, &global),
            Err(CoreError::Invalid(_))
        ));

        let mut disabled = post_req("hello");
        disabled.target_bot_id = Some("designer".to_owned());
        assert!(matches!(
            svc.post("th-target", &disabled, &profile, &global),
            Err(CoreError::Invalid(_))
        ));

        // When target bot is NOT paused, "continue" dispatches directly (DirectBot).
        let mut cont_unpaused = post_req("continue");
        cont_unpaused.target_bot_id = Some("builder".to_owned());
        let d_direct = svc
            .post("th-target", &cont_unpaused, &profile, &global)
            .unwrap();
        assert_eq!(d_direct.llm_routing_calls, 0);
        assert_eq!(
            d_direct.target,
            ThreadRouteTarget::DirectBot {
                bot_id: "builder".to_owned()
            }
        );

        // Pause both builder and reviewer; target_bot_id="builder" + "continue" resumes builder's task.
        let builder_task = d_id
            .delegated_bots
            .iter()
            .find(|b| b.bot_id == "builder")
            .unwrap()
            .active_task_id
            .clone()
            .unwrap();
        let reviewer_task = d_name
            .delegated_bots
            .iter()
            .find(|b| b.bot_id == "reviewer")
            .unwrap()
            .active_task_id
            .clone()
            .unwrap();
        sched.try_acquire("th-target", "builder", 4).unwrap();
        sched.grant_execution("th-target", "builder").unwrap();
        svc.mark_task_paused("th-target", &builder_task).unwrap();
        sched.try_acquire("th-target", "reviewer", 4).unwrap();
        sched.grant_execution("th-target", "reviewer").unwrap();
        svc.mark_task_paused("th-target", &reviewer_task).unwrap();

        let mut cont_builder = post_req("  continue! ");
        cont_builder.target_bot_id = Some("Builder".to_owned());
        let d_resume = svc
            .post("th-target", &cont_builder, &profile, &global)
            .unwrap();
        assert_eq!(d_resume.llm_routing_calls, 0);
        assert_eq!(
            d_resume.target,
            ThreadRouteTarget::Continue {
                task_id: builder_task,
                bot_id: "builder".to_owned(),
            }
        );
        assert_eq!(
            sched.snapshot("th-target", "builder").unwrap().state,
            BotSessionState::Executing
        );
        assert_eq!(
            sched.snapshot("th-target", "reviewer").unwrap().state,
            BotSessionState::Paused
        );
    }

    #[test]
    fn plain_prompts_and_unpaused_continue_route_to_cos_direct_without_spawning_builder() {
        let sched = Arc::new(BotDrainScheduler::new());
        let svc = ThreadChannelService::new(sched.clone());
        let profile = ready_profile();
        let global = CrewGlobalSettings::default();

        let mut substantial = post_req("Refactor the entire subsystem across crates");
        substantial.estimated_files = Some(5);
        substantial.requires_new_test = true;

        for (idx, req) in [
            post_req("Proceed"),
            post_req("retry this"),
            post_req("continue"),
            substantial,
        ]
        .iter()
        .enumerate()
        {
            let th = format!("th-cos-{idx}");
            let decision = svc.post(&th, req, &profile, &global).unwrap();
            assert_eq!(
                decision.state,
                ThreadChannelState::CoSDirect,
                "{decision:?}"
            );
            assert_eq!(
                decision.target,
                ThreadRouteTarget::CoSDirect,
                "{decision:?}"
            );
            assert!(decision.delegated_bots.is_empty(), "{decision:?}");
            assert!(svc.active_bots(&th).is_empty());
            assert!(sched.snapshot(&th, "builder").is_none());
        }
    }

    #[test]
    fn delegation_origin_and_batch_id_distinguish_human_mentions_cos_and_sub_bots() {
        let sched = Arc::new(BotDrainScheduler::new());
        let svc = ThreadChannelService::new(sched.clone());
        let profile = ready_profile();
        let global = CrewGlobalSettings::default();
        let builder = profile.roster.iter().find(|b| b.id == "builder").unwrap();
        let reviewer = profile.roster.iter().find(|b| b.id == "reviewer").unwrap();

        svc.post("th-orig", &post_req("@builder fix"), &profile, &global)
            .unwrap();
        let mut drawer = post_req("check diff");
        drawer.target_bot_id = Some("reviewer".to_owned());
        svc.post("th-orig", &drawer, &profile, &global).unwrap();

        let builder_items = sched.queued_items("th-orig", "builder");
        assert_eq!(builder_items.len(), 1);
        assert_eq!(builder_items[0].origin, DelegationOrigin::Human);
        assert_eq!(builder_items[0].batch_run_id, None);

        let reviewer_items = sched.queued_items("th-orig", "reviewer");
        assert_eq!(reviewer_items.len(), 1);
        assert_eq!(reviewer_items[0].origin, DelegationOrigin::Human);
        assert_eq!(reviewer_items[0].batch_run_id, None);

        svc.dispatch_bot_delegation_with_origin(
            "th-cos-orig",
            &profile,
            builder,
            "implement feature",
            vec!["src/**".to_owned()],
            0,
            DelegationOrigin::ChiefOfStaff,
            Some("run-parent-1".to_owned()),
        )
        .unwrap();
        let cos_items = sched.queued_items("th-cos-orig", "builder");
        assert_eq!(cos_items.len(), 1);
        assert_eq!(cos_items[0].origin, DelegationOrigin::ChiefOfStaff);
        assert_eq!(cos_items[0].batch_run_id.as_deref(), Some("run-parent-1"));

        svc.dispatch_bot_delegation_with_origin(
            "th-cos-orig",
            &profile,
            reviewer,
            "verify patch",
            Vec::new(),
            1,
            DelegationOrigin::Bot {
                bot_id: "builder".to_owned(),
            },
            None,
        )
        .unwrap();
        let sub_items = sched.queued_items("th-cos-orig", "reviewer");
        assert_eq!(sub_items.len(), 1);
        assert_eq!(
            sub_items[0].origin,
            DelegationOrigin::Bot {
                bot_id: "builder".to_owned()
            }
        );
        assert_eq!(sub_items[0].batch_run_id, None);

        let legacy_json = serde_json::json!({
            "task_id": "t-legacy",
            "thread_id": "th-legacy",
            "project_id": "p-1",
            "bot_id": "builder",
            "prompt": "old task",
            "cursor": 0,
            "enqueued_at": "2026-12-01T00:00:00Z"
        });
        let decoded: BotQueueItem = serde_json::from_value(legacy_json).unwrap();
        assert_eq!(decoded.origin, DelegationOrigin::Human);
        assert_eq!(decoded.batch_run_id, None);
    }

    #[test]
    fn non_isolated_bots_with_owned_paths_are_marked_writers_for_single_write_lease() {
        let sched = Arc::new(BotDrainScheduler::new());
        let svc = ThreadChannelService::new(Arc::clone(&sched));
        let mut profile = ready_profile();
        let tester = CrewBotConfig {
            id: "tester".to_owned(),
            name: "Tester".to_owned(),
            role: CrewBotRole::Tester,
            face_shape: BotFaceShape::Diamond,
            face_color: "#F59E0B".to_owned(),
            provider: "claude".to_owned(),
            model: "default".to_owned(),
            effort: BotEffort::Medium,
            worktree_isolated: false,
            enabled: true,
        };
        let custom = CrewBotConfig {
            id: "custom".to_owned(),
            name: "Custom".to_owned(),
            role: CrewBotRole::Custom,
            face_shape: BotFaceShape::Pill,
            face_color: "#EC4899".to_owned(),
            provider: "claude".to_owned(),
            model: "default".to_owned(),
            effort: BotEffort::Medium,
            worktree_isolated: false,
            enabled: true,
        };
        profile.roster.push(tester.clone());
        profile.roster.push(custom.clone());

        svc.dispatch_bot_delegation(
            "th-lease",
            &profile,
            &tester,
            "add tests",
            vec!["crates/orbyn-core/src/**".to_owned()],
            0,
        )
        .unwrap();
        let tester_items = sched.queued_items("th-lease", "tester");
        assert!(tester_items[0].is_writer);

        sched.try_acquire("th-lease", "tester", 4).unwrap();
        sched.grant_execution("th-lease", "tester").unwrap();

        // Non-isolated custom bot with overlapping owned_paths must also be marked is_writer = true
        // and blocked by SingleWriteLease against the active tester bot.
        svc.dispatch_bot_delegation(
            "th-lease",
            &profile,
            &custom,
            "refactor crew",
            vec!["crates/orbyn-core/src/crew/**".to_owned()],
            0,
        )
        .unwrap();
        let custom_items = sched.queued_items("th-lease", "custom");
        assert!(custom_items[0].is_writer);
        sched.try_acquire("th-lease", "custom", 4).unwrap();
        let err = sched.grant_execution("th-lease", "custom").unwrap_err();
        assert!(err.to_string().contains("SingleWriteLease"), "{err}");
    }

    #[test]
    fn chief_entry_is_excluded_from_mentions_everyone_and_direct_target() {
        let sched = Arc::new(BotDrainScheduler::new());
        let svc = ThreadChannelService::new(sched.clone());
        let mut profile = ready_profile();
        profile.roster.insert(
            0,
            CrewBotConfig {
                id: "chief".to_owned(),
                name: "Chief of Staff".to_owned(),
                role: CrewBotRole::Architect,
                face_shape: BotFaceShape::Diamond,
                face_color: "#F59E0B".to_owned(),
                provider: "claude".to_owned(),
                model: "default".to_owned(),
                effort: BotEffort::High,
                worktree_isolated: false,
                enabled: true,
            },
        );
        let global = CrewGlobalSettings::default();

        // @chief routes directly to CoSDirect without spawning a child bot session.
        let chief_decision = svc
            .post(
                "th-chief-mention",
                &post_req("@chief plan this"),
                &profile,
                &global,
            )
            .unwrap();
        assert_eq!(chief_decision.target, ThreadRouteTarget::CoSDirect);
        assert!(svc.active_bots("th-chief-mention").is_empty());
        assert!(sched.snapshot("th-chief-mention", "chief").is_none());

        // @everyone dispatches only specialist bots, never chief.
        let everyone = svc
            .post(
                "th-everyone",
                &post_req("@everyone check this"),
                &profile,
                &global,
            )
            .unwrap();
        match everyone.target {
            ThreadRouteTarget::Everyone { bot_ids } => {
                assert!(!bot_ids.iter().any(|id| id == "chief"), "{bot_ids:?}");
                assert!(bot_ids.iter().any(|id| id == "builder"), "{bot_ids:?}");
            }
            other => panic!("expected Everyone target, got {other:?}"),
        }
        assert!(sched.snapshot("th-everyone", "chief").is_none());

        // Explicit target_bot_id = "chief" is rejected.
        let mut direct_chief = post_req("hello");
        direct_chief.target_bot_id = Some("chief".to_owned());
        assert!(
            svc.post("th-chief-direct", &direct_chief, &profile, &global)
                .is_err()
        );
    }

    #[test]
    fn retire_thread_stops_active_queued_and_paused_sessions_before_retiring() {
        let sched = Arc::new(BotDrainScheduler::new());
        let svc = ThreadChannelService::new(sched.clone());
        let profile = ready_profile();
        let global = CrewGlobalSettings::default();

        // Dispatch builder (Executing), reviewer (Paused), and designer (Queued).
        svc.post(
            "th-retire-active",
            &post_req("@builder work"),
            &profile,
            &global,
        )
        .unwrap();
        sched.try_acquire("th-retire-active", "builder", 4).unwrap();
        let exec_snap = sched
            .grant_execution("th-retire-active", "builder")
            .unwrap();
        svc.sync_bot_executing(
            "th-retire-active",
            "builder",
            &exec_snap,
            "child-builder",
            Some("/tmp/wt-builder".to_owned()),
            vec!["src/**".to_owned()],
        );

        let rev_decision = svc
            .post(
                "th-retire-active",
                &post_req("@reviewer check"),
                &profile,
                &global,
            )
            .unwrap();
        let rev_task = rev_decision
            .delegated_bots
            .iter()
            .find(|b| b.bot_id == "reviewer")
            .and_then(|b| b.active_task_id.clone())
            .unwrap();
        sched
            .try_acquire("th-retire-active", "reviewer", 4)
            .unwrap();
        sched
            .grant_execution("th-retire-active", "reviewer")
            .unwrap();
        svc.mark_task_paused("th-retire-active", &rev_task).unwrap();

        svc.post(
            "th-retire-active",
            &post_req("@designer mock"),
            &profile,
            &global,
        )
        .unwrap();

        assert_eq!(
            sched.snapshot("th-retire-active", "builder").unwrap().state,
            BotSessionState::Executing
        );
        assert_eq!(
            sched
                .snapshot("th-retire-active", "reviewer")
                .unwrap()
                .state,
            BotSessionState::Paused
        );
        assert_eq!(
            sched
                .snapshot("th-retire-active", "designer")
                .unwrap()
                .state,
            BotSessionState::Queued
        );

        let retired = svc.retire_thread("th-retire-active");
        assert!(svc.active_bots("th-retire-active").is_empty());
        assert!(
            retired
                .iter()
                .any(|(id, wt)| id == "builder" && wt.as_deref() == Some("/tmp/wt-builder")),
            "expected builder worktree in retired list: {retired:?}"
        );
        for bot_id in ["builder", "reviewer", "designer"] {
            let snap = sched.snapshot("th-retire-active", bot_id).unwrap();
            assert_eq!(
                snap.state,
                BotSessionState::Retired,
                "bot {bot_id} should be Retired after retire_thread, got {:?}",
                snap.state
            );
            assert_eq!(snap.queue_depth, 0);
        }
    }
}
