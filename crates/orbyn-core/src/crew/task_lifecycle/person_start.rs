//! Starting one Crew task from a person's brief (Crew Preview; `POST /api/crew/tasks`). A person's goal and brief become a
//! Medium, person-started task in the project they name: the start makes the task's own lead thread (the task is its run), reads the
//! evidence the person pointed at from the terminal block store, and sends the brief through `launch_crew_task`.
//!
//! **The person's text is data, never a lease.** The goal, brief and evidence become the brief's text inputs only. The answer key is
//! the one background start uses: a `file_scope` over the project's writable entries and a `diff_size` cap, so a path named in the
//! goal or evidence cannot widen what the worker may write.
//!
//! **The service reads the evidence.** The body names a thread, terminal and block; the service looks them up under the project, so a
//! thread of another project, an unknown thread, terminal or block, and a block that is still running all answer the same `not_found`.
//! The block's kept output is redacted again with the crew redactor and cut to 16 KiB before it becomes a text input.
//!
//! **Nothing is stored before the guards pass.** The Preview flag, a trusted project, the caps, the evidence lookup, the crew secret
//! scan and the answer-key leak check all run first; only then is the lead thread made. A refusal after that, but before a task
//! exists, takes the thread back. The audit row is `crew.task.start_from_brief`, with ids and counts only.
//!
//! **One start per project per five seconds.** The guard is an in-memory timestamp per project, a double-click guard and not a record.
//! The check and the timestamp are one step under one lock, so two overlapping starts cannot both pass. The timestamp is given back
//! when the start is refused or fails before a task exists, so a refused start does not use up the gap.
//!
//! **A started task is always answered.** Once a task exists, a failure to read it back or to build its card never becomes an
//! error (a retry would make a second task): the answer carries the task id and, if the card could not be built, no card.

use std::path::Path;
use std::sync::Arc;

use orbyn_contracts as wire;
use orbyn_contracts::{CrewObject, Project};
use serde_json::{Value, json};

use crate::app::Core;
use crate::crew::background_start::{answer_key_draft, refusal, write_entries};
use crate::crew::guard::{key_labeled, redact, refuse_leak_in, refuse_secret};
use crate::crew::start::{Launch, Links};
use crate::error::{CoreError, Result};
use crate::host::blocks::{MAX_OUTPUT_BYTES, TerminalBlocks};
use crate::store::NewThread;

/// The most characters a goal may hold: one line.
pub(in crate::crew) const GOAL_MAX: usize = 200;
/// The most characters the person's brief may hold.
pub(in crate::crew) const BRIEF_MAX: usize = 8000;
/// The most bytes of a terminal block kept as evidence.
pub(in crate::crew) const EVIDENCE_MAX_BYTES: usize = 16 * 1024;
/// The least time between two starts in one project.
pub(in crate::crew) const START_GAP_SECS: i64 = 5;
/// The most characters of the goal a lead thread's title keeps.
const LEAD_TITLE_MAX: usize = 80;
/// The most pages of one block's output read: a block's page is 256 KiB, so one page is more than the evidence cap.
const EVIDENCE_PAGES_MAX: usize = 8;
/// The turns and minutes a person's task gets. The same shape background starts use; there is no crew row to read them from.
const BUDGET_TURNS: u32 = 40;
const BUDGET_MINUTES: u32 = 60;

/// The fixed sentence of the five second gap.
pub(in crate::crew) const TOO_SOON: &str =
    "It is too soon to start another task for this project. Wait a few seconds and try again.";
/// The fixed refusal of a secret. It names no field and never repeats what it found.
pub(in crate::crew) const SECRET_REFUSED: &str =
    "A secret was found in the goal, brief or evidence. Remove it and try again.";
/// The fixed refusal of a profile id this app does not know.
pub(in crate::crew) const PROFILE_UNKNOWN: &str = "That crew profile is not one this app knows.";
/// The one answer every missing or unavailable piece of evidence gets: never which piece or why.
const EVIDENCE_MISSING: &str = "terminal block";

fn not_found() -> CoreError {
    CoreError::NotFound(EVIDENCE_MISSING.into())
}

fn too_soon() -> CoreError {
    CoreError::Refused {
        status: 409,
        code: "too_soon",
        message: TOO_SOON.into(),
        detail: Value::Null,
    }
}

/// The goal, one line and within its cap, unchanged but trimmed.
fn one_line(field: &str, text: &str, max: usize) -> Result<String> {
    let text = text.trim();
    let count = text.chars().count();
    if count == 0 || count > max {
        return Err(CoreError::Invalid(format!(
            "{field} is one line of 1 to {max} characters."
        )));
    }
    if text.contains('\n') || text.contains('\r') {
        return Err(CoreError::Invalid(format!("{field} is one line.")));
    }
    Ok(text.to_owned())
}

/// The person's brief, trimmed and within its cap.
fn brief_text(text: &str) -> Result<String> {
    let text = text.trim();
    let count = text.chars().count();
    if !(1..=BRIEF_MAX).contains(&count) {
        return Err(CoreError::Invalid(format!(
            "The brief is 1 to {BRIEF_MAX} characters."
        )));
    }
    Ok(text.to_owned())
}

/// `text` cut to `max` characters.
fn cut_chars(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// `text` cut to `max` bytes, never in the middle of a character.
pub(in crate::crew) fn cut_bytes(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}

/// The text inputs of a person's brief: the brief itself, then the evidence in pieces a text input can hold. Only text: no path and
/// no ref, so a path in the goal or the evidence cannot become a lease.
fn text_inputs(brief: &str, evidence: Option<&str>) -> Vec<Value> {
    let mut inputs = vec![json!({ "kind": "text", "text": brief })];
    if let Some(evidence) = evidence {
        let characters: Vec<char> = evidence.chars().collect();
        for chunk in characters.chunks(BRIEF_MAX) {
            inputs.push(json!({ "kind": "text", "text": chunk.iter().collect::<String>() }));
        }
    }
    inputs
}

/// One block's kept output, whole enough for the evidence cap. Unknown and running blocks are the same `not_found`, and every page
/// is read under the store's own redaction. A block still running has no `total_lines`, which is what refuses it.
pub(in crate::crew) fn terminal_block_text(blocks: &TerminalBlocks, block: &str) -> Result<String> {
    let mut text = String::new();
    let mut after: Option<String> = None;
    for _ in 0..EVIDENCE_PAGES_MAX {
        let page = blocks
            .output(block, after.as_deref(), MAX_OUTPUT_BYTES)
            .map_err(|_| not_found())?;
        if page.total_lines.is_none() {
            return Err(not_found());
        }
        text.push_str(&page.text);
        if text.len() >= EVIDENCE_MAX_BYTES {
            break;
        }
        match page.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    Ok(text)
}

impl Core {
    /// Starts a Crew task from a person's brief. Behind the Crew Preview flag; one start per project per five seconds. See the module
    /// for what is read before anything is stored.
    pub async fn crew_start_from_brief(
        self: &Arc<Self>,
        body: &wire::CrewTaskFromBrief,
        actor: &str,
    ) -> Result<wire::CrewTaskFromBriefDone> {
        self.crew_start_from_brief_within(body, actor, START_GAP_SECS)
            .await
    }

    /// [`Self::crew_start_from_brief`] with its own gap, so a test can prove the guard without waiting seconds.
    pub(crate) async fn crew_start_from_brief_within(
        self: &Arc<Self>,
        body: &wire::CrewTaskFromBrief,
        actor: &str,
        gap: i64,
    ) -> Result<wire::CrewTaskFromBriefDone> {
        self.crew_preview_only()?;
        let project = self.store.project(&body.project)?;
        if !project.trusted {
            return Err(CoreError::FolderUntrusted);
        }
        let goal = one_line("goal", &body.goal, GOAL_MAX)?;
        let brief = brief_text(&body.brief)?;
        let assignment = if let Some(reference) = &body.plan_step {
            if actor != "user" {
                return Err(CoreError::PolicyDenied(
                    "Only a person can assign a plan step.".into(),
                ));
            }
            let value = self.store.preview_crew_plan_step(&project.id, reference)?;
            refuse_secret(&json!({"reference":reference, "fields":value}))
                .map_err(|_| CoreError::Invalid(SECRET_REFUSED.into()))?;
            Some(value)
        } else {
            None
        };
        let reservation = self.reserve_start(&project.id, gap)?;
        // H2 before redaction: a secret is refused, never stored as a few dots. The guard's class is not shown either; the person
        // reads one plain sentence, so the answer cannot confirm what was found. The person's own words are checked before the
        // evidence is read, so a bad evidence reference cannot hide a secret in them.
        refuse_secret(&json!({ "goal": goal, "brief": brief }))
            .map_err(|_| CoreError::Invalid(SECRET_REFUSED.into()))?;
        let evidence = match &body.evidence {
            Some(evidence) => Some(self.evidence_text(&project, evidence)?),
            None => None,
        };
        if let Some(evidence) = &evidence {
            refuse_secret(&json!({ "evidence": evidence }))
                .map_err(|_| CoreError::Invalid(SECRET_REFUSED.into()))?;
        }
        // The crew redactor on everything that reaches a brief or a title, after the scan. Evidence is cut after redaction, because
        // a replacement can be longer than what it replaces.
        let goal = cut_chars(&redact(&goal), GOAL_MAX);
        let brief = cut_chars(&redact(&brief), BRIEF_MAX);
        let evidence = evidence.map(|text| cut_bytes(&redact(&text), EVIDENCE_MAX_BYTES));

        let engine = self.background_lead_engine(&project.id).await?;
        let files = write_entries(Path::new(&project.path)).await?;
        let thread = self.store.create_thread(NewThread {
            project_id: project.id.clone(),
            title: cut_chars(&goal, LEAD_TITLE_MAX),
            engine: engine.clone(),
            model: None,
            cwd: project.path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })?;
        // The profile is copied onto the new crew before the worker exists. A stale `seen_revision`, unacknowledged grants, or an
        // engine unavailable for this project refuses the start and takes the lead thread back. Empty or whitespace-only values
        // are treated as no profile.
        if let Some(profile) = body
            .profile
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            && let Err(error) = self
                .apply_crew_profile_at_start(
                    &thread.id,
                    &project.id,
                    profile,
                    body.seen_revision,
                    &body.ack_grants,
                )
                .await
        {
            let error = match error {
                CoreError::NotFound(_) => CoreError::Invalid(PROFILE_UNKNOWN.into()),
                other => other,
            };
            return self.discard_lead(&thread.id, error);
        }
        let stamper = match self.review_stamper(&thread, &engine) {
            Ok(stamper) => stamper,
            Err(error) => return self.discard_lead(&thread.id, refusal(error)),
        };
        let draft = json!({
            "kind": "implement",
            "outcome": goal,
            "inputs": text_inputs(&brief, evidence.as_deref()),
            "files": files.iter().map(|path| json!({ "path": path, "mode": "write" })).collect::<Vec<_>>(),
            "allowed_effects": ["read_repo", "write_leased", "run_checks"],
            "stop_when": ["The change is made and the checks pass."],
            "budget": { "turns": BUDGET_TURNS, "minutes": BUDGET_MINUTES },
        });
        // Exactly background start's key: the project's writable entries and a size cap. Nothing the person wrote is read here, so no
        // path in the goal or the evidence can widen the scope.
        let key_draft = answer_key_draft(&files);
        let (brief_object, key) = match stamper.brief(&draft).and_then(|brief_object| {
            let key = stamper.answer_key(&key_draft, &brief_object.id)?;
            Ok((brief_object, key))
        }) {
            Ok(drafted) => drafted,
            Err(error) => return self.discard_lead(&thread.id, refusal(error)),
        };
        // H1 before anything is stored: the brief cannot repeat the key, even with the key this start wrote itself.
        if let Err(error) = refuse_leak_in(
            &CrewObject::Brief(brief_object.clone()).to_value(),
            "brief",
            &key_labeled(&key),
        ) {
            return self.discard_lead(&thread.id, CoreError::Invalid(error.message));
        }

        if let Some(value) = &assignment
            && let Err(error) = refuse_leak_in(value, "plan_step", &key_labeled(&key))
        {
            return self.discard_lead(&thread.id, CoreError::Invalid(error.message));
        }
        let launched = self
            .launch_crew_task_with_plan(
                Launch {
                    lead: &thread,
                    now: stamper.now.clone(),
                    brief: brief_object,
                    key,
                    role: None,
                    lane: None,
                    lane_keeps_lead: false,
                    author_engine: None,
                    prefix: "worker",
                    prompt: None,
                    links: Links {
                        crew_started: false,
                        trigger: None,
                        review: None,
                        fix: None,
                        correction_subject: None,
                    },
                },
                body.plan_step.as_ref(),
            )
            .await;
        let (task_id, task) = match launched {
            Ok(answer) => {
                let Some(id) = answer.get("task").and_then(Value::as_str) else {
                    return Err(CoreError::Internal("a crew start answered no task".into()));
                };
                // The task exists now: a failure to read it back is logged and never turns the answer into an error.
                let task = match self.store.crew_task(id) {
                    Ok(task) => task,
                    Err(error) => {
                        tracing::warn!(%error, task = %id, "could not read a task right after a brief start");
                        None
                    }
                };
                (id.to_owned(), task)
            }
            Err(error) => {
                // A refusal before any task existed takes the lead thread back and is the answer. A late refusal that left a task
                // waiting for a person keeps it: the person reads that task's card, as a route-refused launch does.
                match self
                    .store
                    .crew_tasks_in_crew(&thread.id)?
                    .into_iter()
                    .next()
                {
                    Some((task, _)) => (task.id.clone(), Some(task)),
                    None => return self.discard_lead(&thread.id, refusal(error)),
                }
            }
        };
        reservation.commit();
        if let Err(error) = self.record_user_audit(
            actor,
            "crew.task.start_from_brief",
            &task_id,
            &thread.id,
            json!({
                "task": task_id,
                "run": task.as_ref().map(|task| task.run_id.clone()),
                "project": project.id,
                "files": files.len(),
                "goal_chars": goal.chars().count(),
                "brief_chars": brief.chars().count(),
                "evidence_bytes": evidence.as_ref().map_or(0, String::len),
            }),
        ) {
            tracing::warn!(%error, task = %task_id, "could not record a task started from a brief");
        }
        let card = self.card_best_effort(&task_id);
        Ok(wire::CrewTaskFromBriefDone { task_id, card })
    }

    /// The task's Taskboard card, or `None` when it cannot be built. The task already exists, so this never fails the start; the
    /// log holds the task id and the error, never the task's content.
    pub(in crate::crew) fn card_best_effort(&self, task_id: &str) -> Option<wire::FlowCard> {
        match self.crew_flow_card(task_id) {
            Ok(card) => Some(card),
            Err(error) => {
                tracing::warn!(%error, task = %task_id, "could not build the card of a task started from a brief");
                None
            }
        }
    }

    /// The block of the project the person named, as text: the thread must be the project's own, and every lookup that fails or is
    /// still growing answers the same `not_found`.
    fn evidence_text(
        &self,
        project: &Project,
        evidence: &wire::CrewTaskEvidence,
    ) -> Result<String> {
        let thread = match self.store.thread(&evidence.thread) {
            Ok(thread) => thread,
            Err(CoreError::NotFound(_)) => return Err(not_found()),
            Err(error) => return Err(error),
        };
        if thread.project_id != project.id {
            return Err(not_found());
        }
        let Some(session) = self.terminals.named(&thread.id, &evidence.terminal) else {
            return Err(not_found());
        };
        let Some(blocks) = session.blocks() else {
            return Err(not_found());
        };
        terminal_block_text(&blocks, &evidence.block)
    }

    /// Refuses a start too soon after the last one in the same project, and otherwise reserves the gap in the same step, under one
    /// lock, so two overlapping starts cannot both pass. The reservation is given back when it is dropped without `commit`. The gap
    /// is a double-click guard; `0` turns it off for a test.
    fn reserve_start(&self, project: &str, gap: i64) -> Result<StartReservation<'_>> {
        if gap <= 0 {
            return Ok(StartReservation::new(self, project, None, false));
        }
        let now = crate::util::unix_now();
        let mut starts = self
            .crew
            .brief_starts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let previous = starts.get(project).copied();
        if previous.is_some_and(|last| now.saturating_sub(last) < gap) {
            return Err(too_soon());
        }
        starts.insert(project.to_owned(), now);
        Ok(StartReservation::new(self, project, previous, true))
    }

    /// Takes back a lead thread whose start refused before a task existed, and answers the refusal. A failure to clean up is logged;
    /// the person is owed the refusal, not a store error from the cleanup.
    fn discard_lead(
        &self,
        thread_id: &str,
        error: CoreError,
    ) -> Result<wire::CrewTaskFromBriefDone> {
        if let Err(cleanup) = self.store.discard_unopened_background_lead(thread_id) {
            tracing::error!(
                %cleanup,
                run = %thread_id,
                "could not take back a crew lead whose brief start failed"
            );
        }
        Err(error)
    }
}

/// The gap a start reserved for its project. Dropped without `commit`, it puts the previous timestamp back, so a start that
/// is refused or fails before a task exists does not use up the gap.
struct StartReservation<'a> {
    core: &'a Core,
    project: String,
    previous: Option<i64>,
    armed: bool,
}

impl<'a> StartReservation<'a> {
    fn new(core: &'a Core, project: &str, previous: Option<i64>, armed: bool) -> Self {
        Self {
            core,
            project: project.to_owned(),
            previous,
            armed,
        }
    }

    /// A task exists: the start keeps its timestamp, taken again now, for the next request's gap.
    fn commit(mut self) {
        self.armed = false;
        self.core
            .crew
            .brief_starts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(self.project.clone(), crate::util::unix_now());
    }
}

impl Drop for StartReservation<'_> {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let mut starts = self
            .core
            .crew
            .brief_starts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match self.previous {
            Some(last) => {
                starts.insert(self.project.clone(), last);
            }
            None => {
                starts.remove(&self.project);
            }
        }
    }
}
