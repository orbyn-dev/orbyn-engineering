//! The Crew "needs you" inbox (Crew Preview, KC3 PR1): one read, across every crew, of what waits for the person, and the
//! person's device-local dismissal of the stops they do not want to see again. It adds no state: every item is a view of what
//! Crew already keeps (a task's state, a merge's `needs_person`, a queued merge's waiting state, an open hold in the
//! Autopilot's memory, a background run's wait, the Autopilot ledger, a manual check). Nothing here moves a task, answers a
//! merge or settles a run; the dismissal is a row of its own and touches nothing behind the item.
//!
//! A task appears once, unless a command held for its worker waits beside it: the hold is an item of its own. The first rule
//! that matches wins, in this order: a task whose last cancel attempt could not stop its
//! worker (its worker may still run, so it comes before the same task waiting on a person), then a task waiting on a person,
//! then a merge waiting on
//! the person (after it landed, for review, and before it lands, at the merge gate), then a command Autopilot held for the
//! person, then a background run waiting for review, then a stopped task with a trip wire, then a stopped task whose worker
//! stopped twice. Other stopped and cancelled tasks are not items. A crew worker's own open question (`AskUserQuestion`) is a
//! `TaskNeedsPerson` item read from the live pending question, so it comes first and ends with the question. Every text is one line, redacted and capped at 160
//! characters; a task carries its own scrubbed reason when its latest `needs_person` result has one (the question, the refusal
//! that kept it from starting, a manual check), and every other kind carries fixed core words.
//!
//! Since KC3 PR2 this list is the one field: the Taskboard's Needs you column, the Review queue's `waiting_elsewhere`, the
//! dashboard's `live` row, the Autopilot digest's `needs_person` count and the Flow `you` cell read it instead of deriving
//! their own rule, so a dismissal hides the wait wherever the field is read. The waits the frames draw and the old field had
//! no kind for are items too: a command Autopilot held for the person (`CommandApproval`, answered in Approvals) and a merge
//! the queue holds at the gate before it lands (`MergeGateWaiting`, released by the person); a merge that already landed and
//! waits for review stays `MergeWaiting`. They read the same list, not necessarily equal loads: the board cards only work
//! tasks and the dashboard narrows to one repository. The Taskboard and the dashboard are refreshed while their screen is
//! open, so those reads pass a crew or repository scope the store narrows in SQL and never load every crew's records; the
//! Inbox, the Review queue and the digest read the whole device.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use orbyn_contracts as wire;
use orbyn_contracts::ResultState;

use crate::crew::flow::facts::Facts;
use crate::crew::flow::scrub::Scrub;
use crate::crew::settle::UNDECIDED_CHECKS;
use crate::crew::{valid_id, wire_name};
mod items_other;
mod items_tasks;
mod reader;

use crate::app::Core;
use crate::error::{CoreError, Result};
use crate::redaction::Redactor;
use crate::util::parse_time;

/// The most items one request may ask to announce.
pub const NOTIFY_MAX: usize = 50;

/// `ShellEvent::DataChanged` topic name for the Crew "needs you" inbox and held-command waits.
pub const NEEDS_YOU_TOPIC: &str = "crew:needs-you";

/// The typed stop detail a worker that stopped twice carries. Its `stop_reason` stays `engine_error`; another
/// engineer writes the row, and this module only reads it.
pub use crate::util::primitives::WORKER_STOPPED_TWICE;

/// The most items one read answers with.
pub(super) const CAP: usize = 200;

/// How wide a needs-you read reaches. The Inbox and the Review queue read every crew on the device; the Taskboard reads one
/// crew and the dashboard one repository. A narrower read passes its crew or project to the store reads too, so the other
/// crews' rows are never loaded on a screen's 30-second refresh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::crew) enum Scope<'a> {
    /// Every crew on this device.
    Device,
    /// One crew: the Taskboard's read.
    Crew(&'a str),
    /// One repository: the dashboard's read.
    Project(&'a str),
}

impl<'a> Scope<'a> {
    /// Whether an item of this project and crew is in scope. The store reads are already narrowed to a crew or a project;
    /// this keeps the rule in one place for the reads that still see other rows.
    fn keeps(self, project: Option<&str>, crew: &str) -> bool {
        match self {
            Self::Device => true,
            Self::Crew(id) => crew == id,
            Self::Project(id) => project == Some(id),
        }
    }

    /// The crew the store reads narrow to, when this read is for one crew.
    fn crew(self) -> Option<&'a str> {
        match self {
            Self::Crew(id) => Some(id),
            Self::Device | Self::Project(_) => None,
        }
    }

    /// The repository the store reads narrow to, when this read is for one repository.
    fn project(self) -> Option<&'a str> {
        match self {
            Self::Project(id) => Some(id),
            Self::Device | Self::Crew(_) => None,
        }
    }
}

/// The longest reason, in characters.
pub(super) const REASON_MAX: usize = 160;
/// The longest question, in characters.
pub(super) const QUESTION_MAX: usize = 600;

/// The fixed reason of a kind, used when the task behind it has no scrubbed reason of its own.
pub(super) fn fixed_reason(kind: wire::NeedsYouKind) -> Option<&'static str> {
    match kind {
        wire::NeedsYouKind::TaskNeedsPerson => None,
        wire::NeedsYouKind::CouldNotStart => Some("The worker never ran."),
        wire::NeedsYouKind::ManualCheck => Some("A check only a person can make is waiting."),
        wire::NeedsYouKind::MergeWaiting => Some("A merge needs your decision."),
        wire::NeedsYouKind::MergeGateWaiting => Some("A merge waits for your release."),
        wire::NeedsYouKind::CommandApproval => Some("A command waits for your approval."),
        wire::NeedsYouKind::BackgroundReview => {
            Some("A background run is waiting for your review.")
        }
        wire::NeedsYouKind::WatchFailing => Some("The watch's command is failing."),
        // The streak and the fixed reason word say it, so it is built per item.
        wire::NeedsYouKind::WatchCouldNotRun => None,
        wire::NeedsYouKind::TripwireStop => Some("A trip wire stopped the task."),
        wire::NeedsYouKind::WorkerStoppedTwice => Some("The worker stopped twice."),
        wire::NeedsYouKind::CouldNotStop => Some("The worker could not be stopped. Stop it again."),
        wire::NeedsYouKind::RepairProposal => {
            Some("A watched feature has a bounded repair proposal waiting.")
        }
    }
}

/// The fixed sentence for why a trip wire stopped a task, by its stop reason: the words the Taskboard card draws, so the
/// Inbox, a notification and the card say one thing, and a "budget" stop says so. A reason this version has no words for
/// falls back to the kind's own fixed sentence.
pub(super) fn stop_words(reason: Option<&str>) -> Option<&'static str> {
    Some(match reason {
        Some("repeated_failure") => "The same check kept failing, so the worker stopped.",
        Some("budget") => "The task used up its budget, so the worker stopped.",
        Some("too_many_denials") => {
            "Too many of the worker’s actions were turned down, so it stopped."
        }
        Some("injection_suspected") => {
            "The worker stopped because something it read looked like instructions it should not follow."
        }
        Some("lead_stopped") => "The lead stopped this task.",
        Some("engine_error") => "The worker’s engine stopped with an error.",
        _ => return fixed_reason(wire::NeedsYouKind::TripwireStop),
    })
}

/// How long after a stop the worker's own budget or repeated-failure stop is still listed. A task that stopped before this
/// version, or long ago, is not a new wait: it would otherwise raise a burst of old items (and notifications) on upgrade.
const SELF_STOP_DAYS: i64 = 7;

/// A stop the service itself made, that no trip wire event records: the task used up its budget, or the same check kept
/// failing. The stop reason is the stored record (`crew/settle.rs` writes it with the move to `stopped`), so no second event
/// is written. A stop the person or the lead asked for (`lead_stopped`) is not a wait.
pub(super) fn self_stop(task: &crate::store::CrewTask, now: i64) -> bool {
    matches!(
        task.stop_reason.as_deref(),
        Some("budget" | "repeated_failure")
    ) && crate::util::parse_time(&task.updated_at)
        .is_some_and(|at| now.saturating_sub(at) <= SELF_STOP_DAYS * 86_400)
}

/// Whether the person may dismiss this kind. A wait that is answered rather than hidden is not dismissible.
pub(super) fn dismissible(kind: wire::NeedsYouKind) -> bool {
    matches!(
        kind,
        wire::NeedsYouKind::CouldNotStart
            | wire::NeedsYouKind::TripwireStop
            | wire::NeedsYouKind::WorkerStoppedTwice
    )
}

/// Whether `one` is a later RFC 3339 time than `other`. A pair that does not parse falls back to the stored strings.
fn later(one: &str, other: &str) -> bool {
    parse_time(one)
        .zip(parse_time(other))
        .map_or_else(|| one > other, |(one, other)| one > other)
}

/// The text of a worker's question as the item words it: the first question, and how many more came with it.
pub(super) fn worker_question_text(questions: &[wire::Question]) -> String {
    let first = questions
        .first()
        .map(|asked| asked.question.trim())
        .filter(|text| !text.is_empty())
        .or_else(|| questions.first().map(|asked| asked.header.trim()))
        .unwrap_or_default();
    match questions.len() {
        0 | 1 => first.to_owned(),
        more => format!("{first} ({more} questions in one request)"),
    }
}

/// One line: whitespace collapsed, empty dropped. The text was already redacted and capped.
pub(super) fn line(text: String) -> Option<String> {
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty()).then_some(text)
}

/// Deterministic version token for a Needs You wait from its authoritative source identity and `since`.
pub(super) fn needs_you_version(item: &wire::NeedsYouItem) -> String {
    match item.question_id.as_deref() {
        Some(qid) if !qid.is_empty() => {
            format!(
                "v1:{}:{}:{}:{}",
                wire_name(&item.kind),
                item.id,
                item.since,
                qid
            )
        }
        _ => format!("v1:{}:{}:{}", wire_name(&item.kind), item.id, item.since),
    }
}

impl Core {
    /// A task's own scrubbed reason: its latest `needs_person` result. A task that could not start has the refusal there, a
    /// manual check has its own words, and a question has the briefer's sentence; the kind's fixed words stand in when this is
    /// empty, so the CouldNotStart item carries the task's refusal rather than "The worker never ran." alone. The second part
    /// is the question for the item, and whether the scan hid it: when it did, the reason is not given either, because the
    /// text around a hidden secret is still part of it.
    pub(in crate::crew) fn needs_you_reason(
        store: &crate::store::Store,
        facts: &Facts,
        scrub: &Scrub,
    ) -> Result<(Option<String>, Option<String>, bool, bool)> {
        let Some(result) = store
            .crew_results(&facts.task.id)?
            .into_iter()
            .rev()
            .find(|result| result.state == ResultState::NeedsPerson)
        else {
            return Ok((None, None, false, false));
        };
        let undecided = result.summary == UNDECIDED_CHECKS;
        let (question, hidden) = scrub.marked(&result.summary, QUESTION_MAX);
        if hidden {
            return Ok((None, None, true, false));
        }
        Ok((
            line(scrub.text(&result.summary, REASON_MAX)),
            line(question),
            false,
            undecided,
        ))
    }
}

impl reader::NeedsYouReader<'_> {
    /// The title of an item whose task is known: the brief's outcome line, scrubbed with the crew's scrub like every other text
    /// here, on one line. Never the task's id: a task with no brief, or an outcome the scan emptied, has no title and the item
    /// sends none, so a window words it itself instead of drawing an id.
    pub(super) fn needs_you_title(
        &self,
        _person: &Arc<Redactor>,
        scrubs: &mut BTreeMap<String, Scrub>,
        task_id: &str,
        crew_id: &str,
    ) -> Result<Option<String>> {
        let Some(brief) = self.store.crew_brief(task_id)? else {
            return Ok(None);
        };
        let scrub = match scrubs.entry(crew_id.to_owned()) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(self.scrub(crew_id)?),
        };
        Ok(line(scrub.text(&brief.outcome, REASON_MAX)))
    }

    /// Every item in `scope`, dismissed or not, before the cap and the order. The first rule for an id wins. The scope narrows
    /// each store read to its crew or repository, and is asked again per item before any facts, results or scrubs are loaded,
    /// so a read for one crew never pays for another's.
    pub(super) fn needs_you_items(
        &self,
        scope: Scope<'_>,
        cancel: Option<crate::plugins::kernel::CallCancel<'_>>,
    ) -> Result<Vec<wire::NeedsYouItem>> {
        let mut scrubs: BTreeMap<String, Scrub> = BTreeMap::new();
        let mut seen = BTreeSet::new();
        let mut items = Vec::new();
        let mut stopped = Vec::new();
        self.collect_task_needs_you(
            (scope, cancel),
            &self.person,
            &mut scrubs,
            &mut seen,
            &mut items,
            &mut stopped,
        )?;
        self.collect_other_needs_you(
            (scope, cancel),
            &self.person,
            &mut scrubs,
            &mut seen,
            &mut items,
            &stopped,
        )?;
        for item in &mut items {
            if item.version.is_none() {
                item.version = Some(needs_you_version(item));
            }
        }
        Ok(items)
    }

    /// Every wait a person has not dismissed, newest first, ties by id, with no cap. The reads that scope the field to one
    /// crew or one repository (the Taskboard, the dashboard) take this, so another crew's newer waits can never push this
    /// one's out of its own count; a presentation cap belongs after that scoping. The Inbox and the Review queue read every
    /// crew (`Scope::Device`).
    pub(super) fn needs_you_all(
        &self,
        scope: Scope<'_>,
        cancel: Option<crate::plugins::kernel::CallCancel<'_>>,
    ) -> Result<Vec<wire::NeedsYouItem>> {
        let mut items = self.needs_you_items(scope, cancel)?;
        reader::check_cancelled(cancel)?;
        let mut dismissed: BTreeMap<(String, String), String> = BTreeMap::new();
        for row in self.store.crew_needs_you_dismissals()? {
            dismissed.insert((row.kind, row.id), row.since);
        }
        items.retain(|item| {
            let key = (wire_name(&item.kind), item.id.clone());
            !dismissed
                .get(&key)
                .is_some_and(|since| !later(&item.since, since))
        });
        items.sort_by(|a, b| {
            let at = parse_time(&b.since)
                .unwrap_or(i64::MIN)
                .cmp(&parse_time(&a.since).unwrap_or(i64::MIN));
            at.then_with(|| a.id.cmp(&b.id))
                .then_with(|| a.question_id.cmp(&b.question_id))
        });
        Ok(items)
    }
}

impl Core {
    pub(super) fn needs_you_reader(&self) -> Result<reader::NeedsYouReader<'_>> {
        let now = crate::util::unix_now();
        let root = self.workspace.root().ok().map(|p| p.display().to_string());
        Ok(reader::NeedsYouReader::for_device(
            &self.store,
            self.display_redactor()?,
            self.held_waiting(now),
            self.crew_min_free_gb(),
            root,
            now,
        ))
    }

    pub(in crate::crew) fn needs_you_all(
        &self,
        scope: Scope<'_>,
    ) -> Result<Vec<wire::NeedsYouItem>> {
        self.needs_you_reader()?.needs_you_all(scope, None)
    }

    /// The items the Inbox shows: `needs_you_all` for the whole device, at most 200.
    fn needs_you_list(&self) -> Result<Vec<wire::NeedsYouItem>> {
        let mut items = self.needs_you_all(Scope::Device)?;
        items.truncate(CAP);
        Ok(items)
    }

    /// Everything that waits for the person, across every crew: newest first, ties by id, at most 200.
    pub fn crew_needs_you(&self) -> Result<wire::NeedsYouList> {
        self.crew_needs_you_original()
    }

    /// Original end-to-end needs-you read, kept intact as the independent fallback.
    pub(crate) fn crew_needs_you_original(&self) -> Result<wire::NeedsYouList> {
        self.crew_preview_only()?;
        let items = self.needs_you_list()?;
        Ok(wire::NeedsYouList {
            count: u32::try_from(items.len()).unwrap_or(u32::MAX),
            items,
        })
    }

    /// Broadcast a live `DataChanged` shell event so connected windows refresh Needs You and held commands.
    pub(crate) fn notify_needs_you_changed(&self) {
        (self.shell.notifier())(NEEDS_YOU_TOPIC);
    }

    /// The person hides one dismissible item on this device. Only a dismissible kind that is currently an item of that kind is
    /// accepted; the audit row and the dismissal are written together, and a repeat at the same wait writes nothing. The item's
    /// state is never touched.
    pub fn crew_needs_you_dismiss(
        &self,
        kind: wire::NeedsYouKind,
        id: &str,
        actor: &str,
    ) -> Result<wire::NeedsYouDismissed> {
        self.crew_needs_you_dismiss_versioned(kind, id, None, None, actor)
    }

    /// Version-checked dismissal: when `expected_since` or `expected_version` is supplied, rejects with `CoreError::Stale`
    /// (HTTP 409) if the live wait changed, vanished, or was already dismissed at that version.
    pub fn crew_needs_you_dismiss_versioned(
        &self,
        kind: wire::NeedsYouKind,
        id: &str,
        expected_since: Option<&str>,
        expected_version: Option<&str>,
        actor: &str,
    ) -> Result<wire::NeedsYouDismissed> {
        self.crew_preview_only()?;
        if !dismissible(kind) {
            return Err(CoreError::Invalid(
                "this kind of item cannot be dismissed".into(),
            ));
        }
        valid_id(id)?;
        let checked = expected_since.is_some() || expected_version.is_some();
        let item = self
            .needs_you_reader()?
            .needs_you_items(Scope::Device, None)?
            .into_iter()
            .find(|item| item.kind == kind && item.id == id)
            .ok_or_else(|| {
                if checked {
                    CoreError::Stale(
                        "This request changed or is no longer waiting. Refresh and try again."
                            .into(),
                    )
                } else {
                    CoreError::NotFound(format!("needs you item {id}"))
                }
            })?;
        if !item.dismissible {
            return Err(CoreError::Invalid("this item cannot be dismissed".into()));
        }
        if let Some(expected) = expected_since
            && item.since != expected
        {
            return Err(CoreError::Stale(
                "This request changed since you last loaded it. Refresh and try again.".into(),
            ));
        }
        if let Some(expected) = expected_version
            && item.version.as_deref() != Some(expected)
        {
            return Err(CoreError::Stale(
                "This request changed since you last loaded it. Refresh and try again.".into(),
            ));
        }
        let kind_name = wire_name(&kind);
        if checked
            && self
                .store
                .crew_needs_you_dismissal(&kind_name, id)?
                .is_some_and(|existing| !later(&item.since, &existing.since))
        {
            return Err(CoreError::Stale(
                "This request was already dismissed. Refresh to see the latest list.".into(),
            ));
        }
        let wrote = self
            .store
            .dismiss_crew_needs_you(&kind_name, id, &item.since, actor)?;
        if !wrote && checked {
            return Err(CoreError::Stale(
                "This request was already dismissed. Refresh to see the latest list.".into(),
            ));
        }
        if wrote {
            self.notify_needs_you_changed();
        }
        Ok(wire::NeedsYouDismissed { dismissed: true })
    }

    /// A window asks to announce items with a desktop notification (KC10). Only current, undismissed items are considered, at
    /// most 50 refs are read, and an item is handed out once per wait: the first window to ask for it gets it and every later one
    /// (another window, a restart) gets nothing, until the item waits again with a later `since`. The answer keeps the order asked.
    /// Nothing behind an item is touched.
    pub fn crew_needs_you_notify(
        &self,
        items: &[wire::NeedsYouRef],
    ) -> Result<wire::NeedsYouNotified> {
        self.crew_preview_only()?;
        if items.len() > NOTIFY_MAX {
            return Err(CoreError::Invalid(format!(
                "at most {NOTIFY_MAX} items can be announced at once"
            )));
        }
        for item in items {
            valid_id(&item.id)?;
        }
        let current = self.needs_you_list()?;
        let mut claimed = Vec::new();
        for asked in items {
            let Some(item) = current
                .iter()
                .find(|item| item.kind == asked.kind && item.id == asked.id)
            else {
                continue;
            };
            if self.store.claim_crew_needs_you_notice(
                &wire_name(&item.kind),
                &item.id,
                &item.since,
            )? {
                claimed.push(asked.clone());
            }
        }
        Ok(wire::NeedsYouNotified { claimed })
    }
}
