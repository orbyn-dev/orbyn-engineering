//! What the HTTP routes read and the answers they relay (docs/crew.md, "Autopilot"): views of the modes, trust, risk, the queues,
//! the watch, the digest, the ledger and the guards, built from what the core stores. Nothing here decides anything. A read builds
//! a contract type; an answer calls the function that already enforces the rules (`crew_answer_review`,
//! `set_crew_autopilot_mode`) after checking the shape of the request. With the Crew Preview flag off every function answers
//! "not found", as if there were no such thing.
//!
//! Nothing a view returns holds an answer key or a secret (H1, H2): each free-text field and each stored JSON value is
//! redacted and has the key's text withheld, and a value that still fails the scan is replaced.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use orbyn_contracts as wire;
use orbyn_contracts::{GateDecision, GateStage};
use serde_json::Value;

use super::gitops;
use super::queue::MergeTarget;
use super::review_queue::ReviewAnswer;
use super::risk::{
    HIGH_REVERT_PERMILLE, LARGE_FILES, LARGE_LINES, MIN_SAMPLE, Rate, Risk, WINDOW_DAYS,
};
use crate::app::Core;
use crate::crew::autopilot::ledger;
use crate::crew::autopilot::{
    IN_A_ROW, IN_A_RUN, Mode, ModeScope, PROMOTE_WINDOW_DAYS, RULES, event_record, review_window,
};
use crate::crew::background::parse_wire;
use crate::crew::needs_you::Scope;
use crate::crew::{key_needles, redact, withhold};
use crate::error::{CoreError, Result};
use crate::redaction::cut_safely;
use crate::store::{AutopilotEvent, EVENT_KINDS, MergeEntry, MergeRecord};

/// The most a page holds, and what it holds when the caller says nothing.
pub const PAGE_MAX: u32 = 200;
pub const PAGE_DEFAULT: u32 = 50;
/// How far into a list a caller may page.
pub const OFFSET_MAX: u32 = 100_000;
/// The longest comment on a merge, in characters.
pub const COMMENT_MAX: usize = 2000;
/// The longest reason on a revert, in characters.
pub const REVERT_REASON_MAX: usize = 2000;
/// The widest window of the digest, in hours.
pub const DIGEST_HOURS_MAX: u32 = 720;
const MODES_MAX: u32 = 500;
const ROWS_MAX: usize = 100;
const RECENT: u32 = 20;
/// The most a failed check's command and output keep on the read.
const FAILING_COMMAND_MAX: usize = 300;
const FAILING_OUTPUT_MAX: usize = 600;
/// How many queued candidates one queue read dry-runs. Each is one `git merge-tree`, so the bound keeps a page cheap and a
/// very long queue from turning a read into a many-second call.
const FORECAST_MAX: u32 = 8;
const ACTIVE_MAX: u32 = 1000;
const LATER_MAX: usize = 50;
const ACTIVE: [&str; 4] = ["queued", "blocked", "waiting", "merging"];

/// One page of a list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Page {
    pub limit: u32,
    pub offset: u32,
}

impl Page {
    /// A limit of 1 to 200 (50 when absent) and an offset up to 100 000; anything else is refused.
    pub fn new(limit: Option<u32>, offset: Option<u32>) -> Result<Self> {
        let limit = limit.unwrap_or(PAGE_DEFAULT);
        let offset = offset.unwrap_or(0);
        if !(1..=PAGE_MAX).contains(&limit) {
            return Err(CoreError::Invalid(format!("limit is 1 to {PAGE_MAX} rows")));
        }
        if offset > OFFSET_MAX {
            return Err(CoreError::Invalid("offset is too far".into()));
        }
        Ok(Self { limit, offset })
    }

    pub(crate) fn next(self, total: usize) -> Option<u32> {
        let next = u64::from(self.offset) + u64::from(self.limit);
        u32::try_from(next)
            .ok()
            .filter(|n| usize::try_from(*n).is_ok_and(|n| n < total))
    }
}

/// An id as the routes take it: plain characters and a sane length, never a path.
pub fn valid_id(id: &str) -> Result<()> {
    let fine = !id.is_empty()
        && id.len() <= 96
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, ':' | '_' | '-' | '.'))
        && !id.starts_with('.');
    if fine {
        Ok(())
    } else {
        Err(CoreError::Invalid("that id is not valid".into()))
    }
}

/// A commit as a client names it: the whole object id, 40 or 64 hex digits, never a prefix.
fn valid_commit(commit: &str) -> Result<()> {
    if matches!(commit.len(), 40 | 64) && commit.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(CoreError::Invalid("that commit is not valid".into()))
    }
}

fn mode_wire(mode: Mode) -> wire::AutopilotMode {
    match mode {
        Mode::Off => wire::AutopilotMode::Off,
        Mode::On => wire::AutopilotMode::On,
        Mode::Full => wire::AutopilotMode::Full,
    }
}

fn mode_core(mode: wire::AutopilotMode) -> Mode {
    match mode {
        wire::AutopilotMode::Off => Mode::Off,
        wire::AutopilotMode::On => Mode::On,
        wire::AutopilotMode::Full => Mode::Full,
    }
}

fn risk_wire(text: &str) -> wire::AutopilotRisk {
    match Risk::parse(text).unwrap_or(Risk::High) {
        Risk::Low => wire::AutopilotRisk::Low,
        Risk::Medium => wire::AutopilotRisk::Medium,
        Risk::High => wire::AutopilotRisk::High,
    }
}

fn permille(num: u32, den: u32) -> u32 {
    if den == 0 {
        0
    } else {
        u32::try_from(u64::from(num) * 1000 / u64::from(den)).unwrap_or(u32::MAX)
    }
}

fn rate_wire(rate: Rate) -> wire::AutopilotRate {
    wire::AutopilotRate {
        merges: rate.merges,
        reverts: rate.reverts,
        revert_permille: permille(rate.reverts, rate.merges),
        counts: rate.merges >= MIN_SAMPLE,
    }
}

#[derive(Clone, Copy, Default)]
struct RateAcc {
    merges: u32,
    reverts: u32,
    reworked: u32,
}

impl RateAcc {
    fn bump(&mut self, reverted: u32, reworked: u32) {
        self.merges += 1;
        self.reverts += reverted;
        self.reworked += reworked;
    }

    fn row(self, name: &str) -> wire::AutopilotRateRow {
        wire::AutopilotRateRow {
            name: redact(name),
            rate: rate_wire(Rate {
                merges: self.merges,
                reverts: self.reverts,
            }),
            reworked: self.reworked,
            rework_permille: permille(self.reworked, self.merges),
        }
    }
}

#[derive(Clone, Default)]
struct ReviewerPrecisionAcc {
    lane: String,
    engine: String,
    confirmed: u32,
    unconfirmed: u32,
}

#[derive(Clone, Default)]
struct SideAcc {
    merges: u32,
    reverts: u32,
    reworked: u32,
    cycles: Vec<i64>,
    tokens: Vec<u64>,
}

impl SideAcc {
    fn push(&mut self, reverted: bool, reworked: bool, cycle: Option<i64>, tokens: Option<u64>) {
        self.merges += 1;
        self.reverts += u32::from(reverted);
        self.reworked += u32::from(reworked);
        if let Some(c) = cycle.filter(|c| *c >= 0) {
            self.cycles.push(c);
        }
        if let Some(t) = tokens {
            self.tokens.push(t);
        }
    }

    fn summary(&self) -> wire::AutopilotSideSummary {
        let median_cycle_secs = if self.cycles.is_empty() {
            None
        } else {
            let mut sorted = self.cycles.clone();
            sorted.sort_unstable();
            let mid = sorted.len() / 2;
            Some(if sorted.len().is_multiple_of(2) {
                let (a, b) = (sorted[mid - 1], sorted[mid]);
                a + (b - a) / 2
            } else {
                sorted[mid]
            })
        };
        let median_tokens = if self.tokens.is_empty() {
            None
        } else {
            let mut sorted = self.tokens.clone();
            sorted.sort_unstable();
            let mid = sorted.len() / 2;
            Some(if sorted.len().is_multiple_of(2) {
                let (a, b) = (sorted[mid - 1], sorted[mid]);
                a + (b - a) / 2
            } else {
                sorted[mid]
            })
        };
        wire::AutopilotSideSummary {
            merges: self.merges,
            reverts: self.reverts,
            reworked: self.reworked,
            median_cycle_secs,
            median_tokens,
            counts: self.merges >= MIN_SAMPLE,
        }
    }
}

fn merge_tokens(proof: &Value) -> Option<u64> {
    let cost = proof.get("cost")?.as_object()?;
    let tokens_in = cost.get("tokens_in").and_then(Value::as_u64);
    let tokens_out = cost.get("tokens_out").and_then(Value::as_u64);
    if tokens_in.is_some() || tokens_out.is_some() {
        Some(
            tokens_in
                .unwrap_or(0)
                .saturating_add(tokens_out.unwrap_or(0)),
        )
    } else {
        None
    }
}

fn compact_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        let tenths = tokens / 100_000;
        format!("{}.{}M tokens", tenths / 10, tenths % 10)
    } else if tokens >= 1_000 {
        format!("{}k tokens", tokens / 1_000)
    } else {
        format!("{tokens} tokens")
    }
}

fn comparison_summary(
    crew: &wire::AutopilotSideSummary,
    solo: &wire::AutopilotSideSummary,
) -> String {
    if solo.merges < MIN_SAMPLE {
        return "Not enough solo runs to say".to_owned();
    }
    if crew.merges < MIN_SAMPLE {
        return "Not enough crew merges to say".to_owned();
    }
    let crew_rev = permille(crew.reverts, crew.merges);
    let solo_rev = permille(solo.reverts, solo.merges);
    let mut parts = vec![if crew_rev < solo_rev {
        "fewer reverts".to_owned()
    } else if crew_rev > solo_rev {
        "more reverts".to_owned()
    } else {
        "same revert rate".to_owned()
    }];
    let crew_rew = permille(crew.reworked, crew.merges);
    let solo_rew = permille(solo.reworked, solo.merges);
    if crew_rew < solo_rew {
        parts.push("less rework".to_owned());
    } else if crew_rew > solo_rew {
        parts.push("more rework".to_owned());
    }
    if let (Some(c), Some(s)) = (crew.median_cycle_secs, solo.median_cycle_secs) {
        let diff_min = (s - c) / 60;
        if diff_min > 0 {
            parts.push(format!("{diff_min} min faster"));
        } else if diff_min < 0 {
            parts.push(format!("{} min slower", -diff_min));
        }
    }
    if let (Some(c), Some(s)) = (crew.median_tokens, solo.median_tokens) {
        if c > s {
            parts.push(format!("{} more", compact_tokens(c - s)));
        } else if s > c {
            parts.push(format!("{} less", compact_tokens(s - c)));
        }
    }
    format!("Crew: {}", parts.join(", "))
}

fn cap<T>(mut rows: Vec<T>, max: usize) -> (Vec<T>, bool) {
    let over = rows.len() > max;
    rows.truncate(max);
    (rows, over)
}

fn slice<T: Clone>(rows: &[T], page: Page) -> Vec<T> {
    rows.iter()
        .skip(page.offset as usize)
        .take(page.limit as usize)
        .cloned()
        .collect()
}

fn to_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

#[derive(Default)]
struct ActivePromotions {
    banners: Vec<wire::AutopilotPromotedArea>,
    keys: BTreeSet<(String, String)>,
}

/// Cleans text and stored JSON for one task: redacted, the task's key withheld, and scanned.
///
/// The person's own patterns (Settings › Secrets) mask what is shown, here and nowhere else: the stored rows are never
/// rewritten, and Crew's own rule does not read them.
struct Scrub {
    needles: Vec<String>,
    person: Arc<crate::redaction::Redactor>,
}

impl Scrub {
    fn text(&self, text: &str) -> String {
        ledger::shown_masked(text, &self.needles, &self.person)
    }

    fn texts(&self, items: &[String]) -> Vec<String> {
        items.iter().map(|t| self.text(t)).collect()
    }

    /// The row as shown: its JSON keys are masked too, because a value can sit in a key.
    fn json(&self, value: &Value) -> Value {
        self.mask_keys(ledger::safe_masked(value, &self.needles, &self.person))
    }

    /// The row's fields: values masked, keys readable, so the row can read its own fields.
    fn fields(&self, value: &Value) -> Value {
        ledger::safe_masked(value, &self.needles, &self.person)
    }

    /// The row's keys as shown, its values as they are (already masked by `fields`). Two keys
    /// can hide down to the same label (two Stripe keys are both `[hidden: API key]`); a map
    /// holds one value per key, so the repeats get a suffix instead of one value disappearing.
    fn mask_keys(&self, value: Value) -> Value {
        match value {
            Value::Array(items) => {
                Value::Array(items.into_iter().map(|v| self.mask_keys(v)).collect())
            }
            Value::Object(map) => {
                let mut shown = serde_json::Map::with_capacity(map.len());
                for (key, value) in map {
                    let label = self.person.labelled(&key);
                    let mut unique = label.clone();
                    let mut suffix = 2;
                    while shown.contains_key(&unique) {
                        unique = format!("{label} ({suffix})");
                        suffix += 1;
                    }
                    shown.insert(unique, self.mask_keys(value));
                }
                Value::Object(shown)
            }
            other => other,
        }
    }
}

/// The scrubs of the tasks one call touches, read once each.
struct Scrubs<'a> {
    core: &'a Core,
    person: Arc<crate::redaction::Redactor>,
    seen: HashMap<String, Arc<Scrub>>,
}

impl<'a> Scrubs<'a> {
    /// Fails when the redaction settings cannot be read: the rows are not shown rather than shown
    /// without the patterns the person asked to hide.
    fn new(core: &'a Core) -> Result<Self> {
        Ok(Self {
            core,
            person: core.display_redactor()?,
            seen: HashMap::new(),
        })
    }

    /// For text that is stored, not shown: the person's patterns do not apply, and the settings need not read.
    fn for_storing(core: &'a Core) -> Self {
        Self {
            core,
            person: Arc::default(),
            seen: HashMap::new(),
        }
    }

    fn display(&self) -> Scrub {
        Scrub {
            needles: Vec::new(),
            person: Arc::clone(&self.person),
        }
    }

    fn of(&mut self, task_id: &str) -> Arc<Scrub> {
        let core = self.core;
        let person = Arc::clone(&self.person);
        Arc::clone(self.seen.entry(task_id.to_owned()).or_insert_with(|| {
            let needles = core
                .store
                .crew_answer_key(task_id)
                .ok()
                .flatten()
                .map(|key| key_needles(&key))
                .unwrap_or_default();
            Arc::new(Scrub { needles, person })
        }))
    }
}

fn str_of(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn answer_of(value: &Value) -> Option<wire::AutopilotAnswer> {
    Some(wire::AutopilotAnswer {
        approve: value.get("approve")?.as_bool()?,
        reason: str_of(value, "reason").unwrap_or_default(),
    })
}

/// The failing check a `main_broken` row observed, cut to what a row shows. The body is already masked.
fn failing_check_of(body: &Value) -> Option<wire::AutopilotFailingCheck> {
    let check = body.get("failing_check")?;
    Some(wire::AutopilotFailingCheck {
        command: cut_safely(check.get("command")?.as_str()?, FAILING_COMMAND_MAX),
        exit_code: check
            .get("exit_code")
            .and_then(Value::as_i64)
            .and_then(|code| i32::try_from(code).ok()),
        output: cut_safely(
            check
                .get("output")
                .and_then(Value::as_str)
                .unwrap_or_default(),
            FAILING_OUTPUT_MAX,
        ),
    })
}

/// The run that made a `main_broken` row certain, when the watch recorded one. The body is core-owned text.
fn certain_run_of(body: &Value) -> Option<wire::AutopilotCertainRun> {
    let certain = body.get("certain_run")?;
    Some(wire::AutopilotCertainRun {
        run: certain.get("run")?.as_u64()?,
        reason: certain.get("reason")?.as_str()?.to_owned(),
    })
}

fn log_row(event: &AutopilotEvent, scrub: &Scrub) -> wire::AutopilotLogRow {
    // The row reads its fields from the values-masked body; only what is shown gets its keys masked.
    let hidden_count = {
        let count = crate::redaction::count_hidden_in_value(&event.body, &scrub.person);
        (count > 0).then_some(count)
    };
    let body = scrub.fields(&event.body);
    let action = body.get("action").cloned().unwrap_or(Value::Null);
    let second = body.get("second").and_then(|s| {
        let answer = answer_of(s.get("answer")?)?;
        Some(wire::AutopilotSecondKey {
            engine: str_of(s, "engine")?,
            approve: answer.approve,
            reason: answer.reason,
        })
    });
    wire::AutopilotLogRow {
        id: event.id,
        task_id: event.task_id.clone(),
        crew_id: event.crew_id.clone(),
        kind: event.kind.clone(),
        at: event.at.clone(),
        decided_by: str_of(&body, "decided_by"),
        actor: str_of(&body, "actor"),
        tier: str_of(&body, "tier"),
        rule: str_of(&body, "rule"),
        mode: str_of(&body, "mode"),
        title: str_of(&body, "title"),
        asker_engine: str_of(&action, "asker_engine"),
        asker_model: str_of(&action, "asker_model"),
        action_kind: str_of(&action, "kind"),
        target: str_of(&action, "target"),
        paths: action
            .get("paths")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|p| p.as_str().map(str::to_owned))
            .take(20)
            .collect(),
        lead: body.get("lead").and_then(answer_of),
        second,
        needs_second_engine: body["needs_second_engine"].as_bool() == Some(true),
        failing_check: failing_check_of(&body),
        hidden_count,
        body: scrub.mask_keys(body),
    }
}

/// How an answer to a merge in the Review queue is shaped. The core's own rules decide the rest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answering {
    LooksGood,
    Comment,
    Revert,
}

impl Core {
    /// With the Crew Preview flag off, nothing here exists.
    pub(in crate::crew) fn crew_preview_only(&self) -> Result<()> {
        if self.config.crew_preview {
            Ok(())
        } else {
            Err(CoreError::NotFound("route".into()))
        }
    }

    /// The Preview flag as a route reads it: on, or not found.
    pub fn crew_preview_state(&self) -> Result<wire::CrewPreviewState> {
        self.crew_preview_only()?;
        Ok(wire::CrewPreviewState { enabled: true })
    }

    fn saved_default(&self) -> Option<Mode> {
        self.store
            .crew_autopilot_mode_of("default")
            .ok()
            .flatten()
            .and_then(|text| Mode::parse(&text))
    }

    /// The modes the person has saved.
    pub fn autopilot_modes(&self) -> Result<wire::AutopilotModes> {
        self.crew_preview_only()?;
        let (rows, truncated) = cap(
            self.store.crew_autopilot_modes_all(MODES_MAX + 1)?,
            MODES_MAX as usize,
        );
        let entries = rows
            .into_iter()
            .filter_map(|(scope, mode, updated_at)| {
                let mode = mode_wire(Mode::parse(&mode)?);
                // A background crew's mode is always off (the code's rule), so a stored row for it is not a setting to show.
                if scope
                    .strip_prefix("crew:")
                    .is_some_and(|id| self.crew_background_lead(id))
                {
                    return None;
                }
                let (scope, id) = match scope.split_once(':') {
                    Some(("repo", id)) => (wire::AutopilotScopeKind::Repo, Some(id.to_owned())),
                    Some(("crew", id)) => (wire::AutopilotScopeKind::Crew, Some(id.to_owned())),
                    None if scope == "default" => (wire::AutopilotScopeKind::Default, None),
                    _ => return None,
                };
                Some(wire::AutopilotModeEntry {
                    scope,
                    id,
                    mode,
                    updated_at,
                })
            })
            .collect();
        Ok(wire::AutopilotModes {
            confirmed: self.saved_default().is_some(),
            effective_default: mode_wire(self.saved_default().unwrap_or_default()),
            entries,
            truncated,
        })
    }

    /// A crew whose Autopilot mode a person may set: it is a crew with a task, and not a background one. Execution profiles apply to a
    /// crew through the same check.
    pub(crate) fn crew_mode_target(&self, id: &str) -> Result<()> {
        self.crew_preview_only()?;
        valid_id(id)?;
        if self.store.crew_tasks_in_crew(id)?.is_empty() {
            return Err(CoreError::NotFound("crew".into()));
        }
        if self.crew_background_lead(id) {
            return Err(CoreError::PolicyDenied(
                "A background crew's merges always wait for a person; its mode cannot be changed."
                    .into(),
            ));
        }
        Ok(())
    }

    /// Saves the person's mode for a scope, through the one setter the core has. A repository must be a project and a crew must
    /// have a task, so a mode cannot be saved for a name that is nothing.
    pub fn autopilot_set_mode(&self, change: &wire::AutopilotModeChange) -> Result<()> {
        self.crew_preview_only()?;
        let scope = match (change.scope, change.id.as_deref()) {
            (wire::AutopilotScopeKind::Default, None) => ModeScope::Default,
            (wire::AutopilotScopeKind::Default, Some(_)) => {
                return Err(CoreError::Invalid("the default mode has no id".into()));
            }
            (wire::AutopilotScopeKind::Repo, Some(id)) => {
                valid_id(id)?;
                self.store.project(id)?;
                ModeScope::Repo(id.to_owned())
            }
            (wire::AutopilotScopeKind::Crew, Some(id)) => {
                self.crew_mode_target(id)?;
                ModeScope::Crew(id.to_owned())
            }
            _ => return Err(CoreError::Invalid("name the repository or crew".into())),
        };
        self.set_crew_autopilot_mode(&scope, mode_core(change.mode))
    }

    /// The person keeps the default as it is: it is saved, so the first-run banner is done. It changes no mode.
    pub fn autopilot_confirm(&self) -> Result<()> {
        self.crew_preview_only()?;
        let mode = self.saved_default().unwrap_or_default();
        self.set_crew_autopilot_mode(&ModeScope::Default, mode)
    }

    /// Revert and rework rates by area and engine over the window the risk score reads, the reviewer numbers (slice 4g)
    /// and per-finding precision, and the crew-versus-solo baseline from recorded local non-crew merges (issue #2744).
    /// With `project` only that repository's merges are counted; with none, every repository on this device is.
    pub fn autopilot_trust(&self, now: i64, project: Option<&str>) -> Result<wire::AutopilotTrust> {
        self.crew_preview_only()?;
        let merges = match project {
            Some(id) => {
                valid_id(id)?;
                self.store.project(id)?;
                self.store.crew_merges_of_project(id)?
            }
            None => self.store.crew_all_merges()?,
        };
        let since = now - WINDOW_DAYS * 86_400;
        let window_merges: Vec<&MergeRecord> =
            merges.iter().filter(|m| m.merged_unix >= since).collect();
        let reworked_escapes = self
            .store
            .crew_reworked_escape_tasks_since(project, since)?;
        let task_ids: Vec<String> = window_merges.iter().map(|m| m.task_id.clone()).collect();
        let created_at = self.store.crew_task_created_at(&task_ids)?;

        let mut total = RateAcc::default();
        let mut areas: BTreeMap<String, RateAcc> = BTreeMap::new();
        let mut engines: BTreeMap<String, RateAcc> = BTreeMap::new();
        let mut reviewers: BTreeMap<String, RateAcc> = BTreeMap::new();
        let mut precision: BTreeMap<(String, String), ReviewerPrecisionAcc> = BTreeMap::new();
        let mut crew_all = SideAcc::default();
        let mut crew_by_area: BTreeMap<String, SideAcc> = BTreeMap::new();
        let mut any_empty_area = false;

        for merge in window_merges {
            let is_reverted = merge.review_state == "reverted";
            let is_reworked = merge.review_state == "commented"
                || merge
                    .comment
                    .as_deref()
                    .is_some_and(|c| !c.trim().is_empty())
                || reworked_escapes.contains(&merge.task_id);
            let reverted = u32::from(is_reverted);
            let reworked = u32::from(is_reworked);

            total.bump(reverted, reworked);
            for area in &merge.areas {
                areas
                    .entry(area.clone())
                    .or_default()
                    .bump(reverted, reworked);
            }
            engines
                .entry(merge.engine.clone())
                .or_default()
                .bump(reverted, reworked);

            let cycle = created_at
                .get(&merge.task_id)
                .and_then(|at| crate::util::parse_time(at))
                .map(|c| merge.merged_unix - c)
                .filter(|s| *s >= 0);
            let tokens = merge_tokens(&merge.proof);
            crew_all.push(is_reverted, is_reworked, cycle, tokens);
            if merge.areas.is_empty() {
                any_empty_area = true;
            }
            for area in &merge.areas {
                crew_by_area.entry(area.clone()).or_default().push(
                    is_reverted,
                    is_reworked,
                    cycle,
                    tokens,
                );
            }

            // A reviewer is the engine of a review lane, as `record_merge` wrote the proof. A lane that checks one finding is not
            // review work, and an engine on two lanes of one merge is one reviewer of that merge, counted once.
            let mut read: Vec<&str> = Vec::new();
            let mut proof_engines: BTreeMap<String, String> = BTreeMap::new();
            for lane in merge.proof["reviewers"].as_array().into_iter().flatten() {
                if lane["role"].as_str() != Some("review") {
                    continue;
                }
                let Some(engine) = lane["engine"].as_str().filter(|e| !e.is_empty()) else {
                    continue;
                };
                if let Some(lane_name) = lane["lane"].as_str().filter(|l| !l.is_empty()) {
                    proof_engines
                        .entry(lane_name.to_owned())
                        .or_insert_with(|| engine.to_owned());
                }
                if read.contains(&engine) {
                    continue;
                }
                read.push(engine);
                reviewers
                    .entry(engine.to_owned())
                    .or_default()
                    .bump(reverted, reworked);
            }

            let findings = self.store.crew_findings_of(&merge.task_id)?;
            if findings.is_empty() {
                continue;
            }
            let gates = self.store.crew_gates(&merge.task_id)?;
            let mut finding_decisions: BTreeMap<String, GateDecision> = BTreeMap::new();
            for gate in gates {
                if gate.stage == GateStage::FindingCheck {
                    finding_decisions.insert(gate.subject.as_str().to_owned(), gate.decision);
                }
            }
            if finding_decisions.is_empty() {
                continue;
            }
            let reviews = self.store.crew_reviews_of(&merge.task_id)?;
            let mut second_runs: BTreeSet<String> = BTreeSet::new();
            let mut review_run_meta: BTreeMap<String, (String, String)> = BTreeMap::new();
            for review in reviews {
                if review.role == "finding_check" {
                    second_runs.insert(review.task_id);
                    continue;
                }
                let engine = self
                    .store
                    .crew_route_decisions(&review.task_id)
                    .ok()
                    .and_then(|d| d.last().map(|r| r.engine.as_str().to_owned()))
                    .or_else(|| proof_engines.get(&review.lane).cloned())
                    .unwrap_or_else(|| "unknown".to_owned());
                review_run_meta.insert(review.task_id, (review.lane, engine));
            }
            for stored in findings {
                if second_runs.contains(&stored.task_id) {
                    continue;
                }
                let Some(decision) = finding_decisions.get(stored.finding.id.as_str()) else {
                    continue;
                };
                let confirmed = match *decision {
                    GateDecision::Confirmed => true,
                    GateDecision::Unconfirmed => false,
                    GateDecision::Pass | GateDecision::Fail => continue,
                };
                let (lane, engine) = review_run_meta
                    .get(&stored.task_id)
                    .cloned()
                    .unwrap_or_else(|| {
                        let eng = proof_engines
                            .get(&stored.lane)
                            .cloned()
                            .unwrap_or_else(|| "unknown".to_owned());
                        (stored.lane.clone(), eng)
                    });
                let acc = precision
                    .entry((lane.clone(), engine.clone()))
                    .or_insert_with(|| ReviewerPrecisionAcc {
                        lane,
                        engine,
                        confirmed: 0,
                        unconfirmed: 0,
                    });
                if confirmed {
                    acc.confirmed += 1;
                } else {
                    acc.unconfirmed += 1;
                }
            }
        }

        let rows = |map: BTreeMap<String, RateAcc>| {
            let mut rows: Vec<wire::AutopilotRateRow> =
                map.into_iter().map(|(name, acc)| acc.row(&name)).collect();
            rows.sort_by(|a, b| b.rate.merges.cmp(&a.rate.merges).then(a.name.cmp(&b.name)));
            cap(rows, ROWS_MAX)
        };
        let (areas, more_areas) = rows(areas);
        let (engines, more_engines) = rows(engines);
        let (reviewers, more_reviewers) = rows(reviewers);

        let mut precision_rows: Vec<wire::AutopilotReviewerPrecision> = precision
            .into_values()
            .map(|acc| {
                let findings = acc.confirmed + acc.unconfirmed;
                let lane = redact(&acc.lane);
                let engine = redact(&acc.engine);
                wire::AutopilotReviewerPrecision {
                    name: format!("{lane} · {engine}"),
                    lane,
                    engine,
                    findings,
                    confirmed: acc.confirmed,
                    unconfirmed: acc.unconfirmed,
                    precision_permille: permille(acc.confirmed, findings),
                    counts: findings >= MIN_SAMPLE,
                }
            })
            .collect();
        precision_rows.sort_by(|a, b| b.findings.cmp(&a.findings).then(a.name.cmp(&b.name)));
        let (reviewer_precision, more_precision) = cap(precision_rows, ROWS_MAX);

        let solo_merges = match project {
            Some(id) => self.store.solo_merges_of_project_since(id, since)?,
            None => self.store.solo_merges_since(since)?,
        };
        let mut solo_all = SideAcc::default();
        let mut solo_by_area: BTreeMap<String, SideAcc> = BTreeMap::new();
        for solo in &solo_merges {
            solo_all.push(
                solo.reverted,
                solo.reworked,
                solo.duration_secs,
                solo.tokens,
            );
            if solo.areas.is_empty() {
                any_empty_area = true;
            }
            for area in &solo.areas {
                solo_by_area.entry(area.clone()).or_default().push(
                    solo.reverted,
                    solo.reworked,
                    solo.duration_secs,
                    solo.tokens,
                );
            }
        }
        let recorded_merges = to_u32(solo_merges.len());
        let solo_ready = recorded_merges >= MIN_SAMPLE;
        let mut more_solo = false;
        let solo_rows = if solo_ready {
            let all_areas: BTreeSet<String> = crew_by_area
                .keys()
                .chain(solo_by_area.keys())
                .cloned()
                .collect();
            let mut area_rows: Vec<wire::AutopilotCrewVsSoloRow> = all_areas
                .into_iter()
                .map(|area| {
                    let crew_summary = crew_by_area
                        .get(&area)
                        .map(SideAcc::summary)
                        .unwrap_or_else(|| SideAcc::default().summary());
                    let solo_summary = solo_by_area
                        .get(&area)
                        .map(SideAcc::summary)
                        .unwrap_or_else(|| SideAcc::default().summary());
                    let summary = comparison_summary(&crew_summary, &solo_summary);
                    wire::AutopilotCrewVsSoloRow {
                        task_class: redact(&area),
                        crew: crew_summary,
                        solo: solo_summary,
                        summary,
                    }
                })
                .collect();
            area_rows.sort_by(|a, b| {
                b.crew
                    .merges
                    .saturating_add(b.solo.merges)
                    .cmp(&a.crew.merges.saturating_add(a.solo.merges))
                    .then(a.task_class.cmp(&b.task_class))
            });
            if area_rows.is_empty() || area_rows.len() > 1 || any_empty_area {
                let crew_summary = crew_all.summary();
                let solo_summary = solo_all.summary();
                let summary = comparison_summary(&crew_summary, &solo_summary);
                let mut combined = Vec::with_capacity(area_rows.len() + 1);
                combined.push(wire::AutopilotCrewVsSoloRow {
                    task_class: "All changes".to_owned(),
                    crew: crew_summary,
                    solo: solo_summary,
                    summary,
                });
                combined.extend(area_rows);
                area_rows = combined;
            }
            let (capped, over) = cap(area_rows, ROWS_MAX);
            more_solo = over;
            capped
        } else {
            Vec::new()
        };

        let solo_baseline = Some(wire::AutopilotSoloBaseline {
            recorded_merges,
            min_sample: MIN_SAMPLE,
            ready: solo_ready,
            solo_total: solo_all.summary(),
            rows: solo_rows,
        });

        Ok(wire::AutopilotTrust {
            window_days: u32::try_from(WINDOW_DAYS).unwrap_or(60),
            min_sample: MIN_SAMPLE,
            high_revert_permille: HIGH_REVERT_PERMILLE,
            total: rate_wire(Rate {
                merges: total.merges,
                reverts: total.reverts,
            }),
            areas,
            engines,
            reviewers,
            reviewer_precision,
            solo_baseline,
            autonomy_by_area: true,
            truncated: more_areas || more_engines || more_reviewers || more_precision || more_solo,
        })
    }

    /// Why a task's merge has its risk. Reads the queue row, else the merge that reached the branch.
    pub fn autopilot_risk(&self, task_id: &str) -> Result<wire::AutopilotRiskReport> {
        self.autopilot_risk_at(task_id, crate::util::unix_now())
    }

    /// [`Self::autopilot_risk`] with the clock the area records are counted against.
    pub fn autopilot_risk_at(&self, task_id: &str, now: i64) -> Result<wire::AutopilotRiskReport> {
        self.crew_preview_only()?;
        valid_id(task_id)?;
        let mut scrubs = Scrubs::new(self)?;
        let scrub = scrubs.of(task_id);
        let not_measured = vec!["test coverage of the touched code".to_owned()];
        if let Some(entry) = self.store.merge_entry(task_id)? {
            let ceiling = Mode::parse(&entry.mode).unwrap_or_default();
            let area_modes = self
                .area_modes_of(task_id, &entry.areas, ceiling, now)
                .iter()
                .map(|l| wire::AutopilotAreaMode {
                    area: scrub.text(&l.area),
                    mode: mode_wire(l.mode),
                    line: scrub.text(&l.line),
                })
                .collect();
            return Ok(wire::AutopilotRiskReport {
                task_id: entry.task_id.clone(),
                state: entry.state.clone(),
                risk: risk_wire(&entry.risk),
                reasons: scrub.texts(&strings(&entry.reasons)),
                samples: scrub.texts(&entry.samples),
                areas: scrub.texts(&entry.areas),
                engine: scrub.text(&entry.engine),
                files: entry.files,
                lines: entry.lines,
                mode: entry.mode.clone(),
                note: entry.note.as_deref().map(|n| scrub.text(n)),
                not_measured,
                area_modes,
            });
        }
        let record = self
            .store
            .crew_merge(task_id)?
            .ok_or_else(|| CoreError::NotFound("merge".into()))?;
        let ceiling = Mode::parse(&record.mode).unwrap_or_default();
        let area_modes = self
            .area_modes_of(task_id, &record.areas, ceiling, now)
            .iter()
            .map(|l| wire::AutopilotAreaMode {
                area: scrub.text(&l.area),
                mode: mode_wire(l.mode),
                line: scrub.text(&l.line),
            })
            .collect();
        Ok(wire::AutopilotRiskReport {
            task_id: record.task_id.clone(),
            state: "merged".to_owned(),
            risk: risk_wire(&record.risk),
            reasons: scrub.texts(&strings(&record.reasons)),
            samples: scrub.texts(&strings(&record.proof["risk_samples"])),
            areas: scrub.texts(&record.areas),
            engine: scrub.text(&record.engine),
            files: record.files,
            lines: record.lines,
            mode: record.mode.clone(),
            note: None,
            not_measured,
            area_modes,
        })
    }

    /// The after-merge Review queue and the background runs waiting with it: the merges most urgent first, one page, and
    /// every background run that stopped without a merge, oldest first.
    pub fn autopilot_review_queue(
        &self,
        now: i64,
        page: Page,
    ) -> Result<wire::AutopilotReviewQueue> {
        self.crew_preview_only()?;
        let all = self.crew_review_queue(now)?;
        let mut scrubs = Scrubs::new(self)?;
        let promotions = self.active_promoted_areas(now, &scrubs.display());
        let mut areas = crate::crew::autopilot::AreaCache::new();
        let total = all.merges.len();
        let background_total = all.background.len();
        // One window for both lists: the page continues while either one has more.
        let next_offset = page.next(total.max(background_total));
        // The person's own patterns mask the crew's name and the run's reason, as they mask every other field here.
        let background_runs = slice(&all.background, page)
            .into_iter()
            .map(|item| {
                let scrub = scrubs.of(&item.run_id);
                Ok(wire::AutopilotBackgroundReviewItem {
                    run_id: item.run_id,
                    crew_id: item.crew_id,
                    project_id: item.project_id,
                    crew_name: scrub.text(&item.crew_name),
                    template: parse_wire(&item.template)?,
                    state: parse_wire(&item.state)?,
                    stop_reason: item
                        .stop_reason
                        .as_deref()
                        .map(parse_wire::<wire::BackgroundStopReason>)
                        .transpose()?,
                    review_reason: item.review_reason.as_deref().map(|why| scrub.text(why)),
                    turns_spent: item.turns_spent,
                    minutes_spent: item.minutes_spent,
                    budget: wire::BackgroundBudget {
                        turns: item.budget_turns,
                        minutes: item.budget_minutes,
                    },
                    started_at: item.started_at,
                    ended_at: item.ended_at,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let merges = slice(&all.merges, page);
        let task_ids: Vec<String> = merges.iter().map(|item| item.task_id.clone()).collect();
        // Every break of the page's merges in one read; the last one is the newest outcome.
        let breaks = self
            .store
            .crew_autopilot_events_of_tasks(&task_ids, &["main_broken"])?;
        // Who reverted a merge: the watch tells the person after it reverts by itself, and a person's own revert writes no
        // such row (the same rule the dashboard reads).
        let told = self
            .store
            .crew_autopilot_events_of_tasks(&task_ids, &["person_told"])?;
        let items = merges
            .into_iter()
            .map(|item| {
                let scrub = scrubs.of(&item.task_id);
                let record = self.store.crew_merge(&item.task_id).ok().flatten();
                let watch = record
                    .as_ref()
                    .map_or_else(|| "unknown".to_owned(), |m| m.watch.clone());
                // A certain break names the run that made it certain. Any other outcome, or a merge whose break is
                // no longer the latest word, carries none.
                let certain_run = if watch == "broken" {
                    breaks
                        .get(&item.task_id)
                        .and_then(|events| events.last())
                        .and_then(|event| certain_run_of(&event.body))
                } else {
                    None
                };
                // The areas of this merge the breaker has lowered (or a person set to Off) now, each with its record.
                let area_modes = record
                    .as_ref()
                    .map(|m| {
                        let ceiling = Mode::parse(&m.mode).unwrap_or_default();
                        self.area_modes_cached(&mut areas, &m.task_id, &m.areas, ceiling, now)
                            .iter()
                            .filter(|l| l.marked())
                            .map(|l| wire::AutopilotAreaMode {
                                area: scrub.text(&l.area),
                                mode: mode_wire(l.mode),
                                line: scrub.text(&l.line),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let promoted_areas = if promotions.keys.is_empty() {
                    Vec::new()
                } else if let Some(m) = record.as_ref() {
                    match self.project_of_task(&item.task_id) {
                        Ok(Some(project_id)) => {
                            let mut seen_areas = BTreeSet::new();
                            let mut out = Vec::new();
                            for area_key in &m.areas {
                                if promotions
                                    .keys
                                    .contains(&(project_id.clone(), area_key.clone()))
                                    && seen_areas.insert(area_key.as_str())
                                {
                                    out.push(scrub.text(area_key));
                                }
                            }
                            out
                        }
                        Ok(None) => Vec::new(),
                        Err(error) => {
                            tracing::warn!(%error, task_id = %item.task_id, "could not read project for promoted areas");
                            Vec::new()
                        }
                    }
                } else {
                    Vec::new()
                };
                // The route that built the task, read before its id moves. A store error is no route: the rest of the row
                // still reads.
                let route = self
                    .store
                    .crew_route_decisions(&item.task_id)
                    .ok()
                    .and_then(|mut decisions| decisions.pop());
                let engine = route.as_ref().map(|route| route.engine.as_str().to_owned());
                let model = route
                    .as_ref()
                    .map(|route| cut_safely(&scrub.text(route.model.as_str()), 80));
                let reverted = item.review_state == "reverted";
                let reverted_by = reverted.then(|| {
                    let by_crew = told.get(&item.task_id).is_some_and(|events| {
                        events.iter().any(|event| {
                            event.body.get("about").and_then(|about| about.as_str())
                                == Some("reverted")
                        })
                    });
                    (if by_crew { "crew" } else { "person" }).to_owned()
                });
                // A forge revert goes through a corrective task; a local revert has the commit alone.
                let revert_task_id = if reverted {
                    self.store
                        .crew_forge_correction(&item.task_id)
                        .ok()
                        .flatten()
                        .map(|correction| correction.task_id)
                } else {
                    None
                };
                wire::AutopilotReviewItem {
                    review_state: if reverted { "reverted" } else { "pending" }.to_owned(),
                    reverted_by,
                    reverted_reason: item.reverted_reason.as_deref().map(|r| scrub.text(r)),
                    revert_commit: item.reverted_commit,
                    revert_task_id,
                    risk: risk_wire(item.risk.name()),
                    reasons: scrub.texts(&item.reasons),
                    merge_commit: item.merge_commit,
                    before_commit: item.before_commit,
                    candidate: item.candidate,
                    files: item.files,
                    lines: item.lines,
                    merged_unix: item.merged_unix,
                    due_unix: item.due_unix,
                    overdue: item.overdue,
                    proof: scrub.json(&item.proof),
                    not_verified: scrub.texts(&item.not_verified),
                    cost: scrub.json(&item.cost),
                    watch,
                    needs_person: item.needs_person.as_deref().map(|n| scrub.text(n)),
                    area_modes,
                    promoted_areas,
                    engine,
                    model,
                    certain_run,
                    task_id: item.task_id,
                }
            })
            .collect();
        Ok(wire::AutopilotReviewQueue {
            items,
            total: to_u32(total),
            next_offset,
            background_runs,
            background_total: to_u32(background_total),
            // KC3: the Inbox's waits, from the one needs-you field the queue already read.
            waiting_elsewhere: all
                .waiting_elsewhere
                .into_iter()
                .map(|(kind, count)| wire::AutopilotWaitingElsewhere { kind, count })
                .collect(),
            now_unix: now,
            promoted_areas: promotions.banners,
        })
    }

    fn active_promoted_areas(&self, now: i64, scrub: &Scrub) -> ActivePromotions {
        let since = now - PROMOTE_WINDOW_DAYS * 86_400;
        let events = match self.store.promoted_area_events_since(since, MODES_MAX) {
            Ok(events) => events,
            Err(error) => {
                tracing::warn!(%error, "could not read promoted area events for the Review queue");
                return ActivePromotions::default();
            }
        };
        let mut seen = BTreeSet::new();
        let mut ceilings: HashMap<String, Mode> = HashMap::new();
        let mut banners = Vec::new();
        let mut keys = BTreeSet::new();
        for event in events {
            let key = (event.project_id.clone(), event.area.clone());
            if !seen.insert(key.clone()) {
                continue;
            }
            let ceiling = *ceilings
                .entry(event.project_id.clone())
                .or_insert_with(|| self.crew_project_mode(&event.project_id));
            if ceiling != Mode::Full {
                continue;
            }
            let trail = match self
                .store
                .area_events(&event.project_id, &event.area, MODES_MAX)
            {
                Ok(rows) => rows,
                Err(error) => {
                    tracing::warn!(%error, project = %event.project_id, area = %event.area, "could not read area events for the Review queue");
                    continue;
                }
            };
            if !trail
                .first()
                .is_some_and(|e| matches!(e.kind.as_str(), "promoted" | "override_cleared"))
            {
                continue;
            }
            let Some(promoted_pos) = trail.iter().position(|e| e.id == event.id) else {
                continue;
            };
            if trail[..promoted_pos]
                .iter()
                .any(|e| matches!(e.kind.as_str(), "demoted" | "recovery_reset" | "restored"))
            {
                continue;
            }
            let mode = match self.store.area_mode(&event.project_id, &event.area) {
                Ok(mode) => mode,
                Err(error) => {
                    tracing::warn!(%error, project = %event.project_id, area = %event.area, "could not read area mode for the Review queue");
                    continue;
                }
            };
            if !mode.is_some_and(|m| m.state == "follows" && m.person_override.is_none()) {
                continue;
            }
            let record = event_record(&event);
            let area = scrub.text(&event.area);
            keys.insert(key);
            banners.push(wire::AutopilotPromotedArea {
                project_id: event.project_id,
                area,
                area_key: event.area,
                promoted_at: event.at,
                record,
            });
        }
        banners.sort_by_key(|p| std::cmp::Reverse(p.promoted_at));
        ActivePromotions { banners, keys }
    }

    /// The merges after this one on its branch, which a revert has to leave alone or ask about. A read: the check that decides is
    /// the revert's own.
    pub async fn autopilot_revert_check(
        &self,
        task_id: &str,
    ) -> Result<wire::AutopilotRevertCheck> {
        self.crew_preview_only()?;
        valid_id(task_id)?;
        let record = self
            .store
            .crew_merge(task_id)?
            .ok_or_else(|| CoreError::NotFound("merge".into()))?;
        let later_records = super::revert_scope::later_merges(self, &record)?;
        // The same verdict the refusal uses, so the read and the answer always agree.
        let verdicts = super::revert_scope::depends(&record, &later_records).await;
        let later: Vec<wire::AutopilotLaterMerge> = later_records
            .into_iter()
            .zip(verdicts)
            .map(|(m, depends)| wire::AutopilotLaterMerge {
                risk: risk_wire(&m.risk),
                task_id: m.task_id,
                merge_commit: m.merge_commit,
                depends,
            })
            .collect();
        let (later_merges, truncated) = cap(later, LATER_MAX);
        Ok(wire::AutopilotRevertCheck {
            task_id: record.task_id,
            merge_commit: record.merge_commit,
            already_reverted: record.review_state == "reverted",
            later_merges,
            truncated,
            // The core stores no cost of a revert (no duration, no engine use), and a revert is not the task's own cost: unknown.
            revert_estimate: None,
        })
    }

    /// A person's answer to a merge. The merge's repository and branch come from the stored merge, never from the request, and the
    /// request must name the merge commit it was shown. The rules (a revert is made and checked in a scratch checkout and refused
    /// when a later merge needs it, a branch that is checked out is never moved) are `crew_answer_review`'s.
    pub async fn autopilot_answer(
        self: &Arc<Self>,
        task_id: &str,
        body: &wire::AutopilotAnswerBody,
        answering: Answering,
        now: i64,
    ) -> Result<wire::AutopilotAnswered> {
        self.crew_preview_only()?;
        valid_id(task_id)?;
        valid_commit(&body.merge_commit)?;
        let record = self
            .store
            .crew_merge(task_id)?
            .ok_or_else(|| CoreError::NotFound("merge".into()))?;
        if !record.merge_commit.eq_ignore_ascii_case(&body.merge_commit) {
            return Err(CoreError::Invalid(
                "This merge changed since it was shown. Reload the Review queue.".into(),
            ));
        }
        if (body.reason.is_some() || body.scope.is_some())
            && !matches!(answering, Answering::Revert)
        {
            return Err(CoreError::Invalid(
                "Only a revert takes a reason or a scope.".into(),
            ));
        }
        let mut reason = None;
        let answer = match answering {
            Answering::LooksGood => ReviewAnswer::LooksGood,
            Answering::Revert => {
                if let Some(text) = body.reason.as_deref() {
                    let text = text.trim();
                    if text.is_empty() || text.chars().count() > REVERT_REASON_MAX {
                        return Err(CoreError::Invalid(format!(
                            "A reason is 1 to {REVERT_REASON_MAX} characters."
                        )));
                    }
                    let needles = Scrubs::for_storing(self).of(task_id).needles.clone();
                    reason = Some(withhold(&redact(text), &needles));
                }
                ReviewAnswer::Revert(reason.clone())
            }
            Answering::Comment => ReviewAnswer::Comment(self.clean_comment(task_id, body)?),
        };
        let target = MergeTarget {
            repo: PathBuf::from(&record.repo),
            branch: record.branch.clone(),
            owed: None,
        };
        let scope = body.scope.unwrap_or(wire::AutopilotRevertScope::Alone);
        let forge = self.store.crew_forge_merge(task_id)?.is_some();
        if forge && scope == wire::AutopilotRevertScope::WithLater {
            return Err(CoreError::Invalid(
                "A forge merge is reverted by its corrective PR, alone; it cannot be reverted with later merges.".into(),
            ));
        }
        // A local revert goes through the scoped path, which learns from each revert it makes; a forge revert only queues the
        // corrective PR, so nothing is reverted yet and nothing is learned.
        let (commit, revert_commits) = if matches!(answering, Answering::Revert) && !forge {
            let made = self
                .crew_revert_scoped(task_id, reason.as_deref(), scope, &target, now)
                .await?;
            let commits: Vec<String> = made.into_iter().map(|(_, commit)| commit).collect();
            (commits.last().cloned(), commits)
        } else {
            let commit = self
                .crew_answer_review(task_id, answer, &target, now)
                .await?;
            if matches!(answering, Answering::Revert) && commit.is_some() {
                self.learn_person_merge_revert(task_id);
            }
            let commits = commit.iter().cloned().collect();
            (commit, commits)
        };
        // A forge revert queues a corrective PR: show exactly which commit will be pushed onto which base.
        let correction = if matches!(answering, Answering::Revert) {
            self.store.crew_forge_correction(task_id)?
        } else {
            None
        };
        Ok(wire::AutopilotAnswered {
            task_id: task_id.to_owned(),
            review_state: self
                .store
                .crew_merge(task_id)?
                .ok_or_else(|| CoreError::NotFound("merge".into()))?
                .review_state,
            revert_commit: commit,
            reason,
            revert_commits,
            candidate: correction.as_ref().map(|c| c.candidate.clone()),
            base: correction.map(|c| c.base),
        })
    }

    /// The comment as it is stored and shown: 1 to `COMMENT_MAX` characters, a secret redacted and the answer key's text
    /// withheld. The one rule for the answer and its preview.
    fn clean_comment(&self, task_id: &str, body: &wire::AutopilotAnswerBody) -> Result<String> {
        let text = body.text.as_deref().map(str::trim).unwrap_or_default();
        if text.is_empty() || text.chars().count() > COMMENT_MAX {
            return Err(CoreError::Invalid(format!(
                "A comment is 1 to {COMMENT_MAX} characters."
            )));
        }
        let needles = Scrubs::for_storing(self).of(task_id).needles.clone();
        Ok(withhold(&redact(text), &needles))
    }

    /// The brief a Comment would give the crew's fix task, for the person to read before sending it. A read: the same
    /// checks as the answer (the merge, the whole commit the person saw, the comment's bounds), the same function builds
    /// the brief, and nothing is stored, started or logged.
    pub fn autopilot_comment_preview(
        &self,
        task_id: &str,
        body: &wire::AutopilotCommentPreviewBody,
    ) -> Result<wire::AutopilotCommentPreview> {
        self.crew_preview_only()?;
        valid_id(task_id)?;
        valid_commit(&body.merge_commit)?;
        let record = self
            .store
            .crew_merge(task_id)?
            .ok_or_else(|| CoreError::NotFound("merge".into()))?;
        if !record.merge_commit.eq_ignore_ascii_case(&body.merge_commit) {
            return Err(CoreError::Invalid(
                "This merge changed since it was shown. Reload the Review queue.".into(),
            ));
        }
        if record.review_state == "reverted" {
            return Err(CoreError::Invalid("this merge was already reverted".into()));
        }
        let comment = self.clean_comment(
            task_id,
            &wire::AutopilotAnswerBody {
                merge_commit: body.merge_commit.clone(),
                text: body.text.clone(),
                reason: None,
                scope: None,
            },
        )?;
        let original = self
            .store
            .crew_brief(task_id)?
            .ok_or_else(|| CoreError::NotFound("original brief".into()))?;
        let brief = super::comment::comment_fix_draft(&original, task_id, &comment);
        // The same mask every other field of the Review read goes through.
        let brief = Scrubs::new(self)?.of(task_id).json(&brief);
        Ok(wire::AutopilotCommentPreview { brief })
    }

    /// What waits to merge, in the order queued, one page, with what the queue will do next and what a dry run of the
    /// queued candidates' merges onto the branch says.
    pub async fn autopilot_merge_queue(&self, page: Page) -> Result<wire::AutopilotMergeQueue> {
        self.crew_preview_only()?;
        let (all, _) = self.store.merge_entries_page(&ACTIVE, ACTIVE_MAX, 0)?;
        let mut scrubs = Scrubs::new(self)?;
        let mut ahead: HashMap<(String, String), u32> = HashMap::new();
        let mut rows = Vec::with_capacity(all.len());
        for entry in &all {
            let key = (entry.repo.clone(), entry.branch.clone());
            let before = ahead.get(&key).copied().unwrap_or(0);
            let forge = self.store.crew_forge_merge(&entry.task_id)?;
            // The forge lane skips an intent that waits on a person, so it is not ahead of anything.
            let skipped = forge
                .as_ref()
                .is_some_and(|f| f.phase == crate::store::ForgePhase::NeedsPerson);
            if matches!(entry.state.as_str(), "queued" | "blocked") && !skipped {
                *ahead.entry(key).or_default() += 1;
            }
            let mut row = queue_entry(entry, before, &scrubs.of(&entry.task_id));
            let leftover = self
                .store
                .crew_correction_for_task(&entry.task_id)?
                .map(|c| wire::AutopilotCorrectionLeftovers {
                    checkout: c.checkout,
                    reference: format!(
                        "refs/orbyn/corrections/{}",
                        c.task_id.get(7..).unwrap_or_default()
                    ),
                    branch: forge.as_ref().map(|f| f.source.clone()),
                });
            row.forge = forge.map(|f| wire::AutopilotForgeIntent {
                phase: serde_json::to_value(f.phase)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default(),
                revision: f.revision,
                pull: f.pull,
                correction: leftover,
            });
            rows.push(row);
        }
        let count = |state: &str| to_u32(all.iter().filter(|e| e.state == state).count());
        let (checked, conflicts) = self.queue_conflicts(&all, &mut scrubs).await;
        let forecast = wire::AutopilotForecast {
            next_task_id: all
                .iter()
                .find(|e| e.state == "queued")
                .map(|e| e.task_id.clone()),
            queued: count("queued"),
            blocked: count("blocked"),
            waiting_for_person: count("waiting"),
            checked,
            conflict_forecast: !conflicts.is_empty(),
            conflicts,
        };
        Ok(wire::AutopilotMergeQueue {
            entries: slice(&rows, page),
            total: to_u32(rows.len()),
            next_offset: page.next(rows.len()),
            forecast,
        })
    }

    /// A dry-run merge of each queued candidate onto its branch tip, up to [`FORECAST_MAX`], so the queue view says what
    /// would conflict now. A candidate whose repository or commit cannot be read locally is left out, never guessed at.
    async fn queue_conflicts(
        &self,
        entries: &[MergeEntry],
        scrubs: &mut Scrubs<'_>,
    ) -> (u32, Vec<wire::AutopilotForecastConflict>) {
        let mut tips: HashMap<(String, String), Option<String>> = HashMap::new();
        let mut checked = 0u32;
        // Every git call made here, so a run of failing candidates cannot make one read cost a call per queue entry.
        let mut attempts = 0u32;
        let mut conflicts = Vec::new();
        for entry in entries
            .iter()
            .filter(|e| matches!(e.state.as_str(), "queued" | "blocked"))
        {
            if attempts >= FORECAST_MAX {
                break;
            }
            // A forge merge is tried on the forge; its candidate may not be in this repository.
            if !matches!(self.store.crew_forge_merge(&entry.task_id), Ok(None)) {
                continue;
            }
            let key = (entry.repo.clone(), entry.branch.clone());
            let tip = match tips.get(&key) {
                Some(tip) => tip.clone(),
                None => {
                    attempts += 1;
                    let found = gitops::rev(
                        Path::new(&entry.repo),
                        &format!("refs/heads/{}", entry.branch),
                    )
                    .await
                    .ok();
                    tips.insert(key, found.clone());
                    found
                }
            };
            let Some(tip) = tip else { continue };
            // A custom merge driver would run a program of the repository's choosing during the dry run.
            if gitops::has_merge_driver(Path::new(&entry.repo)).await {
                continue;
            }
            attempts += 1;
            let Ok(paths) =
                gitops::conflict_paths(Path::new(&entry.repo), &tip, &entry.candidate).await
            else {
                continue;
            };
            checked += 1;
            if paths.is_empty() {
                continue;
            }
            conflicts.push(wire::AutopilotForecastConflict {
                task_id: entry.task_id.clone(),
                merge_commit: entry.candidate.clone(),
                paths: scrubs
                    .of(&entry.task_id)
                    .texts(&paths)
                    .into_iter()
                    .take(gitops::CONFLICT_PATHS_MAX)
                    .collect(),
            });
        }
        (checked, conflicts)
    }

    /// The watch on main: what it found for each merge, newest first, the latest breaks and reverts, and the bisect a watch
    /// is running now, if any.
    pub fn autopilot_watch(&self, page: Page) -> Result<wire::AutopilotWatch> {
        self.crew_preview_only()?;
        let (records, total) = self.store.crew_merges_page(page.limit, page.offset)?;
        let task_ids: Vec<String> = records.iter().map(|m| m.task_id.clone()).collect();
        let breaks = self
            .store
            .crew_autopilot_events_of_tasks(&task_ids, &["main_broken"])?;
        let mut scrubs = Scrubs::new(self)?;
        let rows = records
            .iter()
            .map(|m| {
                let flaky = m.watch == "broken"
                    && breaks
                        .get(&m.task_id)
                        .and_then(|events| events.last())
                        .is_some_and(|event| {
                            event.body.get("flaky").and_then(Value::as_bool) == Some(true)
                        });
                watch_row(m, flaky, &scrubs.of(&m.task_id))
            })
            .collect();
        let counts = self.store.crew_watch_counts()?;
        let of = |watch: &str| {
            counts
                .iter()
                .find(|(w, _)| w == watch)
                .map_or(0, |(_, n)| *n)
        };
        let recent = self
            .log_page(None, &["main_broken", "reverted", "person_told"], 0, RECENT)?
            .0;
        Ok(wire::AutopilotWatch {
            rows,
            total,
            next_offset: page.next(total as usize),
            broken: of("broken"),
            unwatched: of("unknown"),
            recent,
            // In memory and written only while a watch runs, so a restart shows no stale bisect.
            bisect: self
                .crew_bisect
                .lock()
                .ok()
                .and_then(|progress| progress.clone()),
        })
    }

    fn log_page(
        &self,
        task_id: Option<&str>,
        kinds: &[&str],
        offset: u32,
        limit: u32,
    ) -> Result<(Vec<wire::AutopilotLogRow>, u32)> {
        let (events, total) = self
            .store
            .crew_autopilot_events_page(task_id, kinds, limit, offset)?;
        let mut scrubs = Scrubs::new(self)?;
        let rows = events
            .iter()
            .map(|e| log_row(e, &scrubs.of(&e.task_id)))
            .collect();
        Ok((rows, total))
    }

    /// The approval ledger, newest first, for a task or for all. `kind` limits it to one kind of row.
    pub fn autopilot_log(
        &self,
        task_id: Option<&str>,
        kind: Option<&str>,
        page: Page,
    ) -> Result<wire::AutopilotLog> {
        self.crew_preview_only()?;
        if let Some(task) = task_id {
            valid_id(task)?;
        }
        let kinds: Vec<&str> =
            match kind {
                None => Vec::new(),
                Some(kind) => vec![*EVENT_KINDS.iter().find(|k| **k == kind).ok_or_else(|| {
                    CoreError::Invalid("that is not a kind of ledger row".into())
                })?],
            };
        let (rows, total) = self.log_page(task_id, &kinds, page.offset, page.limit)?;
        Ok(wire::AutopilotLog {
            rows,
            total,
            next_offset: page.next(total as usize),
        })
    }

    /// How close each running task is to a trip wire, and the wires that fired lately.
    pub fn autopilot_tripwires(&self) -> Result<wire::AutopilotTripwires> {
        self.crew_preview_only()?;
        let mut running = Vec::new();
        for (task, _) in self
            .store
            .crew_tasks_in_flight()?
            .into_iter()
            .take(ROWS_MAX)
        {
            let (in_a_row, in_a_run) = self.store.crew_autopilot_denials(&task.id)?;
            running.push(wire::AutopilotTripwireTask {
                task_id: task.id,
                crew_id: task.crew_id,
                state: task.state,
                in_a_row,
                in_a_run,
            });
        }
        Ok(wire::AutopilotTripwires {
            in_a_row_limit: IN_A_ROW,
            in_a_run_limit: IN_A_RUN,
            running,
            recent: self.log_page(None, &["tripwire"], 0, RECENT)?.0,
        })
    }

    /// The limits Autopilot works within, fixed in code, and who answers for the lead and as a second key.
    pub fn autopilot_guards(&self) -> Result<wire::AutopilotGuards> {
        self.crew_preview_only()?;
        let approvers = self
            .crew_autopilot
            .approvers
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let window = |risk: Risk| wire::AutopilotReviewWindow {
            risk: risk_wire(risk.name()),
            hours: review_window(risk).and_then(|s| u32::try_from(s / 3600).ok()),
        };
        Ok(wire::AutopilotGuards {
            always_denied: RULES
                .iter()
                .map(|(id, rule)| wire::AutopilotRule {
                    id: (*id).to_owned(),
                    rule: (*rule).to_owned(),
                })
                .collect(),
            in_a_row_limit: IN_A_ROW,
            in_a_run_limit: IN_A_RUN,
            review_windows: vec![window(Risk::High), window(Risk::Medium), window(Risk::Low)],
            large_files: LARGE_FILES,
            large_lines: LARGE_LINES,
            high_revert_permille: HIGH_REVERT_PERMILLE,
            min_sample: MIN_SAMPLE,
            window_days: u32::try_from(WINDOW_DAYS).unwrap_or(60),
            default_mode: mode_wire(self.saved_default().unwrap_or_default()),
            lead_engine: approvers.lead.as_ref().map(|a| redact(a.engine())),
            second_key_engines: approvers
                .others
                .iter()
                .take(10)
                .map(|a| redact(a.engine()))
                .collect(),
        })
    }

    /// What merged, what was reverted and what waits for review in the last `hours` (1 to 720; 24 when absent). The
    /// `needs_person` count is the one needs-you field (KC3), not a recount of this digest's merge records.
    pub fn autopilot_digest(&self, now: i64, hours: Option<u32>) -> Result<wire::AutopilotDigest> {
        self.crew_preview_only()?;
        let hours = hours.unwrap_or(24);
        if !(1..=DIGEST_HOURS_MAX).contains(&hours) {
            return Err(CoreError::Invalid(format!(
                "hours is 1 to {DIGEST_HOURS_MAX}"
            )));
        }
        let since = now - i64::from(hours) * 3600;
        let merges = self.store.crew_all_merges()?;
        let digest_merge = |m: &MergeRecord| wire::AutopilotDigestMerge {
            task_id: m.task_id.clone(),
            risk: risk_wire(&m.risk),
            merge_commit: m.merge_commit.clone(),
            merged_unix: m.merged_unix,
        };
        let mut merged: Vec<&MergeRecord> =
            merges.iter().filter(|m| m.merged_unix >= since).collect();
        merged.sort_by_key(|m| std::cmp::Reverse(m.merged_unix));
        let waiting: Vec<&MergeRecord> = merges
            .iter()
            .filter(|m| m.review_state == "waiting")
            .collect();
        let since_text = time::OffsetDateTime::from_unix_timestamp(since)
            .ok()
            .and_then(|t| {
                t.format(&time::format_description::well_known::Rfc3339)
                    .ok()
            })
            .ok_or_else(|| CoreError::Invalid("that window is not valid".into()))?;
        let counts = self.store.crew_autopilot_counts_since(&since_text)?;
        let of = |kind: &str| {
            counts
                .iter()
                .find(|(k, _)| k == kind)
                .map_or(0, |(_, n)| *n)
        };
        let (reverted_events, _) =
            self.store
                .crew_autopilot_events_page(None, &["reverted"], to_u32(ROWS_MAX), 0)?;
        let reverted: Vec<wire::AutopilotDigestMerge> = reverted_events
            .iter()
            .filter(|e| crate::util::parse_time(&e.at).is_some_and(|t| t >= since))
            .filter_map(|e| merges.iter().find(|m| m.task_id == e.task_id))
            .map(digest_merge)
            .collect();
        let overdue = waiting
            .iter()
            .filter(|m| m.due_unix.is_some_and(|due| now > due))
            .count();
        // KC3: what waits for a person is the one needs-you field, the same read the Inbox, the Taskboard, the Review queue and
        // the dashboard take (dismissals included), not a count of this digest's own merge records that could drift from it.
        let needs_person = self.needs_you_all(Scope::Device)?.len();
        let mut digest = wire::AutopilotDigest {
            since_unix: since,
            until_unix: now,
            merged_count: to_u32(merged.len()),
            merged: merged
                .iter()
                .take(ROWS_MAX)
                .map(|m| digest_merge(m))
                .collect(),
            reverted_count: of("reverted"),
            reverted,
            waiting_review: to_u32(waiting.len()),
            overdue: to_u32(overdue),
            needs_person: to_u32(needs_person),
            denied: of("denied"),
            tripwires: of("tripwire"),
            areas_changed: self
                .store
                .area_events_since(since, to_u32(ROWS_MAX))?
                .into_iter()
                .map(|e| wire::AutopilotAreaChanged {
                    project: e.project_id,
                    area: redact(&e.area),
                    kind: e.kind,
                    from_mode: e.from_mode,
                    to_mode: e.to_mode,
                    decided_by: e.decided_by,
                    at: e.at,
                })
                .collect(),
            waited: 0,
            still_open: 0,
            quiet: false,
        };
        (digest.waited, digest.still_open) = self.digest_waited(since)?;
        digest.quiet = digest.waited == 0
            && digest.merged_count == 0
            && digest.reverted_count == 0
            && digest.waiting_review == 0
            && digest.needs_person == 0
            && digest.denied == 0
            && digest.tripwires == 0
            && digest.areas_changed.is_empty();
        Ok(digest)
    }
}

fn queue_entry(entry: &MergeEntry, ahead: u32, scrub: &Scrub) -> wire::AutopilotQueueEntry {
    wire::AutopilotQueueEntry {
        task_id: entry.task_id.clone(),
        crew_id: entry.crew_id.clone(),
        state: entry.state.clone(),
        risk: risk_wire(&entry.risk),
        reasons: scrub.texts(&strings(&entry.reasons)),
        areas: scrub.texts(&entry.areas),
        samples: scrub.texts(&entry.samples),
        engine: scrub.text(&entry.engine),
        files: entry.files,
        lines: entry.lines,
        mode: entry.mode.clone(),
        note: entry.note.as_deref().map(|n| scrub.text(n)),
        released: entry.released,
        queued_unix: entry.queued_unix,
        ahead,
        forge: None,
    }
}

fn watch_row(record: &MergeRecord, flaky: bool, scrub: &Scrub) -> wire::AutopilotWatchRow {
    wire::AutopilotWatchRow {
        task_id: record.task_id.clone(),
        merge_commit: record.merge_commit.clone(),
        risk: risk_wire(&record.risk),
        watch: record.watch.clone(),
        review_state: record.review_state.clone(),
        needs_person: record.needs_person.as_deref().map(|n| scrub.text(n)),
        reverted_commit: record.reverted_commit.clone(),
        reverted_reason: if record.review_state == "reverted" {
            record.reverted_reason.as_deref().map(|r| scrub.text(r))
        } else {
            None
        },
        flaky,
        merged_unix: record.merged_unix,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_keys_that_mask_to_the_same_label_are_both_kept() {
        let scrub = Scrub {
            needles: Vec::new(),
            person: std::sync::Arc::new(crate::redaction::Redactor::with(
                &std::collections::BTreeSet::new(),
                Vec::new(),
            )),
        };
        // Two different keys of the same built-in format: both show as the same label, and the
        // old map kept only the second.
        let row = scrub.mask_keys(serde_json::json!({
            "AKIAIOSFODNN7EXAMPLE": "first",
            "ASIAIOSFODNN7EXAMPLE": "second",
        }));
        let keys: Vec<&str> = row
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys.len(), 2, "neither key may hide the other: {row}");
        assert!(
            keys.iter()
                .all(|key| key.contains("[hidden: AWS access key]")),
            "{row}"
        );
        assert_ne!(keys[0], keys[1], "the repeat got a suffix: {row}");
        let shown = row.to_string();
        assert!(
            shown.contains(r#""first""#) && shown.contains(r#""second""#),
            "both values stay: {row}"
        );
    }

    #[test]
    fn a_page_is_bounded() {
        assert_eq!(
            Page::new(None, None).unwrap(),
            Page {
                limit: 50,
                offset: 0
            }
        );
        assert!(Page::new(Some(0), None).is_err());
        assert!(Page::new(Some(201), None).is_err());
        assert!(Page::new(Some(200), Some(100_000)).is_ok());
        assert!(Page::new(None, Some(100_001)).is_err());
        let page = Page {
            limit: 2,
            offset: 0,
        };
        assert_eq!(page.next(5), Some(2));
        assert_eq!(page.next(2), None);
    }

    #[test]
    fn an_id_is_plain_characters_and_never_a_path() {
        for good in ["task-1", "sha256:abc123", "crew_1.x"] {
            assert!(valid_id(good).is_ok(), "{good}");
        }
        for bad in ["", "../x", "a/b", "a b", ".hidden", "a\\b", &"x".repeat(97)] {
            assert!(valid_id(bad).is_err(), "{bad}");
        }
        assert!(valid_commit(&"a".repeat(40)).is_ok());
        assert!(valid_commit(&"a".repeat(64)).is_ok());
        assert!(valid_commit("abc1234").is_err(), "a prefix is not a commit");
        assert!(valid_commit("xyz1234").is_err());
    }

    #[test]
    fn a_rate_counts_from_the_minimum_sample() {
        let few = rate_wire(Rate {
            merges: 9,
            reverts: 9,
        });
        assert!(!few.counts);
        let many = rate_wire(Rate {
            merges: 10,
            reverts: 3,
        });
        assert!(many.counts);
        assert_eq!(many.revert_permille, 300);
        assert_eq!(rate_wire(Rate::default()).revert_permille, 0);
    }
}
