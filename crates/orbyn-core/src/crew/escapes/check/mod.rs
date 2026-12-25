//! Create a check (slice 4k, PR 4; docs/crew/escapes.md, "Create a check"): from a confirmed escape a person asks Crew to propose a
//! test that would have caught it, accepts the proposal, and the check goes through the proof and the merge queue.
//!
//! - **Authority.** `propose`, `accept`, `retry` and `withdraw` are a person's alone: `Person` routes, listed in
//!   `crew::changes::STATE_CHANGING` (an agent's request is refused by path), no tool, CLI command or timer calls them. **`accept` is the
//!   only code that starts a worker**; it writes the audit row and `writing` first (architecture rule 6) and starts the task after. A
//!   proposal is data: it writes no task. Nothing here confirms an escape, removes a lane or edits `.orbyn/crew.json`.
//! - **The worker** is an ordinary crew task started through [`Core::launch_crew_task`], the entry point `crew_start` and the review
//!   fixes use, so the router (refusals, the same-provider default) and the capacity gate apply. The brief is in [`super::check_brief`].
//! - **Only test files.** When the task passes, the core reads the worker's committed change from git and judges every path against the
//!   test-file globs in [`super::check_paths`]: only added test files, the proposed one among them. Anything else makes the check `failed`
//!   with the reason; the proof never runs on it.
//! - **The proof** runs the person's command twice, each time in its own fresh tree made from `git archive` (no `.git` of the person's,
//!   [`super::check_proof`]) with the new file laid over it: on the escaped merge (it must fail) and on the revert or fix (it must pass).
//!   Only both together prove it. A check that passes on both is refused (`failed`, "passes on both"); a command that could not run is
//!   not a failure of the test and is `failed` too, with that reason. The proof stores two commit ids and two booleans, never output.
//!   **It never runs unrestricted and unreviewed.** Where the machine can restrict it (macOS: no network, no reading of the data
//!   folder, no clipboard, launchd job or settings change, file writes only in its own tree), it runs after the worker's task passes. Anywhere else the check stays `writing` with the
//!   change's commit, hash and paths shown, and a person approves exactly that commit and hash (`check/approve`) before it runs; a
//!   different change needs a new approval.
//! - **The merge queue.** A proven check is queued through [`Core::crew_merge_request`], the same entry the Review queue's merge route
//!   uses, so its own risk tier, holds, owed lanes and the person's required CI policy apply as for any change. The queue's entries
//!   refuse a check that is not `proven` ([`Core::refuse_unproven_escape_check`]). When the queue refuses (no CI policy set, no remote)
//!   the check stays `proven` with the reason and the person queues it from the Review queue like any change. Lanes are never
//!   removed; merging is not authorised here.
//! - **Recovery.** The worker's end calls [`Core::spawn_escape_check_ended`]; the service's tick calls [`Core::crew_escape_check_reconcile`],
//!   which starts the proof of a check whose task ended while the core was down, puts a `writing` check whose task never started back
//!   to `proposed`, records the merge of a proven one, turns down a queued merge of any task whose check is no longer proven for it and removes proof folders a crash
//!   left. Proofs run in their own tasks, never inline in the tick. A flaky test can be proven by chance (each side runs once).

mod actions;
mod driver;

pub use driver::escape_check_blocks_queue;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use orbyn_contracts as wire;
use orbyn_contracts::{CrewError, EscapeCheckState};
use tokio_util::sync::CancellationToken;

use super::check_paths::{self, Change};
use super::view::row_wire;
use crate::app::Core;
use crate::crew::autopilot::valid_id;
use crate::error::{CoreError, Result};
use crate::source_control::git::{git_hardened, git_hardened_capped};
use crate::store::{EscapeCheckRecord, EscapeRecord};

/// The longest `asserts` and `run`, in characters.
pub(super) const TEXT_MAX: usize = 300;
/// The largest new test file the proof lays over a commit.
pub(super) const FILE_MAX: usize = 256 * 1024;
/// How long one side of the proof may run.
pub(super) const PROOF_SECONDS: u64 = 10 * 60;
/// A proof folder older than this was left by a crash.
pub(super) const SCRATCH_STALE_SECONDS: u64 = 60 * 60;

pub(super) fn is_hex(text: &str, min: usize) -> bool {
    (min..=40).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(super) fn crew_error(error: CrewError) -> CoreError {
    CoreError::Invalid(error.message)
}

/// Per-escape active proof driver state: cancellation token plus whether another trigger arrived
/// while a pass was finishing (so an approval racing with cleanup is never dropped).
pub(super) struct DriveEntry {
    pub(super) token: CancellationToken,
    pub(super) rerun: bool,
}

/// The proofs running in this process, by escape, each with the token that stops it.
pub(super) fn driving() -> &'static Mutex<HashMap<String, DriveEntry>> {
    static SET: OnceLock<Mutex<HashMap<String, DriveEntry>>> = OnceLock::new();
    SET.get_or_init(Mutex::default)
}

/// The accepts between their audit row and the start of their task, in this process: a check in `writing` with no task is a crash's
/// leftover only when it is not in here.
pub(super) fn starting() -> &'static Mutex<HashSet<String>> {
    static SET: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    SET.get_or_init(Mutex::default)
}

pub(super) struct Starting(String);

impl Starting {
    pub(super) fn new(id: &str) -> Self {
        starting()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.to_owned());
        Self(id.to_owned())
    }
}

impl Drop for Starting {
    fn drop(&mut self) {
        starting()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.0);
    }
}

pub(super) fn short(commit: &str) -> &str {
    &commit[..commit.len().min(12)]
}

/// One plain sentence for where a check stands.
pub(super) fn line(check: &EscapeCheckRecord) -> String {
    let path = &check.path;
    match check.state {
        EscapeCheckState::Proposed => {
            format!(
                "Proposed: add {path}. Nothing runs until a person accepts. Accepting starts a worker that writes only this file. \
                 Then `{}` runs that file, and the file is code nobody has reviewed. It gets a short environment (no tokens or keys of \
                 yours) and a copy of the repository without its history. On a Mac it runs inside a restriction: no network, no clipboard, \
                 no launchd jobs, no changing any app's settings, no reading Orbyn's data, other programs' environment, Claude's saved \
                 conversations or your credential folders (~/.ssh, ~/.aws, ~/.gnupg and similar), and it can write files only in its own \
                 copy and /dev/null. That restriction is the broad macOS sandbox, not a wall: it can still read the rest of what your \
                 account can read, and system services it does not name stay reachable. On any other machine nothing restricts it, so it \
                 runs only after a person approves the exact files shown here.",
                check.run
            )
        }
        EscapeCheckState::Writing => match (&check.diff_commit, &check.diff_hash) {
            (Some(commit), Some(hash)) if check.approved_commit.is_none() => format!(
                "Waiting for a person to approve {path} (commit {}, hash {}): the proof runs it as you, unrestricted, so read the file first.",
                short(commit),
                short(hash)
            ),
            (Some(_), Some(_)) => format!("{path} was approved; the proof is running."),
            _ => format!("A worker is writing {path}."),
        },
        EscapeCheckState::Proven => format!(
            "Proven: {path} fails on the escaped merge and passes on the fix. It goes through the merge queue like any change."
        ),
        EscapeCheckState::Failed => match &check.proof {
            Some(proof) if !proof.fails_on_escape && proof.passes_on_fix => format!(
                "Refused: {path} passes on the escaped merge too, so it proves nothing. Retry or withdraw."
            ),
            Some(proof) if proof.fails_on_escape && !proof.passes_on_fix => {
                format!("Refused: {path} fails on the fix too. Retry or withdraw.")
            }
            Some(_) => format!(
                "Refused: {path} passes on the escaped merge and fails on the fix, the wrong way round. Retry or withdraw."
            ),
            None => format!("Failed: {path} was not proven. Retry or withdraw."),
        },
        EscapeCheckState::Withdrawn => "Withdrawn by a person.".into(),
        EscapeCheckState::Merged => format!("Merged: {path} is in the repository."),
    }
}

pub(in crate::crew::escapes) fn check_wire(check: &EscapeCheckRecord) -> wire::EscapeCheckRow {
    wire::EscapeCheckRow {
        state: check.state,
        path: crate::crew::redact(&check.path),
        asserts: crate::crew::redact(&check.asserts),
        run: crate::crew::redact(&check.run),
        fix_commit: check.fix_commit.clone(),
        task_id: check.task_id.clone(),
        proof: check.proof.clone(),
        note: check.note.as_deref().map(crate::crew::redact),
        attempts: check.attempts,
        diff_commit: check.diff_commit.clone(),
        diff_hash: check.diff_hash.clone(),
        diff_paths: check
            .diff_paths
            .iter()
            .map(|p| crate::crew::redact(p))
            .collect(),
        awaiting_approval: check.state == EscapeCheckState::Writing
            && check.diff_commit.is_some()
            && check.approved_commit.is_none(),
        approved: check.approved_commit.is_some()
            && check.approved_commit == check.diff_commit
            && check.approved_hash == check.diff_hash,
        line: line(check),
        proposed_unix: check.proposed_unix,
        updated_unix: check.updated_unix,
    }
}

pub(super) fn answer(escape: &EscapeRecord, check: &EscapeCheckRecord) -> wire::EscapeCheckAnswer {
    wire::EscapeCheckAnswer {
        escape: row_wire(escape),
        check: check_wire(check),
    }
}

/// A `git rev-parse` of `rev` as a commit in `repo`: its full id, or `None` when it is not one.
pub(super) async fn commit_of(repo: &Path, rev: &str) -> Option<String> {
    if !is_hex(rev, 7) {
        return None;
    }
    let out = git_hardened(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{rev}^{{commit}}"),
        ],
    )
    .await
    .ok()?;
    let id = String::from_utf8_lossy(&out).trim().to_owned();
    is_hex(&id, 40).then_some(id)
}

/// The worker's committed change, read from git and judged against the test-file rule ([`check_paths`]): the new files and their
/// bytes, or the plain reason the change is refused. Only added test files, the proposed one among them, nothing else; an error only
/// when git could not be used.
pub(crate) async fn escape_check_change(
    repo: &Path,
    base: &str,
    commit: &str,
    wanted: &str,
) -> Result<std::result::Result<Vec<(String, Vec<u8>)>, String>> {
    let raw = git_hardened_capped(
        repo,
        &[
            "diff",
            "--raw",
            "-z",
            "--no-renames",
            "--no-abbrev",
            base,
            commit,
        ],
        64 * 1024,
    )
    .await?;
    let changes: Vec<Change> = match check_paths::parse_raw(&raw) {
        Ok(changes) => changes,
        Err(why) => return Ok(Err(why)),
    };
    let paths = match check_paths::judge(&changes, wanted) {
        Ok(paths) => paths,
        Err(why) => return Ok(Err(why)),
    };
    let mut files = Vec::new();
    for path in paths {
        let blob = git_hardened_capped(
            repo,
            &["cat-file", "blob", &format!("{commit}:{path}")],
            FILE_MAX,
        )
        .await;
        match blob {
            Ok(bytes) => files.push((path, bytes)),
            Err(_) => return Ok(Err(format!("{path} could not be read or is over 256 KiB."))),
        }
    }
    Ok(Ok(files))
}

impl Core {
    pub(super) fn check_scope(&self, project: &str, id: &str) -> Result<()> {
        self.crew_preview_only()?;
        valid_id(project)?;
        valid_id(id)?;
        self.store.project(project)?;
        Ok(())
    }

    pub(super) fn check_escape(&self, project: &str, id: &str) -> Result<EscapeRecord> {
        self.store
            .crew_escape(id)?
            .filter(|escape| escape.project_id == project)
            .ok_or_else(|| CoreError::NotFound("escape".into()))
    }

    pub(super) fn check_of(&self, id: &str) -> Result<EscapeCheckRecord> {
        self.store
            .crew_escape_check(id)?
            .ok_or_else(|| CoreError::NotFound("check".into()))
    }

    pub(super) fn check_answer(&self, project: &str, id: &str) -> Result<wire::EscapeCheckAnswer> {
        Ok(answer(
            &self.check_escape(project, id)?,
            &self.check_of(id)?,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::driver::{acquire_drive, release_or_rerun_drive};

    #[test]
    fn concurrent_drive_trigger_during_cleanup_schedules_rerun_instead_of_dropping() {
        let id = format!("esc-race-{}", crate::util::new_id());
        let first = acquire_drive(&id).expect("first driver acquires ownership");
        // An approval trigger lands before the first pass releases ownership.
        assert!(
            acquire_drive(&id).is_none(),
            "second driver records pending rerun instead of running concurrently"
        );
        let second = release_or_rerun_drive(&id)
            .expect("first driver must re-run immediately with a fresh token");
        assert!(!second.is_cancelled());
        first.cancel();
        assert!(!second.is_cancelled());
        // After the follow-up pass completes with no new trigger, ownership is released.
        assert!(release_or_rerun_drive(&id).is_none());
        assert!(acquire_drive(&id).is_some());
        assert!(release_or_rerun_drive(&id).is_none());
    }

    #[tokio::test]
    async fn transient_store_error_in_recheck_does_not_reject_valid_queued_merge() {
        use std::sync::Arc;

        use serde_json::json;

        use crate::crew::tests::support::harness::{Turn, brief, key, world};

        let w = world(true, Arc::new(|_, _| Turn::Hang)).await;
        let (started, is_err) = w.start(brief(json!({})), key()).await;
        assert!(!is_err, "{started}");
        let task_id = started["task"].as_str().unwrap().to_owned();
        let entry = crate::store::MergeEntry {
            task_id: task_id.clone(),
            crew_id: w.lead.clone(),
            repo: w.core.store.thread(&w.lead).unwrap().cwd,
            branch: "main".into(),
            candidate: "1111111111111111111111111111111111111111".into(),
            state: "queued".into(),
            risk: "low".into(),
            reasons: json!([]),
            areas: Vec::new(),
            samples: Vec::new(),
            engine: "alpha".into(),
            files: 1,
            lines: 10,
            mode: "review".into(),
            note: None,
            released: false,
            queued_unix: 1_000,
        };
        w.core.store.add_merge_entry(&entry).unwrap();

        // Simulate transient SQLite error reading `crew_escape_checks`.
        rusqlite::Connection::open(w.core.config.data_dir.join("orbyn.sqlite3"))
            .unwrap()
            .execute_batch("DROP TABLE crew_escape_checks")
            .unwrap();

        assert!(w.core.check_is_proven("esc-1", &task_id).is_err());
        assert!(!w.core.recheck_queued_escape_check("esc-1", &task_id));
        let queued = w.core.store.merge_entry(&task_id).unwrap().unwrap();
        assert_eq!(
            queued.state, "queued",
            "transient DB error must fail open to reconcile instead of rejecting the merge"
        );
    }
}
