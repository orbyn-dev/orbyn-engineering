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

mod handoff;
pub(super) use handoff::DirectCaller;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use orbyn_contracts::{
    BotDrainSnapshot, BotQueueItem, BotSessionState, BotToolCallKind, BotToolCallSummary,
    CREW_MAX_DEPTH, CrewBotConfig, CrewBotRole, CrewGlobalSettings, CrewThreadMode,
    DelegatedBotSummary, DelegationOrigin, FlowSubagentRow, FlowSubagents, ProjectCrewProfile,
    ProjectCrewProfileState, ThreadBotsResponse, ThreadChannelEvent, ThreadChannelState,
    ThreadPostDecision, ThreadPostRequest, ThreadRouteTarget,
};
use tokio::sync::broadcast;

use crate::conversation::automations::rfc3339;
use crate::crew::bot_drain::{BotDrainScheduler, HelperModelOverride};
use crate::crew::channel_runner::BuilderStart;
use crate::error::{CoreError, Result};
use crate::store::Store;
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
    failed: bool,
    turns_used: u32,
}

#[derive(Clone, Debug)]
struct BuilderReport {
    child: String,
    finished: Option<BuilderStart>,
}

#[derive(Clone, Debug, Default)]
struct ThreadChannelRecord {
    project_id: Option<String>,
    state: ThreadChannelState,
    last_mode: Option<CrewThreadMode>,
    bots: HashMap<String, DelegatedBotSummary>,
    known_roles: HashMap<String, CrewBotRole>,
    tasks: Vec<TrackedTask>,
    has_substantial_builder_diff: bool,
    reviewer_approved: bool,
    checks_passed: bool,
    review_rounds: u32,
    /// A new ID on every completed builder batch prevents replay of a prior approval.
    review_id: Option<String>,
    /// Snapshot the child for each task at report time. A later turn may move a bot.
    builder_reports: BTreeMap<String, BuilderReport>,
    builder_starts: HashMap<String, BuilderStart>,
}

impl ThreadChannelRecord {
    fn begin_builder_work(&mut self) {
        self.has_substantial_builder_diff = true;
        self.reviewer_approved = false;
        self.checks_passed = false;
        self.review_id = None;
    }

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

    fn any_live_bots(&self) -> bool {
        self.bots.values().any(|b| {
            matches!(
                b.state,
                BotSessionState::Queued
                    | BotSessionState::Acquiring
                    | BotSessionState::Executing
                    | BotSessionState::Compacting
                    | BotSessionState::Paused
            )
        })
    }

    fn sync_roles_from(&mut self, profile: &ProjectCrewProfile) {
        self.project_id = Some(profile.project_id.clone());
        self.known_roles.clear();
        for bot in profile.roster.iter().filter(|bot| bot.enabled) {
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
        subagents: existing.and_then(|e| e.subagents),
        helpers: existing.map(|e| e.helpers.clone()).unwrap_or_default(),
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

fn compact_bot_name(name: &str) -> String {
    name.split_whitespace()
        .collect::<String>()
        .to_ascii_lowercase()
}

fn first_word_bot_name(name: &str) -> Option<String> {
    name.split_whitespace()
        .next()
        .map(str::to_ascii_lowercase)
        .filter(|w| !w.is_empty())
}

/// Returns true if `needle` matches `bot` by exact `id`, full `name`, or space-stripped compact
/// `name` (case-insensitive).
pub(crate) fn bot_matches_identifier(bot: &CrewBotConfig, needle: &str) -> bool {
    let trimmed = needle.trim();
    if trimmed.is_empty() {
        return false;
    }
    let compact_needle = compact_bot_name(trimmed);
    bot.id.eq_ignore_ascii_case(trimmed)
        || bot.name.eq_ignore_ascii_case(trimmed)
        || (!compact_needle.is_empty() && compact_bot_name(&bot.name) == compact_needle)
}

fn is_mention_boundary_before(text: &str, at_byte: usize) -> bool {
    if at_byte == 0 {
        return true;
    }
    text[..at_byte]
        .chars()
        .next_back()
        .is_some_and(|c| c.is_whitespace() || matches!(c, '(' | '[' | '{' | ',' | ';'))
}

fn is_mention_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

fn has_path_suffix(rest: &str) -> bool {
    let mut chars = rest.chars();
    match (chars.next(), chars.next()) {
        (Some('.' | '/'), Some(next)) => is_mention_token_char(next),
        _ => false,
    }
}

fn matches_case_insensitive_phrase(rest: &str, phrase: &str) -> Option<usize> {
    let phrase_trimmed = phrase.trim();
    if phrase_trimmed.is_empty() {
        return None;
    }
    let phrase_words: Vec<&str> = phrase_trimmed.split_whitespace().collect();
    if phrase_words.is_empty() {
        return None;
    }
    let mut cursor = 0usize;
    for (idx, word) in phrase_words.iter().enumerate() {
        if idx > 0 {
            let ws_len = rest[cursor..]
                .chars()
                .take_while(|c| c.is_whitespace())
                .map(char::len_utf8)
                .sum::<usize>();
            if ws_len == 0 {
                return None;
            }
            cursor += ws_len;
        }
        let slice = &rest[cursor..];
        let mut word_bytes = 0usize;
        let mut s_chars = slice.chars();
        let mut w_chars = word.chars();
        loop {
            match (w_chars.next(), s_chars.next()) {
                (Some(wc), Some(sc)) if wc.eq_ignore_ascii_case(&sc) => {
                    word_bytes += sc.len_utf8();
                }
                (None, _) => break,
                _ => return None,
            }
        }
        cursor += word_bytes;
    }
    let tail = &rest[cursor..];
    if tail.chars().next().is_some_and(is_mention_token_char) || has_path_suffix(tail) {
        return None;
    }
    Some(cursor)
}

/// Checks whether `text` contains a standalone `@everyone` mention (ignoring file paths/emails).
fn has_everyone_mention(text: &str) -> bool {
    for (at_byte, ch) in text.char_indices() {
        if ch != '@' || !is_mention_boundary_before(text, at_byte) {
            continue;
        }
        let after = &text[at_byte + 1..];
        if matches_case_insensitive_phrase(after, "everyone").is_some() {
            return true;
        }
    }
    false
}

/// Resolves `@Name` / `@id` / `@"Multi Word"` / `@FirstWord` / `@CompactName` mentions in order
/// against `enabled_bots`, staying aligned with frontend `hasBotMentionInText` while ignoring file
/// references such as `@README.md` or `@src/lib.rs`.
fn resolve_mentioned_bots<'a>(
    text: &str,
    enabled_bots: &[&'a CrewBotConfig],
) -> Vec<&'a CrewBotConfig> {
    let mut matched: Vec<&'a CrewBotConfig> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    // Sort multi-word full-name candidates longest-first so `@QA Lead` wins over `@QA`.
    let mut by_name_len: Vec<&'a CrewBotConfig> = enabled_bots.to_vec();
    by_name_len.sort_by_key(|a| std::cmp::Reverse(a.name.trim().len()));

    let mut byte_idx = 0usize;
    while byte_idx < text.len() {
        let Some(rel_at) = text[byte_idx..].find('@') else {
            break;
        };
        let at_byte = byte_idx + rel_at;
        byte_idx = at_byte + 1;
        if !is_mention_boundary_before(text, at_byte) {
            continue;
        }
        let after = &text[at_byte + 1..];
        if after.is_empty() {
            break;
        }

        // 1. Quoted multi-word mention: `@"QA Lead"` or `@'QA Lead'`.
        if let Some(quote) = after.chars().next().filter(|&c| c == '"' || c == '\'') {
            let inner = &after[quote.len_utf8()..];
            if let Some(end_rel) = inner.find(quote) {
                let candidate = inner[..end_rel].trim();
                if let Some(cfg) = enabled_bots
                    .iter()
                    .find(|b| bot_matches_identifier(b, candidate))
                    .copied()
                {
                    if seen.insert(cfg.id.clone()) {
                        matched.push(cfg);
                    }
                    byte_idx = at_byte + 1 + quote.len_utf8() + end_rel + quote.len_utf8();
                    continue;
                }
            }
        }

        // 2. Unquoted full multi-word bot name match (longest name first).
        if let Some((cfg, consumed)) = by_name_len.iter().find_map(|b| {
            let trimmed = b.name.trim();
            if trimmed.contains(char::is_whitespace) {
                matches_case_insensitive_phrase(after, trimmed).map(|len| (*b, len))
            } else {
                None
            }
        }) {
            if seen.insert(cfg.id.clone()) {
                matched.push(cfg);
            }
            byte_idx = at_byte + 1 + consumed;
            continue;
        }

        // 3. Single-token mention `@token` (aligned with frontend `/(?:^|\s)@([A-Za-z0-9_-]+)(?![./A-Za-z0-9_-])/`).
        let token_len: usize = after
            .chars()
            .take_while(|c| is_mention_token_char(*c))
            .map(char::len_utf8)
            .sum();
        if token_len == 0 {
            continue;
        }
        let tail = &after[token_len..];
        if has_path_suffix(tail) {
            byte_idx = at_byte + 1 + token_len;
            continue;
        }
        let token = after[..token_len].to_ascii_lowercase();
        let found = enabled_bots
            .iter()
            .find(|b| b.id.eq_ignore_ascii_case(&token) || b.name.eq_ignore_ascii_case(&token))
            .or_else(|| {
                enabled_bots
                    .iter()
                    .find(|b| compact_bot_name(&b.name) == token)
            })
            .or_else(|| {
                let mut first_matches = enabled_bots
                    .iter()
                    .filter(|b| first_word_bot_name(&b.name).as_deref() == Some(token.as_str()));
                let first = first_matches.next()?;
                if first_matches.next().is_none() {
                    Some(first)
                } else {
                    // Ambiguous first word across multiple bots: match first only if exact prefix; avoid misrouting.
                    None
                }
            })
            .copied();
        if let Some(cfg) = found
            && seen.insert(cfg.id.clone())
        {
            matched.push(cfg);
        }
        byte_idx = at_byte + 1 + token_len;
    }

    matched
}

pub(crate) fn is_continue_command(text: &str) -> bool {
    let normalized = text
        .trim()
        .trim_end_matches(['.', '!', '?'])
        .to_ascii_lowercase();
    matches!(normalized.as_str(), "continue" | "resume")
}

fn is_builder_writer(cfg: &CrewBotConfig) -> bool {
    super::channel_runner::is_writer_bot_config(cfg)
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
        self.emit_update(thread_id, state, bots, None);
    }

    fn emit_update(
        &self,
        thread_id: &str,
        state: ThreadChannelState,
        bots: Vec<DelegatedBotSummary>,
        handoff: Option<orbyn_contracts::ThreadChannelHandoff>,
    ) {
        let event = ThreadChannelEvent {
            handoff,
            thread_id: thread_id.to_owned(),
            state,
            bots,
            timestamp: crate::util::now(),
        };
        let _ = self.events.send(event);
    }

    /// Reads the current channel state and nested delegated bot summaries for `thread_id`.
    pub fn thread_bots(&self, thread_id: &str) -> ThreadBotsResponse {
        let threads = self.threads.lock().expect("channel_router mutex poisoned");
        match threads.get(thread_id) {
            Some(rec) => ThreadBotsResponse {
                goal: None,
                thread_id: thread_id.to_owned(),
                state: rec.state,
                bots: rec.sorted_bots(),
            },
            None => ThreadBotsResponse {
                goal: None,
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
            goal: None,
            thread_id: thread_id.to_owned(),
            state: rec.state,
            bots: rec.sorted_bots(),
        }
    }

    /// Reuse the channel invalidation signal. Full goal evidence is fetched via the thread snapshot.
    pub(super) fn notify_goal(&self, thread_id: &str) {
        let _ = self.events.send(self.snapshot_event(thread_id));
    }

    /// Builds a fresh snapshot `ThreadChannelEvent` with a real RFC 3339 timestamp for SSE streams.
    pub fn snapshot_event(&self, thread_id: &str) -> ThreadChannelEvent {
        let current = self.thread_bots(thread_id);
        ThreadChannelEvent {
            handoff: None,
            thread_id: current.thread_id,
            state: current.state,
            bots: current.bots,
            timestamp: crate::util::now(),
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

    /// Transitions every thread belonging to `project_id` currently waiting in `SetupGate`
    /// out to `Routing`, emitting live SSE updates for each transitioned thread.
    pub fn on_project_profile_ready(&self, project_id: &str) -> Vec<String> {
        let waiting: Vec<String> = {
            let threads = self.threads.lock().expect("channel_router mutex poisoned");
            threads
                .iter()
                .filter(|(_, rec)| {
                    rec.project_id.as_deref() == Some(project_id)
                        && rec.state == ThreadChannelState::SetupGate
                })
                .map(|(thread_id, _)| thread_id.clone())
                .collect()
        };
        let mut transitioned = Vec::new();
        for thread_id in waiting {
            if self.on_profile_ready(&thread_id).is_ok() {
                transitioned.push(thread_id);
            }
        }
        transitioned
    }

    /// Rehydrates Region B thread summaries from persisted Region D FIFO queue items on startup
    /// so restarted daemons immediately surface queued bots before the first drain runs.
    pub fn rehydrate_persisted_queues(&self, store: &Store) {
        let queued_items = self.scheduler.all_queued_items();
        if queued_items.is_empty() {
            return;
        }
        let mut profiles: HashMap<String, ProjectCrewProfile> = HashMap::new();
        let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
        for item in queued_items {
            let profile = profiles.entry(item.project_id.clone()).or_insert_with(|| {
                store
                    .project_crew_profile(&item.project_id)
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| ProjectCrewProfile::unconfigured(&item.project_id))
            });
            let rec = threads.entry(item.thread_id.clone()).or_default();
            rec.sync_roles_from(profile);
            let cfg = super::channel_runner::parallel::queued_config(profile, &item)
                .unwrap_or_else(|| CrewBotConfig {
                    id: item.bot_id.clone(),
                    name: item.bot_id.clone(),
                    role: CrewBotRole::Custom,
                    face_shape: orbyn_contracts::BotFaceShape::Circle,
                    face_color: "#64748B".to_owned(),
                    provider: item.provider.clone().unwrap_or_default(),
                    model: item.model.clone().unwrap_or_else(|| "default".to_owned()),
                    effort: item.effort.unwrap_or_default(),
                    worktree_isolated: item.is_writer,
                    enabled: true,
                    skill_profile: None,
                });
            let builder_root = is_builder_writer(&cfg);
            if !rec.tasks.iter().any(|t| t.task_id == item.task_id) {
                rec.tasks.push(TrackedTask {
                    task_id: item.task_id.clone(),
                    bot_id: cfg.id.clone(),
                    origin: item.origin.clone(),
                    batch_run_id: item.batch_run_id.clone(),
                    is_builder_root: builder_root,
                    paused: false,
                    reported: false,
                    failed: false,
                    turns_used: 0,
                });
            }
            if builder_root {
                rec.has_substantial_builder_diff = true;
            }
            let snap = self.scheduler.snapshot(&item.thread_id, &cfg.id);
            let queue_depth = snap.as_ref().map_or(1, |s| s.queue_depth);
            let state = snap.as_ref().map_or(BotSessionState::Queued, |s| s.state);
            let summary = summary_from_config(
                &item.thread_id,
                &cfg,
                state,
                Some(item.task_id.clone()),
                queue_depth,
                rec.bots.get(&cfg.id),
            );
            rec.bots.insert(cfg.id.clone(), summary);
            rec.state = ThreadChannelState::Dispatched;
        }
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
        let explicit_target = request
            .target_bot_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        if explicit_target.is_some()
            || request.reply_to_task_id.is_some()
            || has_everyone_mention(&request.text)
            || !resolve_mentioned_bots(&request.text, &enabled_bots).is_empty()
        {
            self.scheduler.allow_goal_task(thread_id, None)?;
        }
        // 0. DeterministicFirst: reply_to_task_id (0 LLM calls).
        // Evaluated before `target_bot_id` so drawer replies carrying both `reply_to_task_id` and
        // `target_bot_id` route deterministically to the referenced task; if both are present and
        // the task id is no longer tracked (e.g., after daemon restart), fall through to `target_bot_id`.
        if let Some(reply_task_id) = request
            .reply_to_task_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let task_lookup: Option<(String, bool)> = {
                let threads = self.threads.lock().expect("channel_router mutex poisoned");
                threads.get(thread_id).and_then(|rec| {
                    rec.tasks
                        .iter()
                        .rev()
                        .find(|t| t.task_id == reply_task_id)
                        .map(|t| (t.bot_id.clone(), t.paused))
                })
            };
            if let Some((found_bot_id, is_paused)) = task_lookup {
                if is_continue_command(&request.text)
                    && is_paused
                    && let Some((task_id, bot_id, bots)) = self.resume_paused_task(
                        thread_id,
                        profile,
                        recorded_mode,
                        Some(&found_bot_id),
                    )?
                {
                    let state = self.thread_bots(thread_id).state;
                    self.emit(thread_id, state, bots.clone());
                    return Ok(ThreadPostDecision {
                        thread_id: thread_id.to_owned(),
                        state,
                        target: ThreadRouteTarget::Continue { task_id, bot_id },
                        llm_routing_calls: 0,
                        stale_reasons: Vec::new(),
                        delegated_bots: bots,
                    });
                }

                let cfg = enabled_bots
                    .iter()
                    .find(|b| b.id == found_bot_id)
                    .copied()
                    .ok_or_else(|| {
                        CoreError::Invalid(format!(
                            "bot '{found_bot_id}' for task '{reply_task_id}' is disabled or removed"
                        ))
                    })?;

                let (state, bots) = {
                    let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
                    let rec = threads.entry(thread_id.to_owned()).or_default();
                    rec.sync_roles_from(profile);
                    self.settle_paused_for_new_dispatch(thread_id, rec, &cfg.id);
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
                    if is_builder_writer(cfg) {
                        rec.begin_builder_work();
                        if let Some(task) =
                            rec.tasks.iter_mut().find(|t| t.task_id == reply_task_id)
                        {
                            task.is_builder_root = true;
                            task.reported = false;
                            task.failed = false;
                        }
                    }
                    let next_state = Self::next_state_for_dispatch(rec, &[cfg]);
                    rec.state = next_state;
                    (next_state, rec.sorted_bots())
                };
                self.emit(thread_id, state, bots.clone());
                return Ok(ThreadPostDecision {
                    thread_id: thread_id.to_owned(),
                    state,
                    target: ThreadRouteTarget::ReplyToTask {
                        task_id: reply_task_id.to_owned(),
                        bot_id: found_bot_id,
                    },
                    llm_routing_calls: 0,
                    stale_reasons: Vec::new(),
                    delegated_bots: bots,
                });
            } else if explicit_target.is_none() {
                return Err(CoreError::NotFound(format!(
                    "task '{reply_task_id}' in thread '{thread_id}'"
                )));
            }
        }

        // 1. DeterministicFirst: explicit target_bot_id (direct drawer reply, 0 LLM calls).
        if let Some(target) = explicit_target {
            let cfg = enabled_bots
                .iter()
                .find(|b| bot_matches_identifier(b, target))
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
                let state = self.thread_bots(thread_id).state;
                self.emit(thread_id, state, bots.clone());
                return Ok(ThreadPostDecision {
                    thread_id: thread_id.to_owned(),
                    state,
                    target: ThreadRouteTarget::Continue { task_id, bot_id },
                    llm_routing_calls: 0,
                    stale_reasons: Vec::new(),
                    delegated_bots: bots,
                });
            }

            let (state, _, bots) = self.dispatch_to_bots(
                thread_id,
                profile,
                &[cfg],
                &request.text,
                Some(recorded_mode),
            )?;
            self.emit(thread_id, state, bots.clone());
            return Ok(ThreadPostDecision {
                thread_id: thread_id.to_owned(),
                state,
                target: ThreadRouteTarget::DirectBot {
                    bot_id: cfg.id.clone(),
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
            let state = self.thread_bots(thread_id).state;
            self.emit(thread_id, state, bots.clone());
            return Ok(ThreadPostDecision {
                thread_id: thread_id.to_owned(),
                state,
                target: ThreadRouteTarget::Continue { task_id, bot_id },
                llm_routing_calls: 0,
                stale_reasons: Vec::new(),
                delegated_bots: bots,
            });
        }

        // 3. DeterministicFirst: @everyone and @Name (single or multiple, including multi-word names, 0 LLM calls).
        if has_everyone_mention(&request.text) {
            if enabled_bots.is_empty() {
                return Err(CoreError::Invalid(
                    "no enabled bots in project crew profile".into(),
                ));
            }
            let (state, bot_ids, bots) = self.dispatch_to_bots(
                thread_id,
                profile,
                &enabled_bots,
                &request.text,
                Some(recorded_mode),
            )?;
            self.emit(thread_id, state, bots.clone());
            return Ok(ThreadPostDecision {
                thread_id: thread_id.to_owned(),
                state,
                target: ThreadRouteTarget::Everyone { bot_ids },
                llm_routing_calls: 0,
                stale_reasons: Vec::new(),
                delegated_bots: bots,
            });
        }

        let matched_bots = resolve_mentioned_bots(&request.text, &enabled_bots);
        if !matched_bots.is_empty() {
            let (state, bot_ids, bots) = self.dispatch_to_bots(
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
            self.emit(thread_id, state, bots.clone());
            return Ok(ThreadPostDecision {
                thread_id: thread_id.to_owned(),
                state,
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

    fn next_state_for_dispatch(
        rec: &ThreadChannelRecord,
        targets: &[&CrewBotConfig],
    ) -> ThreadChannelState {
        if targets.iter().any(|cfg| is_builder_writer(cfg)) {
            return ThreadChannelState::Dispatched;
        }
        if rec.review_id.is_some()
            && rec.state != ThreadChannelState::Verifying
            && targets.iter().all(|cfg| cfg.role == CrewBotRole::Reviewer)
        {
            return ThreadChannelState::Reviewing;
        }
        // Read-only side work cannot supersede a pending review. In particular,
        // starting a tester never grants that bot the authority to close it.
        if matches!(
            rec.state,
            ThreadChannelState::Reviewing | ThreadChannelState::Verifying
        ) {
            return rec.state;
        }
        ThreadChannelState::Dispatched
    }

    fn settle_paused_for_new_dispatch(
        &self,
        thread_id: &str,
        rec: &mut ThreadChannelRecord,
        bot_id: &str,
    ) {
        if let Some(snap) = self.scheduler.snapshot(thread_id, bot_id)
            && snap.state == BotSessionState::Paused
        {
            let _ = self
                .scheduler
                .settle_interrupted_turn(thread_id, bot_id, false);
        }
        for task in rec
            .tasks
            .iter_mut()
            .filter(|t| t.bot_id == bot_id && t.paused)
        {
            task.paused = false;
        }
    }

    /// Resumes the latest paused task (optionally scoped to `filter_bot_id`) by re-enqueueing it
    /// onto `BotDrainScheduler` (`Paused -> Queued`) so `kick_channel_drain` acquires a slot and
    /// launches a real engine run without wedging in `Executing`.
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

        let resume_prompt = format!(
            "Continue task `{task_id}` from where you stopped and finish the remaining work."
        );
        let snap = if let Some(existing) = self.scheduler.snapshot(thread_id, &bot_id) {
            if existing.state == BotSessionState::Paused {
                self.scheduler
                    .requeue_paused(thread_id, &bot_id, Some(resume_prompt))?
            } else if let Some(cfg) = profile.roster.iter().find(|b| b.id == bot_id && b.enabled) {
                self.enqueue_for_bot(
                    thread_id,
                    &profile.project_id,
                    cfg,
                    task_id.clone(),
                    &resume_prompt,
                )?
            } else {
                return Err(CoreError::Invalid(format!(
                    "bot '{bot_id}' for paused task '{task_id}' is disabled or removed"
                )));
            }
        } else if let Some(cfg) = profile.roster.iter().find(|b| b.id == bot_id && b.enabled) {
            self.enqueue_for_bot(
                thread_id,
                &profile.project_id,
                cfg,
                task_id.clone(),
                &resume_prompt,
            )?
        } else {
            return Err(CoreError::Invalid(format!(
                "bot '{bot_id}' for paused task '{task_id}' is disabled or removed"
            )));
        };

        if let Some(paused_task) = rec
            .tasks
            .iter_mut()
            .rev()
            .find(|t| t.task_id == task_id && t.paused)
        {
            paused_task.paused = false;
            // Explicit user "continue" grants a fresh turn budget window.
            paused_task.turns_used = 0;
        }
        if let Some(summary) = rec.bots.get_mut(&bot_id) {
            summary.state = snap.state;
            summary.status_label = status_label_for(snap.state);
            summary.active_task_id = snap.active_task_id.or_else(|| Some(task_id.clone()));
            summary.queue_depth = snap.queue_depth;
            summary.active_tool_calls.clear();
            summary.last_error = None;
        }
        rec.last_mode = Some(recorded_mode);
        if let Some(cfg) = profile.roster.iter().find(|b| b.id == bot_id) {
            if is_builder_writer(cfg) {
                rec.begin_builder_work();
            }
            rec.state = Self::next_state_for_dispatch(rec, &[cfg]);
        } else {
            rec.state = ThreadChannelState::Dispatched;
        }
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
    ) -> Result<(ThreadChannelState, Vec<String>, Vec<DelegatedBotSummary>)> {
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
            self.settle_paused_for_new_dispatch(thread_id, rec, &cfg.id);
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
                failed: false,
                turns_used: 0,
            });
            if builder_root {
                rec.begin_builder_work();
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
        let next_state = Self::next_state_for_dispatch(rec, targets);
        rec.state = next_state;
        Ok((next_state, bot_ids, rec.sorted_bots()))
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
    /// syncing with `BotDrainScheduler` if the bot is currently `Executing | Compacting | Acquiring`.
    pub fn mark_task_paused(&self, thread_id: &str, task_id: &str) -> Result<()> {
        let payload = {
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
                && matches!(
                    snap.state,
                    BotSessionState::Executing
                        | BotSessionState::Compacting
                        | BotSessionState::Acquiring
                )
            {
                self.scheduler.pause(thread_id, &bot_id)?;
            }

            if let Some(task) = rec.tasks.iter_mut().find(|t| t.task_id == task_id) {
                task.paused = true;
            }
            if let Some(bot) = rec.bots.get_mut(&bot_id) {
                bot.state = BotSessionState::Paused;
                bot.status_label = status_label_for(BotSessionState::Paused);
                bot.active_tool_calls.clear();
            }
            (rec.state, rec.sorted_bots())
        };
        self.emit(thread_id, payload.0, payload.1);
        Ok(())
    }

    /// Pauses an active bot task (e.g. on user `Stop bot`, `TurnBudgetHit`, or interrupted run)
    /// so deterministic `"continue"` can resume it, updating summary fields and emitting SSE.
    pub fn pause_bot_task(
        &self,
        thread_id: &str,
        bot_id: &str,
        task_id: &str,
        status_label: String,
        last_summary: Option<String>,
        last_error: Option<String>,
    ) -> Option<BotDrainSnapshot> {
        let snap = self.scheduler.stop_bot(thread_id, bot_id).ok()?;
        let payload = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let rec = threads.get_mut(thread_id)?;
            if snap.state == BotSessionState::Paused
                && let Some(task) = rec.tasks.iter_mut().rev().find(|t| t.task_id == task_id)
            {
                task.paused = true;
            }
            if let Some(bot) = rec.bots.get_mut(bot_id) {
                bot.state = snap.state;
                bot.active_task_id = snap.active_task_id.clone();
                bot.queue_depth = snap.queue_depth;
                bot.owned_paths = snap.owned_paths.clone();
                bot.status_label = status_label;
                bot.active_tool_calls.clear();
                if last_summary.is_some() {
                    bot.last_summary = last_summary;
                }
                bot.last_error = last_error;
            }
            if rec.known_roles.get(bot_id) == Some(&CrewBotRole::Reviewer)
                && matches!(
                    rec.state,
                    ThreadChannelState::Reviewing | ThreadChannelState::Verifying
                )
            {
                rec.reviewer_approved = false;
                rec.checks_passed = false;
                rec.state = ThreadChannelState::Idle;
            }
            if rec.state == ThreadChannelState::Dispatched
                && (!rec.has_substantial_builder_diff || rec.review_id.is_some())
                && !rec.any_live_bots()
            {
                rec.state = ThreadChannelState::Idle;
            }
            (rec.state, rec.sorted_bots())
        };
        self.emit(thread_id, payload.0, payload.1);
        Some(snap)
    }

    /// Records a started turn for `task_id` and returns the updated total turn count for that task.
    pub fn record_task_turn_started(&self, thread_id: &str, task_id: &str) -> u32 {
        let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
        let Some(rec) = threads.get_mut(thread_id) else {
            return 1;
        };
        let Some(task) = rec.tasks.iter_mut().rev().find(|t| t.task_id == task_id) else {
            return 1;
        };
        task.turns_used = task.turns_used.saturating_add(1);
        task.turns_used
    }

    /// Reads how many turns `task_id` has spent since dispatch or last user `"continue"`.
    pub fn task_turns_used(&self, thread_id: &str, task_id: &str) -> u32 {
        let threads = self.threads.lock().expect("channel_router mutex poisoned");
        threads
            .get(thread_id)
            .and_then(|rec| {
                rec.tasks
                    .iter()
                    .rev()
                    .find(|t| t.task_id == task_id)
                    .map(|t| t.turns_used)
            })
            .unwrap_or(0)
    }

    /// Marks `task_id` as failed; if no non-failed builder root tasks remain and no bots are live,
    /// releases `has_substantial_builder_diff` and settles `Dispatched -> Idle`.
    pub fn mark_task_failed(&self, thread_id: &str, task_id: &str) {
        let payload = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let Some(rec) = threads.get_mut(thread_id) else {
                return;
            };
            let failed_role = rec
                .tasks
                .iter_mut()
                .rev()
                .find(|t| t.task_id == task_id)
                .map(|task| {
                    task.failed = true;
                    task.paused = false;
                    (
                        task.is_builder_root,
                        rec.known_roles.get(&task.bot_id).copied(),
                    )
                });
            let failed_reviewer = matches!(failed_role, Some((_, Some(CrewBotRole::Reviewer))));
            let failed_builder = matches!(failed_role, Some((true, _)));
            if failed_builder {
                rec.builder_reports.remove(task_id);
            }
            let any_surviving_builder = rec.tasks.iter().any(|t| t.is_builder_root && !t.failed);
            if failed_reviewer
                && matches!(
                    rec.state,
                    ThreadChannelState::Reviewing | ThreadChannelState::Verifying
                )
            {
                rec.reviewer_approved = false;
                rec.checks_passed = false;
                rec.state = ThreadChannelState::Idle;
                Some((rec.state, rec.sorted_bots()))
            } else if failed_builder
                && any_surviving_builder
                && rec.state == ThreadChannelState::Dispatched
                && rec
                    .tasks
                    .iter()
                    .filter(|t| t.is_builder_root && !t.failed)
                    .all(|t| t.reported)
            {
                // A failed last sibling has no success callback. Keep surviving work
                // available to a later reviewer, explicitly unverified meanwhile.
                rec.review_id = Some(new_id());
                rec.reviewer_approved = false;
                rec.checks_passed = false;
                rec.state = ThreadChannelState::Idle;
                Some((rec.state, rec.sorted_bots()))
            } else if rec.has_substantial_builder_diff && !any_surviving_builder {
                rec.has_substantial_builder_diff = false;
                if rec.state == ThreadChannelState::Dispatched && !rec.any_live_bots() {
                    rec.state = ThreadChannelState::Idle;
                    Some((rec.state, rec.sorted_bots()))
                } else {
                    None
                }
            } else {
                None
            }
        };
        if let Some((state, bots)) = payload {
            self.emit(thread_id, state, bots);
        }
    }

    /// A retry keeps its baseline only while it stays in the same checkout.
    pub(super) fn record_builder_start(&self, thread_id: &str, task_id: &str, start: BuilderStart) {
        let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
        if let Some(rec) = threads.get_mut(thread_id)
            && rec
                .tasks
                .iter()
                .any(|task| task.is_builder_root && task.task_id == task_id)
            && !rec
                .builder_starts
                .get(task_id)
                .is_some_and(|old| old.same_checkout(&start))
        {
            rec.builder_starts.insert(task_id.to_owned(), start);
        }
    }

    pub(super) fn review_starts(
        &self,
        thread_id: &str,
        id: &str,
    ) -> Option<Vec<(String, BuilderStart, BuilderStart)>> {
        let threads = self.threads.lock().expect("channel_router mutex poisoned");
        let rec = threads.get(thread_id)?;
        if rec.review_id.as_deref() != Some(id) {
            return None;
        }
        rec.builder_reports
            .iter()
            .map(|(task, report)| {
                Some((
                    report.child.clone(),
                    rec.builder_starts.get(task)?.clone(),
                    report.finished.clone()?,
                ))
            })
            .collect()
    }

    /// The proof must cover every builder checkout in this batch, including nested worktrees.
    pub(super) fn review_scope(&self, thread_id: &str) -> Option<(String, Vec<String>)> {
        let threads = self.threads.lock().expect("channel_router mutex poisoned");
        let rec = threads.get(thread_id)?;
        Some((
            rec.review_id.clone()?,
            rec.builder_reports
                .values()
                .map(|report| report.child.clone())
                .collect(),
        ))
    }

    /// Release the channel without certifying a diff. A later Reviewer can retry the same
    /// batch, while a new writer invalidates the review ID.
    pub(super) fn settle_unverified(&self, thread_id: &str, review_id: &str) {
        let bots = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let Some(rec) = threads.get_mut(thread_id) else {
                return;
            };
            if rec.review_id.as_deref() != Some(review_id)
                || !matches!(
                    rec.state,
                    ThreadChannelState::Reviewing | ThreadChannelState::Verifying
                )
            {
                return;
            }
            rec.reviewer_approved = false;
            rec.checks_passed = false;
            rec.state = ThreadChannelState::Idle;
            rec.sorted_bots()
        };
        self.emit(thread_id, ThreadChannelState::Idle, bots);
    }

    /// Implements Region C `Failed -> Running` retry or reassignment on `ThreadChannelService`,
    /// re-enqueueing the failed task onto `target_bot` and emitting a live SSE update.
    pub fn retry_or_reassign_failed_task(
        &self,
        thread_id: &str,
        failed_bot_id: &str,
        target_bot: &CrewBotConfig,
        profile: &ProjectCrewProfile,
        override_cfg: Option<HelperModelOverride>,
    ) -> Result<(String, BotDrainSnapshot, Vec<DelegatedBotSummary>)> {
        let reassign_to = (target_bot.id != failed_bot_id).then_some(target_bot.id.as_str());
        let (task_id, snap) = self.scheduler.retry_failed_task(
            thread_id,
            failed_bot_id,
            reassign_to,
            override_cfg,
        )?;
        let (state, bots) = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let rec = threads.entry(thread_id.to_owned()).or_default();
            rec.sync_roles_from(profile);
            let builder_root = is_builder_writer(target_bot);
            if let Some(task) = rec.tasks.iter_mut().rev().find(|t| t.task_id == task_id) {
                task.bot_id = target_bot.id.clone();
                task.is_builder_root = builder_root;
                task.failed = false;
                task.paused = false;
                task.reported = false;
                task.turns_used = 0;
            } else {
                rec.tasks.push(TrackedTask {
                    task_id: task_id.clone(),
                    bot_id: target_bot.id.clone(),
                    origin: DelegationOrigin::ChiefOfStaff,
                    batch_run_id: None,
                    is_builder_root: builder_root,
                    paused: false,
                    reported: false,
                    failed: false,
                    turns_used: 0,
                });
            }
            if builder_root {
                rec.begin_builder_work();
            }
            let mut summary = summary_from_config(
                thread_id,
                target_bot,
                snap.state,
                snap.active_task_id
                    .clone()
                    .or_else(|| Some(task_id.clone())),
                snap.queue_depth,
                rec.bots.get(&target_bot.id),
            );
            summary.last_error = None;
            rec.bots.insert(target_bot.id.clone(), summary);
            let next_state = Self::next_state_for_dispatch(rec, &[target_bot]);
            rec.state = next_state;
            (next_state, rec.sorted_bots())
        };
        self.emit(thread_id, state, bots.clone());
        Ok((task_id, snap, bots))
    }

    /// Reports a builder root task done; when all non-failed builder root tasks are reported,
    /// transitions `Dispatched -> Reviewing`.
    pub(super) fn report_builder_task(
        &self,
        thread_id: &str,
        task_id: &str,
        child_thread_id: &str,
        finished: Option<BuilderStart>,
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
            rec.builder_reports
                .entry(task_id.to_owned())
                .or_insert(BuilderReport {
                    child: child_thread_id.to_owned(),
                    finished,
                });
            let all_reported = rec
                .tasks
                .iter()
                .filter(|t| t.is_builder_root && !t.failed)
                .all(|t| t.reported);
            if all_reported {
                rec.review_id = Some(new_id());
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
    pub(super) fn record_review_verdict(
        &self,
        thread_id: &str,
        review_id: &str,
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
            if rec.review_id.as_deref() != Some(review_id) {
                return Err(CoreError::Invalid(
                    "This review is stale. Review the latest batch.".into(),
                ));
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
                    // New fix turns get new IDs. Keep the prior reports in scope but
                    // never wait on their already-finished turns to report again.
                    rec.review_id = None;
                    rec.state = ThreadChannelState::Dispatched;
                }
                ReviewVerdict::Approve => {
                    rec.reviewer_approved = true;
                    rec.state = ThreadChannelState::Verifying;
                }
            }
            (rec.state, rec.sorted_bots())
        };
        self.emit(thread_id, state, bots);
        Ok(state)
    }

    /// Only the proof checker can produce a verified batch. Recheck its identity
    /// while holding the channel lock, after any asynchronous checkout reads.
    pub(super) fn record_verified_review(
        &self,
        thread_id: &str,
        proof: super::channel_runner::VerifiedReview,
    ) -> Result<()> {
        let bots = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let rec = threads
                .get_mut(thread_id)
                .ok_or_else(|| CoreError::NotFound(format!("thread '{thread_id}'")))?;
            if rec.state != ThreadChannelState::Verifying
                || !rec.reviewer_approved
                || rec.review_id.as_deref() != Some(proof.review_id())
                || rec.any_live_bots()
            {
                return Err(CoreError::Invalid(
                    "IndependentReviewGate: the review changed or workers are still active.".into(),
                ));
            }
            rec.checks_passed = true;
            rec.has_substantial_builder_diff = false;
            rec.state = ThreadChannelState::Idle;
            rec.review_id = None;
            rec.builder_reports.clear();
            rec.builder_starts.clear();
            rec.review_rounds = 0;
            for task in &mut rec.tasks {
                task.is_builder_root = false;
            }
            rec.sorted_bots()
        };
        self.emit(thread_id, ThreadChannelState::Idle, bots);
        Ok(())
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
            false,
            None,
        )
    }

    /// Enqueues a bot delegation using a caller-generated `task_id` so callers such as
    /// `crew_delegate_tool` can register the task in `ChannelWakeCoordinator` before the task
    /// becomes visible to `BotDrainScheduler`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn dispatch_bot_delegation_with_id(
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
        goal_step: bool,
        caller: Option<DirectCaller>,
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

        self.scheduler.allow_goal_task(thread_id, Some(&task_id))?;
        let is_writer = cfg.worktree_isolated || !owned_paths.is_empty();

        let (state, snap, sorted_bots, handoff) = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let rec = threads.entry(thread_id.to_owned()).or_default();
            rec.sync_roles_from(profile);
            self.settle_paused_for_new_dispatch(thread_id, rec, &cfg.id);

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

            let handoff = caller
                .filter(|_| {
                    depth == 1 && !goal_step && !rec.tasks.iter().any(|t| t.task_id == task_id)
                })
                .and_then(|caller| {
                    caller.queued(rec, &origin, cfg, &task_id, batch_run_id.as_deref())
                });

            // A claimed goal owns its own review and check steps at the integrated
            // revision. It must never open or certify an ordinary Team batch.
            let builder_root = !goal_step && is_builder_writer(cfg);
            rec.tasks.push(TrackedTask {
                task_id: task_id.clone(),
                bot_id: cfg.id.clone(),
                origin,
                batch_run_id,
                is_builder_root: builder_root,
                paused: false,
                reported: false,
                failed: false,
                turns_used: 0,
            });
            if builder_root {
                rec.begin_builder_work();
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
            let next_state = if goal_step {
                ThreadChannelState::Dispatched
            } else {
                Self::next_state_for_dispatch(rec, &[cfg])
            };
            rec.state = next_state;
            (next_state, snap, rec.sorted_bots(), handoff)
        };

        self.emit_update(thread_id, state, sorted_bots.clone(), handoff);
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

    pub(super) fn sync_review_finished(
        &self,
        thread_id: &str,
        bot_id: &str,
        status: &str,
        summary: Option<String>,
    ) {
        self.update_bot_and_emit(thread_id, bot_id, |bot| {
            if bot.state != BotSessionState::Dormant || bot.status_label != "Checking" {
                return false;
            }
            bot.status_label = status.to_owned();
            bot.last_summary = summary;
            true
        });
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
    /// `worktree`, `owned_paths`, and `subagents`, clearing stale errors/tool calls/helpers, and emitting SSE.
    #[allow(clippy::too_many_arguments)]
    pub fn sync_bot_executing(
        &self,
        thread_id: &str,
        bot_id: &str,
        snap: &BotDrainSnapshot,
        worker_thread_id: &str,
        worktree: Option<String>,
        owned_paths: Vec<String>,
        subagents: Option<FlowSubagents>,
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
            bot.subagents = subagents;
            bot.helpers.clear();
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

    /// Updates a bot's live status label (for background task progress and tool heartbeats),
    /// emitting SSE only when the label actually changes.
    pub fn record_bot_status_progress(&self, thread_id: &str, bot_id: &str, label: &str) {
        self.update_bot_and_emit(thread_id, bot_id, |bot| {
            if bot.status_label == label {
                return false;
            }
            bot.status_label = label.to_owned();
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

    /// Updates a bot's live attributed helper rows and subagent reporting capability, emitting SSE when changed.
    pub fn record_bot_helpers(
        &self,
        thread_id: &str,
        bot_id: &str,
        subagents: Option<FlowSubagents>,
        helpers: Vec<FlowSubagentRow>,
    ) {
        self.update_bot_and_emit(thread_id, bot_id, |bot| {
            let next_subagents = subagents.or(bot.subagents);
            if bot.subagents == next_subagents && bot.helpers == helpers {
                return false;
            }
            bot.subagents = next_subagents;
            bot.helpers = helpers;
            true
        });
    }

    /// Syncs a bot summary when a turn finishes, clearing stale `owned_paths` / `active_tool_calls`,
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
            bot.owned_paths = snap.owned_paths.clone();
            bot.status_label = status_label;
            bot.active_tool_calls.clear();
            bot.last_summary = last_summary;
            bot.last_error = last_error;

            if rec.state == ThreadChannelState::Dispatched
                && (!rec.has_substantial_builder_diff || rec.review_id.is_some())
                && !rec.any_live_bots()
            {
                rec.state = ThreadChannelState::Idle;
            }
            (rec.state, rec.sorted_bots())
        };
        self.emit(thread_id, payload.0, payload.1);
    }

    pub(super) fn discard_goal_routes(
        &self,
        thread_id: &str,
        ids: &std::collections::HashSet<&str>,
    ) {
        let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
        if let Some(rec) = threads.get_mut(thread_id) {
            rec.tasks
                .retain(|task| !ids.contains(task.task_id.as_str()));
        }
    }

    /// Stops all delegated work in a thread (`Dispatched -> Idle`) and releases all scheduler leases/queues.
    pub fn stop_all(&self, thread_id: &str) -> ThreadChannelState {
        self.scheduler.stop_thread(thread_id);
        let bots = {
            let mut threads = self.threads.lock().expect("channel_router mutex poisoned");
            let rec = threads.entry(thread_id.to_owned()).or_default();
            rec.state = ThreadChannelState::Idle;
            rec.has_substantial_builder_diff = false;
            rec.reviewer_approved = false;
            rec.checks_passed = false;
            rec.review_rounds = 0;
            rec.review_id = None;
            rec.builder_reports.clear();
            rec.builder_starts.clear();
            for task in &mut rec.tasks {
                task.is_builder_root = false;
                task.paused = false;
            }
            for bot in rec.bots.values_mut() {
                bot.state = BotSessionState::Dormant;
                bot.status_label = status_label_for(BotSessionState::Dormant);
                bot.active_task_id = None;
                bot.queue_depth = 0;
                bot.owned_paths.clear();
                bot.active_tool_calls.clear();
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

    pub(super) fn ready_profile() -> ProjectCrewProfile {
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
                skill_profile: None,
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
                skill_profile: None,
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
                skill_profile: None,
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
        let cont_snap = sched.snapshot("th-2", "builder").unwrap();
        assert_eq!(cont_snap.state, BotSessionState::Queued);
        assert_eq!(cont_snap.queued_task_ids.first(), Some(&task_id));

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
            svc.report_builder_task("th-direct", &builder_task, "builder-child", None)
                .unwrap(),
            ThreadChannelState::Reviewing
        );

        // Designer (non-Reviewer role) CANNOT approve review!
        assert!(
            svc.record_review_verdict(
                "th-direct",
                &svc.review_scope("th-direct").unwrap().0,
                "designer",
                ReviewVerdict::Approve
            )
            .is_err()
        );

        // Bounded review rounds: 3 RequestChanges succeed, 4th is refused (escalate to human)
        for _ in 0..MAX_REVIEW_ROUNDS {
            assert_eq!(
                svc.record_review_verdict(
                    "th-direct",
                    &svc.review_scope("th-direct").unwrap().0,
                    "reviewer",
                    ReviewVerdict::RequestChanges
                )
                .unwrap(),
                ThreadChannelState::Dispatched
            );
            assert_eq!(
                svc.report_builder_task("th-direct", &builder_task, "builder-child", None)
                    .unwrap(),
                ThreadChannelState::Reviewing
            );
        }
        let err = svc
            .record_review_verdict(
                "th-direct",
                &svc.review_scope("th-direct").unwrap().0,
                "reviewer",
                ReviewVerdict::RequestChanges,
            )
            .unwrap_err();
        assert!(err.to_string().contains("bounded review limit"));

        // Approval alone cannot close the batch. Missing proof releases the slot
        // but leaves the independent gate closed to a false success.
        assert_eq!(
            svc.record_review_verdict(
                "th-direct",
                &svc.review_scope("th-direct").unwrap().0,
                "reviewer",
                ReviewVerdict::Approve
            )
            .unwrap(),
            ThreadChannelState::Verifying
        );
        let id = svc.review_scope("th-direct").unwrap().0;
        svc.settle_unverified("th-direct", &id);
        assert_eq!(svc.thread_bots("th-direct").state, ThreadChannelState::Idle);
        assert!(svc.close_substantial_work("th-direct").is_err());
        svc.post("th-direct", &post_req("@reviewer retry"), &profile, &global)
            .unwrap();
        assert_eq!(
            svc.thread_bots("th-direct").state,
            ThreadChannelState::Reviewing
        );
        assert!(
            svc.record_review_verdict("th-direct", "stale", "reviewer", ReviewVerdict::Approve)
                .is_err()
        );
    }

    #[test]
    fn goal_steps_never_open_an_ordinary_team_review_batch() {
        let scheduler = Arc::new(BotDrainScheduler::new());
        let svc = ThreadChannelService::new(scheduler.clone());
        let profile = ready_profile();
        let thread = "goal-review";
        for bot in &profile.roster[..2] {
            let (task, _, _) = svc
                .dispatch_bot_delegation_with_id(
                    new_id(),
                    thread,
                    &profile,
                    bot,
                    "goal step",
                    vec![],
                    0,
                    DelegationOrigin::ChiefOfStaff,
                    None,
                    true,
                    None,
                )
                .unwrap();
            scheduler.try_acquire(thread, &bot.id, 4).unwrap();
            scheduler.grant_execution(thread, &bot.id).unwrap();
            let snap = scheduler.complete_turn(thread, &bot.id).unwrap();
            svc.sync_bot_finished(thread, &bot.id, &snap, "Done".into(), None, None);
            assert_eq!(svc.thread_bots(thread).state, ThreadChannelState::Idle);
            assert!(
                svc.report_builder_task(thread, &task, "child", None)
                    .is_err()
            );
            assert!(svc.review_scope(thread).is_none());
        }
    }

    #[test]
    fn failed_last_parallel_builder_releases_the_batch_without_approving_survivors() {
        let scheduler = Arc::new(BotDrainScheduler::new());
        let svc = ThreadChannelService::new(scheduler.clone());
        let mut profile = ready_profile();
        let mut second = profile.roster[0].clone();
        second.id = "second".into();
        profile.roster.push(second.clone());
        let first = &profile.roster[0];
        let thread = "parallel-failure";
        let (a, _, _) = svc
            .dispatch_bot_delegation(thread, &profile, first, "a", vec![], 0)
            .unwrap();
        let (b, _, _) = svc
            .dispatch_bot_delegation(thread, &profile, &second, "b", vec![], 0)
            .unwrap();
        for (bot, id) in [(first, &a), (&second, &b)] {
            scheduler.try_acquire(thread, &bot.id, 4).unwrap();
            scheduler.grant_execution(thread, &bot.id).unwrap();
            let snap = scheduler.complete_turn(thread, &bot.id).unwrap();
            svc.sync_bot_finished(thread, &bot.id, &snap, "Ended".into(), None, None);
            if id == &a {
                svc.report_builder_task(thread, id, "first-child", None)
                    .unwrap();
                assert!(svc.review_scope(thread).is_none());
            } else {
                svc.mark_task_failed(thread, id);
            }
        }
        assert_eq!(svc.thread_bots(thread).state, ThreadChannelState::Idle);
        assert_eq!(svc.review_scope(thread).unwrap().1, vec!["first-child"]);
        assert!(svc.close_substantial_work(thread).is_err());
    }

    #[test]
    fn cancelled_review_and_tester_completion_never_supply_a_checks_result() {
        let scheduler = Arc::new(BotDrainScheduler::new());
        let svc = ThreadChannelService::new(scheduler.clone());
        let mut profile = ready_profile();
        let mut tester = profile.roster[1].clone();
        tester.id = "tester".into();
        tester.role = CrewBotRole::Tester;
        profile.roster.push(tester.clone());
        let builder = &profile.roster[0];
        let reviewer = &profile.roster[1];
        let thread = "review-cancellation";
        let dispatch = |bot: &CrewBotConfig| {
            let (task, _, _) = svc
                .dispatch_bot_delegation(thread, &profile, bot, "check", vec![], 0)
                .unwrap();
            scheduler.try_acquire(thread, &bot.id, 4).unwrap();
            scheduler.grant_execution(thread, &bot.id).unwrap();
            task
        };
        let complete = |bot: &CrewBotConfig| {
            let snap = scheduler.complete_turn(thread, &bot.id).unwrap();
            svc.sync_bot_finished(
                thread,
                &bot.id,
                &snap,
                "Done".into(),
                Some("checks failed".into()),
                None,
            );
        };
        let builder_task = dispatch(builder);
        complete(builder);
        svc.report_builder_task(thread, &builder_task, "child", None)
            .unwrap();
        let original = svc.review_scope(thread).unwrap().0;
        let reviewer_task = dispatch(reviewer);
        svc.pause_bot_task(
            thread,
            &reviewer.id,
            &reviewer_task,
            "Stopped".into(),
            None,
            None,
        )
        .unwrap();
        assert_eq!(svc.thread_bots(thread).state, ThreadChannelState::Idle);
        assert!(svc.close_substantial_work(thread).is_err());

        dispatch(reviewer);
        complete(reviewer);
        svc.record_review_verdict(thread, &original, &reviewer.id, ReviewVerdict::Approve)
            .unwrap();
        dispatch(&tester);
        complete(&tester);
        assert_eq!(svc.thread_bots(thread).state, ThreadChannelState::Verifying);
        assert!(svc.close_substantial_work(thread).is_err());

        let fix = dispatch(builder);
        complete(builder);
        svc.report_builder_task(thread, &fix, "child", None)
            .unwrap();
        let fresh = svc.review_scope(thread).unwrap().0;
        assert_ne!(original, fresh);
        svc.settle_unverified(thread, &original);
        assert_eq!(svc.thread_bots(thread).state, ThreadChannelState::Reviewing);
        assert!(
            svc.record_review_verdict(thread, &original, &reviewer.id, ReviewVerdict::Approve)
                .is_err()
        );
        assert!(svc.close_substantial_work(thread).is_err());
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
            None,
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
        svc.sync_bot_executing(
            "th-live",
            "reviewer",
            &exec,
            "child-rev",
            None,
            vec![],
            None,
        );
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
                task_id: builder_task.clone(),
                bot_id: "builder".to_owned(),
            }
        );
        let resume_snap = sched.snapshot("th-target", "builder").unwrap();
        assert_eq!(resume_snap.state, BotSessionState::Queued);
        assert_eq!(resume_snap.queued_task_ids.first(), Some(&builder_task));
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
    fn sync_bot_finished_and_stop_all_clear_owned_paths_tool_calls_and_task_id() {
        let sched = Arc::new(BotDrainScheduler::new());
        let svc = ThreadChannelService::new(sched.clone());
        let profile = ready_profile();
        let reviewer = &profile.roster[1];
        let builder = &profile.roster[0];

        svc.dispatch_bot_delegation(
            "th-clean",
            &profile,
            reviewer,
            "inspect",
            vec!["crates/a.rs".to_owned()],
            0,
        )
        .unwrap();
        let acq = sched.try_acquire("th-clean", "reviewer", 4).unwrap();
        svc.sync_bot_acquiring("th-clean", "reviewer", &acq);
        let exec = sched.grant_execution("th-clean", "reviewer").unwrap();
        svc.sync_bot_executing(
            "th-clean",
            "reviewer",
            &exec,
            "child-1",
            None,
            vec!["crates/a.rs".to_owned()],
            None,
        );
        for i in 0..5 {
            svc.record_bot_tool_start("th-clean", "reviewer", &format!("tc-{i}"), "read_file");
        }
        let done = sched.complete_turn("th-clean", "reviewer").unwrap();
        svc.sync_bot_finished(
            "th-clean",
            "reviewer",
            &done,
            "Done".to_owned(),
            Some("Clean".to_owned()),
            None,
        );
        let after = svc.thread_bots("th-clean");
        assert_eq!(after.state, ThreadChannelState::Idle);
        let rev = &after.bots[0];
        assert!(rev.owned_paths.is_empty(), "stale owned_paths must clear");
        assert!(
            rev.active_tool_calls.is_empty(),
            "stale active_tool_calls must clear on finish"
        );
        assert!(rev.active_task_id.is_none());

        // stop_all clears active_task_id, owned_paths, active_tool_calls, and review latches.
        svc.dispatch_bot_delegation(
            "th-clean",
            &profile,
            builder,
            "edit",
            vec!["crates/b.rs".to_owned()],
            0,
        )
        .unwrap();
        let acq = sched.try_acquire("th-clean", "builder", 4).unwrap();
        svc.sync_bot_acquiring("th-clean", "builder", &acq);
        let exec = sched.grant_execution("th-clean", "builder").unwrap();
        svc.sync_bot_executing(
            "th-clean",
            "builder",
            &exec,
            "child-2",
            Some("/wt/b".to_owned()),
            vec!["crates/b.rs".to_owned()],
            None,
        );
        svc.record_bot_tool_start("th-clean", "builder", "tc-edit", "edit_file");

        assert_eq!(svc.stop_all("th-clean"), ThreadChannelState::Idle);
        let stopped = svc.thread_bots("th-clean");
        assert_eq!(stopped.state, ThreadChannelState::Idle);
        for bot in &stopped.bots {
            assert_eq!(bot.state, BotSessionState::Dormant);
            assert!(bot.active_task_id.is_none(), "{bot:?}");
            assert!(bot.owned_paths.is_empty(), "{bot:?}");
            assert!(bot.active_tool_calls.is_empty(), "{bot:?}");
            assert_eq!(bot.queue_depth, 0);
        }
    }

    #[test]
    fn on_project_profile_ready_transitions_only_matching_setup_gate_threads() {
        let sched = Arc::new(BotDrainScheduler::new());
        let svc = ThreadChannelService::new(sched);
        let global = CrewGlobalSettings::default();
        let unconf_p1 = ProjectCrewProfile::unconfigured("proj-1");
        let unconf_p2 = ProjectCrewProfile::unconfigured("proj-2");

        svc.post("th-a", &post_req("hi"), &unconf_p1, &global)
            .unwrap();
        svc.post("th-b", &post_req("hi"), &unconf_p1, &global)
            .unwrap();
        let mut req_p2 = post_req("hi");
        req_p2.project_id = "proj-2".to_owned();
        svc.post("th-c", &req_p2, &unconf_p2, &global).unwrap();

        let transitioned = svc.on_project_profile_ready("proj-1");
        assert_eq!(transitioned.len(), 2);
        assert_eq!(svc.thread_bots("th-a").state, ThreadChannelState::Routing);
        assert_eq!(svc.thread_bots("th-b").state, ThreadChannelState::Routing);
        assert_eq!(svc.thread_bots("th-c").state, ThreadChannelState::SetupGate);
    }

    #[test]
    fn multi_word_mentions_and_reply_to_task_priority_route_deterministically() {
        let sched = Arc::new(BotDrainScheduler::new());
        let svc = ThreadChannelService::new(sched.clone());
        let mut profile = ready_profile();
        profile.roster.push(CrewBotConfig {
            id: "qa-lead".to_owned(),
            name: "QA Lead".to_owned(),
            role: CrewBotRole::Tester,
            face_shape: BotFaceShape::Circle,
            face_color: "#F59E0B".to_owned(),
            provider: "claude".to_owned(),
            model: "default".to_owned(),
            effort: BotEffort::Medium,
            worktree_isolated: false,
            enabled: true,
            skill_profile: None,
        });
        profile.roster.push(CrewBotConfig {
            id: "ui-bot".to_owned(),
            name: "UI Designer".to_owned(),
            role: CrewBotRole::Designer,
            face_shape: BotFaceShape::Circle,
            face_color: "#EC4899".to_owned(),
            provider: "claude".to_owned(),
            model: "default".to_owned(),
            effort: BotEffort::Medium,
            worktree_isolated: false,
            enabled: true,
            skill_profile: None,
        });
        let global = CrewGlobalSettings::default();

        // Full multi-word name, quoted name, compact name, and first-word match.
        for prompt in [
            "@QA Lead verify the login flow",
            "@\"QA Lead\" verify the login flow",
            "@QALead verify the login flow",
            "@QA verify the login flow",
        ] {
            let d = svc
                .post("th-mw", &post_req(prompt), &profile, &global)
                .unwrap();
            assert_eq!(d.llm_routing_calls, 0);
            assert_eq!(
                d.target,
                ThreadRouteTarget::DirectBot {
                    bot_id: "qa-lead".to_owned()
                },
                "failed for prompt: {prompt}"
            );
        }

        // File path & email must NOT trigger bot mentions.
        let file_ref = svc
            .post(
                "th-file",
                &post_req("Please read @README.md and email dev@qa.com"),
                &profile,
                &global,
            )
            .unwrap();
        assert_eq!(file_ref.target, ThreadRouteTarget::CoSDirect);

        // reply_to_task_id takes precedence over target_bot_id AND works alongside context blocks.
        let initial = svc
            .post(
                "th-reply",
                &post_req("@builder implement feature"),
                &profile,
                &global,
            )
            .unwrap();
        let task_id = initial.delegated_bots[0].active_task_id.clone().unwrap();
        let mut both = post_req("Context: file src/lib.rs\n\nAlso add unit tests");
        both.reply_to_task_id = Some(task_id.clone());
        both.target_bot_id = Some("builder".to_owned());
        let d_both = svc.post("th-reply", &both, &profile, &global).unwrap();
        assert_eq!(d_both.llm_routing_calls, 0);
        assert_eq!(
            d_both.target,
            ThreadRouteTarget::ReplyToTask {
                task_id: task_id.clone(),
                bot_id: "builder".to_owned(),
            }
        );

        // Stale reply_to_task_id with explicit target_bot_id falls through cleanly to DirectBot.
        let mut fallback = post_req("follow up after restart");
        fallback.reply_to_task_id = Some("task-old-pre-restart".to_owned());
        fallback.target_bot_id = Some("builder".to_owned());
        let d_fb = svc.post("th-reply", &fallback, &profile, &global).unwrap();
        assert_eq!(
            d_fb.target,
            ThreadRouteTarget::DirectBot {
                bot_id: "builder".to_owned()
            }
        );

        // Pausing a bot and sending a new non-continue @mention unblocks and queues immediately.
        sched.try_acquire("th-reply", "builder", 4).unwrap();
        sched.grant_execution("th-reply", "builder").unwrap();
        svc.pause_bot_task(
            "th-reply",
            "builder",
            &task_id,
            "Stopped".to_owned(),
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            sched.snapshot("th-reply", "builder").unwrap().state,
            BotSessionState::Paused
        );
        svc.post(
            "th-reply",
            &post_req("@builder switch to bugfix"),
            &profile,
            &global,
        )
        .unwrap();
        assert_eq!(
            sched.snapshot("th-reply", "builder").unwrap().state,
            BotSessionState::Queued
        );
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
            skill_profile: None,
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
            skill_profile: None,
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
                skill_profile: None,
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
            None,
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
