//! Recorded facts behind explicit deliverables: workspace root, the task's observed changed files,
//! the producing attempt/candidate revision, and positive verification labels. Reads stored state
//! and the workspace file only; nothing here writes, starts a run or probes an engine.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use orbyn_contracts::{
    ChangeStatus, CheckOutcome, CrewGoal, CrewGoalAttempt, LeaseMode, LeaseState, Thread,
};
use sha2::{Digest, Sha256};

use crate::app::Core;
use crate::crew::goal::plan::affected;
use crate::crew::guard::redact;
use crate::crew::profile::ProjectCrewStore;
use crate::error::{CoreError, Result};
use crate::governance::approvals::WriteScope;
use crate::project::files::{inside, open_inside};
use crate::source_control::forge::crew::is_commit;

/// Most bytes a presented file may have. A larger file is refused rather than hashed in a request.
pub(crate) const MAX_DELIVERABLE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_EVIDENCE_CHARS: usize = 200;
const MAX_EVIDENCE_LABELS: usize = 8;

/// What the workspace holds at a deliverable's path right now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FileState {
    Present {
        digest: String,
        size: u64,
    },
    Absent,
    /// Outside the workspace, a symlink escape, not a regular file, unreadable, or over the size cap.
    Unavailable,
}

/// The checkout that holds a parent conversation's workspace.
pub(crate) fn workspace_root(thread: &Thread) -> PathBuf {
    PathBuf::from(thread.cwd.trim())
}

fn workspace_scope(root: &Path, data_dir: Option<&Path>) -> WriteScope {
    WriteScope {
        checkout: root.to_path_buf(),
        engine_cwd: root.to_path_buf(),
        excluded: Vec::new(),
        data_dir: data_dir.map(Path::to_path_buf),
    }
}

/// Reads and hashes one file inside the workspace without following a link out of it. Only the
/// sha256 and size leave this function, never the bytes.
pub(crate) fn workspace_file(root: &Path, data_dir: Option<&Path>, path: &str) -> FileState {
    let scope = workspace_scope(root, data_dir);
    let Ok(full) = inside(&scope, path) else {
        return FileState::Unavailable;
    };
    match std::fs::symlink_metadata(&full) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return FileState::Absent,
        Err(_) => return FileState::Unavailable,
        Ok(meta) if meta.is_dir() => return FileState::Unavailable,
        Ok(_) => {}
    }
    let Ok((file, meta)) = open_inside(&scope, path, &full) else {
        return FileState::Unavailable;
    };
    if !meta.is_file() || meta.len() > MAX_DELIVERABLE_BYTES {
        return FileState::Unavailable;
    }
    let mut hasher = Sha256::new();
    let mut reader = std::io::BufReader::new(file);
    let mut buffer = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        match std::io::Read::read(&mut reader, &mut buffer) {
            Ok(0) => break,
            Ok(read) => {
                total = total.saturating_add(read as u64);
                if total > MAX_DELIVERABLE_BYTES {
                    return FileState::Unavailable;
                }
                hasher.update(&buffer[..read]);
            }
            Err(_) => return FileState::Unavailable,
        }
    }
    FileState::Present {
        digest: crate::util::hex(&hasher.finalize()),
        size: total,
    }
}

/// Validates a workspace-relative deliverable path: no leading slash, drive, tilde, backslash,
/// `.`/`..`, empty segment, glob, `.git`, control character, or over-long path. Returns the same
/// path normalized with `/` separators.
pub(crate) fn validate_deliverable_path(raw: &str) -> Result<String> {
    let invalid = |why: &str| CoreError::Invalid(why.to_owned());
    if raw.is_empty() || raw.trim() != raw {
        return Err(invalid(
            "A deliverable path must be a non-empty workspace-relative path.",
        ));
    }
    if raw.chars().count() > crate::store::DELIVERABLE_PATH_CHARS {
        return Err(invalid("A deliverable path is too long."));
    }
    if raw.chars().any(char::is_control) || raw.contains('\\') {
        return Err(invalid(
            "Use a workspace-relative path with forward slashes and no control characters.",
        ));
    }
    if raw.starts_with('/') || raw.starts_with('~') || raw.as_bytes().get(1) == Some(&b':') {
        return Err(invalid(
            "A deliverable path must be relative to the workspace, not absolute.",
        ));
    }
    let mut parts: Vec<&str> = Vec::new();
    for part in raw.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(invalid(
                "A deliverable path cannot contain empty, `.` or `..` segments.",
            ));
        }
        if part.contains('*') || part.contains('?') || part.contains(':') {
            return Err(invalid(
                "A deliverable path names one file, not a glob or a drive path.",
            ));
        }
        if part.eq_ignore_ascii_case(".git") {
            return Err(invalid("A deliverable path cannot point inside `.git`."));
        }
        parts.push(part);
    }
    Ok(parts.join("/"))
}

/// Changed files recorded for the task's engine run, deduplicated and sorted. Sources, in order:
/// the last reporting engine run, the worker thread's active/latest run, and the task's own run id
/// (a fixture/legacy fallback that is empty when no changes were kept there).
pub(crate) fn observed_paths(core: &Core, task_id: &str) -> Result<Vec<String>> {
    let mut runs: Vec<String> = Vec::new();
    if let Some(run) = core.store.crew_run(task_id)? {
        if let Some(reported) = run.last_report_run {
            runs.push(reported);
        }
        if let Some(worker) = run.worker_thread_id {
            // A task can outlive its worker thread. Keep the report and task
            // evidence in that case, but never hide a failed database read.
            match core.store.thread(&worker) {
                Ok(thread) => {
                    if let Some(active) = thread.active_run {
                        runs.push(active.id);
                    }
                    if let Some(latest) = core.store.latest_run(&worker)? {
                        runs.push(latest.id);
                    }
                }
                Err(CoreError::NotFound(_)) => {}
                Err(error) => return Err(error),
            }
        }
    }
    if let Some(task) = core.store.crew_task(task_id)? {
        runs.push(task.run_id);
    }
    let mut seen = BTreeSet::new();
    let mut paths = Vec::new();
    for run in runs {
        for change in core.store.kept_changes(&run)? {
            let changed = matches!(
                change.status(),
                ChangeStatus::Added | ChangeStatus::Modified | ChangeStatus::Unknown
            );
            if changed && seen.insert(change.path.clone()) {
                paths.push(change.path);
            }
        }
    }
    paths.sort();
    Ok(paths)
}

/// The task's declared write scope: brief write paths plus granted/transferred write leases.
pub(crate) fn write_scope_patterns(core: &Core, task_id: &str) -> Result<Vec<String>> {
    let mut patterns = Vec::new();
    if let Some(brief) = core.store.crew_brief(task_id)? {
        for pattern in brief.write_paths() {
            patterns.push(pattern.as_str().to_owned());
        }
    }
    for lease in core.store.crew_leases(task_id)? {
        if lease.mode == LeaseMode::Write
            && matches!(lease.state, LeaseState::Granted | LeaseState::Transferred)
        {
            for path in lease.paths {
                patterns.push(path.as_str().to_owned());
            }
        }
    }
    patterns.sort();
    patterns.dedup();
    Ok(patterns)
}

/// The producing attempt, bot and candidate revision of one deliverable task.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProducingFacts {
    pub task_id: String,
    pub attempt_id: String,
    pub producing_bot_id: String,
    pub producing_bot_name: Option<String>,
    pub revision: String,
}

/// The candidate revision a check/review attempt recorded as verified (`Verified HEAD <commit>`).
fn parse_verified_head(evidence: &str) -> Option<String> {
    let head = evidence
        .lines()
        .next()?
        .trim()
        .strip_prefix("Verified HEAD ")?
        .trim();
    is_commit(head).then(|| head.to_ascii_lowercase())
}

fn clipped_label(value: &str) -> String {
    redact(value)
        .chars()
        .take(MAX_EVIDENCE_CHARS)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn non_goal_candidate(core: &Core, task_id: &str) -> Result<Option<String>> {
    let reports = core.store.crew_reports(task_id)?;
    if let Some(commit) = reports
        .iter()
        .rev()
        .filter_map(|report| report.commit.as_ref().map(|commit| commit.as_str().trim()))
        .find(|commit| is_commit(commit))
    {
        return Ok(Some(commit.to_owned()));
    }
    Ok(core
        .store
        .crew_evidence(task_id)?
        .into_iter()
        .rev()
        .find(|evidence| {
            evidence.outcome == CheckOutcome::Pass && is_commit(evidence.commit.as_str().trim())
        })
        .map(|evidence| evidence.commit.as_str().trim().to_owned()))
}

fn goal_attempt<'a>(goal: &'a CrewGoal, task_id: &str) -> Option<&'a CrewGoalAttempt> {
    goal.attempts
        .iter()
        .find(|attempt| attempt.task_id == task_id)
}

/// Resolves the producing attempt and candidate revision for `task_id` under `goal` (the current
/// goal of the thread, when any). Goal attempts use their writer head; other finished Crew tasks
/// use their recorded report/evidence commit. A task outside this conversation fails closed.
pub(crate) fn producing_facts(
    core: &Core,
    thread: &Thread,
    goal: Option<&CrewGoal>,
    task_id: &str,
) -> Result<ProducingFacts> {
    if task_id.trim().is_empty() || task_id.trim() != task_id {
        return Err(CoreError::Invalid(
            "A deliverable task id must not be empty.".into(),
        ));
    }
    if let Some(goal) = goal
        && let Some(attempt) = goal_attempt(goal, task_id)
    {
        let step = goal
            .plan
            .steps
            .iter()
            .find(|step| step.id == attempt.step_id)
            .ok_or_else(|| {
                CoreError::Invalid("That goal attempt's step is not on the current plan.".into())
            })?;
        if step.kind != "work" {
            return Err(CoreError::Invalid(
                "Present final files from a completed work step, not a check or review step."
                    .into(),
            ));
        }
        if attempt.superseded_at.is_some() {
            return Err(CoreError::Invalid(
                "Only the current attempt's final files can be presented.".into(),
            ));
        }
        if attempt.state != "succeeded" {
            return Err(CoreError::Invalid(
                "Only a finished task's final files can be presented.".into(),
            ));
        }
        let revision = attempt
            .writer_head
            .as_deref()
            .map(str::trim)
            .filter(|head| is_commit(head))
            .map(str::to_owned)
            .or_else(|| attempt.evidence.as_deref().and_then(parse_verified_head))
            .ok_or_else(|| {
                CoreError::Invalid(
                    "This attempt has no recorded candidate revision, so its files cannot be presented."
                        .into(),
                )
            })?;
        return Ok(ProducingFacts {
            task_id: attempt.task_id.clone(),
            attempt_id: attempt.task_id.clone(),
            producing_bot_id: attempt.bot_id.clone(),
            producing_bot_name: (!attempt.bot_name.trim().is_empty())
                .then(|| attempt.bot_name.clone()),
            revision,
        });
    }
    let run = core
        .store
        .crew_run(task_id)?
        .ok_or_else(|| CoreError::NotFound("crew task for deliverable".into()))?;
    if run.lead_thread_id != thread.id {
        return Err(CoreError::Invalid(
            "That task does not belong to this conversation.".into(),
        ));
    }
    let task = core
        .store
        .crew_task(task_id)?
        .ok_or_else(|| CoreError::NotFound("crew task for deliverable".into()))?;
    if !crate::crew::lifecycle::is_final(&task.state) {
        return Err(CoreError::Invalid(
            "Only a finished task's final files can be presented.".into(),
        ));
    }
    let revision = non_goal_candidate(core, task_id)?.ok_or_else(|| {
        CoreError::Invalid(
            "This task has no recorded candidate revision, so its files cannot be presented."
                .into(),
        )
    })?;
    let producing_bot_id = run.member.trim().to_owned();
    if producing_bot_id.is_empty() {
        return Err(CoreError::Invalid(
            "That task has no recorded producing bot.".into(),
        ));
    }
    let producing_bot_name = bot_name(core, thread, goal, task_id, &producing_bot_id);
    Ok(ProducingFacts {
        task_id: task_id.to_owned(),
        attempt_id: task_id.to_owned(),
        producing_bot_id,
        producing_bot_name,
        revision,
    })
}

/// The producing bot's display name: from the goal attempt, else the project roster entry matching
/// the recorded member id or name. Absent when neither names it; never guessed from text.
pub(crate) fn bot_name(
    core: &Core,
    thread: &Thread,
    goal: Option<&CrewGoal>,
    task_id: &str,
    bot_id: &str,
) -> Option<String> {
    if let Some(attempt) = goal.and_then(|goal| goal_attempt(goal, task_id))
        && !attempt.bot_name.trim().is_empty()
    {
        return Some(attempt.bot_name.clone());
    }
    let roster = ProjectCrewStore::new(core.store.clone())
        .profile(&thread.project_id)
        .ok()?
        .roster;
    roster
        .into_iter()
        .find(|bot| bot.id.eq_ignore_ascii_case(bot_id) || bot.name.eq_ignore_ascii_case(bot_id))
        .map(|bot| bot.name)
}

/// Positive verification labels recorded for `task_id` at exactly `revision`.
///
/// A goal work attempt is verified only when every required check/review step downstream of it has
/// a non-superseded passing attempt whose `Verified HEAD` evidence names the same revision; the
/// labels are those step titles. Other tasks use `crew_evidence` rows that passed on the candidate
/// commit; the label is what the check proves (else its command). Empty means not verified.
pub(crate) fn verification_labels(
    core: &Core,
    goal: Option<&CrewGoal>,
    task_id: &str,
    revision: &str,
) -> Vec<String> {
    if let Some(goal) = goal
        && let Some(attempt) = goal_attempt(goal, task_id)
    {
        let Some(step) = goal
            .plan
            .steps
            .iter()
            .find(|step| step.id == attempt.step_id)
        else {
            return Vec::new();
        };
        let descendants = affected(&goal.plan, &step.id);
        let mut labels: Vec<String> = Vec::new();
        let mut required = 0usize;
        for candidate in &goal.plan.steps {
            if candidate.id == step.id
                || !matches!(candidate.kind.as_str(), "check" | "review")
                || !descendants.contains(candidate.id.as_str())
            {
                continue;
            }
            required += 1;
            let passed = goal.attempts.iter().any(|check| {
                check.step_id == candidate.id
                    && check.state == "succeeded"
                    && check.superseded_at.is_none()
                    && check
                        .evidence
                        .as_deref()
                        .and_then(parse_verified_head)
                        .is_some_and(|head| head.eq_ignore_ascii_case(revision))
            });
            if !passed {
                return Vec::new();
            }
            let label = clipped_label(&candidate.title);
            if !label.is_empty() && !labels.contains(&label) {
                labels.push(label);
            }
        }
        return if required > 0 { labels } else { Vec::new() };
    }
    let mut labels: Vec<String> = Vec::new();
    for evidence in core.store.crew_evidence(task_id).unwrap_or_default() {
        if evidence.outcome != CheckOutcome::Pass
            || !evidence
                .commit
                .as_str()
                .trim()
                .eq_ignore_ascii_case(revision)
        {
            continue;
        }
        let proves = clipped_label(evidence.proves.as_str());
        let label = if proves.is_empty() {
            clipped_label(evidence.command.as_str())
        } else {
            proves
        };
        if !label.is_empty() && !labels.contains(&label) {
            labels.push(label);
        }
        if labels.len() >= MAX_EVIDENCE_LABELS {
            break;
        }
    }
    labels
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::CoreConfig;
    use crate::testing::TempDir;

    fn drop_tables(core: &Core, tables: &[&str]) {
        for table in tables {
            core.store
                .writer_for_test()
                .execute_batch(&format!("DROP TABLE {table}"))
                .unwrap();
        }
    }

    #[test]
    fn deliverable_facts_surface_store_errors_instead_of_empty_defaults() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        drop_tables(&core, &["crew_runs", "crew_briefs", "crew_reports"]);
        assert!(matches!(
            observed_paths(&core, "task"),
            Err(CoreError::Store(_))
        ));
        assert!(matches!(
            write_scope_patterns(&core, "task"),
            Err(CoreError::Store(_))
        ));
        assert!(matches!(
            non_goal_candidate(&core, "task"),
            Err(CoreError::Store(_))
        ));
    }

    #[test]
    fn deliverable_facts_surface_store_errors_after_an_earlier_read_succeeds() {
        let dir = TempDir::new();
        let mut config = CoreConfig::new(dir.path().to_path_buf(), "http://127.0.0.1:1".into());
        config.engines.lookup_latest = false;
        let core = Core::open(config).unwrap();
        drop_tables(&core, &["crew_tasks", "crew_leases", "crew_evidence"]);
        assert!(matches!(
            observed_paths(&core, "task"),
            Err(CoreError::Store(_))
        ));
        assert!(matches!(
            write_scope_patterns(&core, "task"),
            Err(CoreError::Store(_))
        ));
        assert!(matches!(
            non_goal_candidate(&core, "task"),
            Err(CoreError::Store(_))
        ));
    }
}
