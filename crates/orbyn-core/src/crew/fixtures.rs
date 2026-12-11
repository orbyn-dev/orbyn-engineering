//! Rows and a repository for the HTTP tests of `orbynd`, kept here because persistence and git belong to the core (docs/refactor.md).
//! Built only for tests (`test-support`).

use std::path::Path;

use orbyn_contracts::{Project, Run, Thread, Worktree};
use serde_json::json;

use crate::store::{
    Admission, CrewReview, ForgeMerge, ForgePhase, LessonEvidence, MergeEntry, MergeRecord,
    NewProject, NewThread,
};

/// A merge that reached `branch` in `repo`, with `text` in each free-text field.
pub fn merge_record(task: &str, repo: &str, branch: &str, text: &str) -> MergeRecord {
    MergeRecord {
        id: 0,
        task_id: task.to_owned(),
        crew_id: "crew-1".to_owned(),
        repo: repo.to_owned(),
        branch: branch.to_owned(),
        before_commit: "a".repeat(40),
        merge_commit: "b".repeat(40),
        candidate: "c".repeat(40),
        risk: "high".to_owned(),
        reasons: json!(["touches CI", text]),
        areas: vec!["src/app".to_owned()],
        engine: "claude".to_owned(),
        mode: "full".to_owned(),
        files: 3,
        lines: 30,
        proof: json!({ "cost": null, "task_checks": [], "note": text }),
        not_verified: json!([text]),
        merged_unix: crate::util::unix_now(),
        due_unix: None,
        review_state: "waiting".to_owned(),
        comment: None,
        watch: "unknown".to_owned(),
        reverted_commit: None,
        reverted_reason: None,
        needs_person: None,
    }
}

/// A queue entry waiting for a person, with `text` in each free-text field.
pub fn merge_entry(task: &str, repo: &str, text: &str) -> MergeEntry {
    MergeEntry {
        task_id: task.to_owned(),
        crew_id: "crew-1".to_owned(),
        repo: repo.to_owned(),
        branch: "main".to_owned(),
        candidate: "c".repeat(40),
        state: "waiting".to_owned(),
        risk: "high".to_owned(),
        reasons: json!([text]),
        areas: vec!["src".to_owned()],
        samples: vec![text.to_owned()],
        engine: "claude".to_owned(),
        files: 1,
        lines: 1,
        mode: "full".to_owned(),
        note: Some(text.to_owned()),
        released: false,
        queued_unix: 1,
    }
}

/// A queued forge merge waiting on a person, as the pipeline leaves it: the entry `blocked`, the intent `needs_person` with no PR.
/// Returns the intent's revision, the token a person's answer names. The task must exist.
pub fn forge_needs_person(core: &crate::Core, task: &str, repo: &str, why: &str) -> i64 {
    let mut entry = merge_entry(task, repo, why);
    entry.state = "blocked".to_owned();
    core.store.add_merge_entry(&entry).unwrap();
    let mut intent = ForgeMerge {
        task_id: task.to_owned(),
        repo: repo.to_owned(),
        remote: "owned-fixture".to_owned(),
        branch: "main".to_owned(),
        source: "crew/fixture".to_owned(),
        candidate: entry.candidate.clone(),
        base: "b".repeat(40),
        combined: None,
        pull: None,
        phase: ForgePhase::Prepared,
        merge_commit: None,
        evidence: Vec::new(),
        note: None,
        merge_sent: false,
        pull_url: None,
        revision: 0,
    };
    core.store.add_crew_forge_merge(&intent).unwrap();
    intent.phase = ForgePhase::NeedsPerson;
    intent.note = Some(why.to_owned());
    core.store.save_crew_forge_merge(&mut intent).unwrap();
    intent.revision
}

/// Runs git in `repo` as a fixed test identity and returns its trimmed output; a failure panics.
pub fn git(repo: &Path, args: &[&str]) -> String {
    std::fs::create_dir_all(repo).expect("a folder for the repository");
    let out = std::process::Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .current_dir(repo)
        .output()
        .expect("git runs");
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// Gives a stored task a worker thread and a checkout, as a running task has, and holds `command` for the person as the
/// chain's denial would. Returns the hold's id. For the HTTP tests of the person's answers to a held command.
pub fn hold_command(core: &crate::Core, task_id: &str, checkout: &Path, command: &str) -> String {
    use crate::governance::approvals::ActionAsk;
    core.store
        .add_crew_run(task_id, "lead-thread", "member-01")
        .unwrap();
    let worker = format!("worker-{task_id}");
    core.store
        .set_crew_worker(task_id, &worker, &checkout.to_string_lossy(), None)
        .unwrap();
    let task = core.store.crew_task(task_id).unwrap().unwrap();
    let ask = ActionAsk {
        kind: orbyn_contracts::ActionKind::Command,
        target: command.to_owned(),
        summary: "A request from the worker.".to_owned(),
        detail: json!({ "command": command }),
        paths: Vec::new(),
    };
    core.held_make(
        &task,
        &worker,
        &ask,
        "The lead said no.",
        &[],
        crate::util::unix_now(),
    )
    .expect("a held command")
}

/// A live project at `path`, as a background crew's repository. Returns its id.
pub fn add_project(core: &crate::Core, path: &str) -> String {
    core.store
        .add_project(crate::store::NewProject {
            path,
            name: "project",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap()
        .id
}

/// Three active escape lessons under `area`, each carrying `evidence`, then one open proposal through the core's own
/// maker. Returns the proposal's id; its generated skill name is `crew-escape-<area>`. The dev-only seed uses the same
/// store writer (`Store::write_escape_lessons`).
pub fn skill_proposal(core: &crate::Core, project: &str, area: &str, evidence: &[&str]) -> String {
    let evidence: Vec<LessonEvidence> = evidence
        .iter()
        .map(|id| LessonEvidence {
            kind: "escape".to_owned(),
            id: (*id).to_owned(),
        })
        .collect();
    let lessons: Vec<(String, Vec<LessonEvidence>)> = [
        "The first escape.",
        "The second escape.",
        "The third escape.",
    ]
    .into_iter()
    .map(|text| (text.to_owned(), evidence.clone()))
    .collect();
    let written = core
        .store
        .write_escape_lessons(project, area, &lessons, None)
        .expect("three escape lessons with no fingerprint are written");
    core.learn_skill_proposals(project);
    let sources: Vec<String> = written.into_iter().map(|lesson| lesson.id).collect();
    core.store
        .skill_proposals(project)
        .unwrap()
        .into_iter()
        .find(|proposal| sources.iter().any(|id| proposal.lessons.contains(id)))
        .expect("the group made one proposal")
        .id
}

/// The actions of the audit rows that start with `prefix`, oldest first.
pub fn audit_actions(core: &crate::Core, prefix: &str) -> Vec<String> {
    let mut rows = core.store.list_audit(None, 500).unwrap();
    rows.reverse();
    rows.into_iter()
        .map(|row| row.action)
        .filter(|action| action.starts_with(prefix))
        .collect()
}

/// The breaker's record that `area` of `project` was lowered from Full to On, as `record_area_change` writes it.
pub fn lower_area(core: &crate::Core, project: &str, area: &str, at: i64) {
    use crate::store::{AreaChange, AreaWrite};
    core.store
        .record_area_change(&AreaWrite {
            project_id: project,
            area,
            kind: "demoted",
            from_mode: Some("full"),
            to_mode: Some("on"),
            decided_by: "breaker",
            cause: "fixture",
            record: &json!({ "merges": 10, "reverts": 1, "window_days": 30, "escapes": 0 }),
            at,
            change: AreaChange::Demote {
                trip_reason: json!({ "merges": 10, "reverts": 1 }),
                recovery_since: at,
            },
        })
        .unwrap();
}

/// The breaker's record that `area` of `project` earned Full (`follows`), as `record_area_change` writes it.
pub fn promote_area(core: &crate::Core, project: &str, area: &str, at: i64) {
    use crate::store::{AreaChange, AreaWrite};
    core.store
        .record_area_change(&AreaWrite {
            project_id: project,
            area,
            kind: "promoted",
            from_mode: Some("on"),
            to_mode: Some("full"),
            decided_by: "breaker",
            cause: "fixture:promote",
            record: &json!({ "merges": 10, "reverts": 0, "window_days": 30, "escapes": 0 }),
            at,
            change: AreaChange::Promote,
        })
        .unwrap();
}

/// Stores a refused Crew-started start as the capacity hook would (`kind` is `comment_fix`, `review_fix`, `escape_check` or
/// `background`), and marks it started at `started` when given. For route tests.
pub fn held_start(
    core: &crate::Core,
    project: &str,
    kind: &str,
    key: &str,
    (waiting, limit, seen): (u32, u32, i64),
    started: Option<i64>,
) {
    let kind = super::capacity::PausedKind::parse(kind).expect("a known kind");
    core.store
        .record_paused_start(project, kind, key, waiting, limit, seen)
        .unwrap();
    if let Some(at) = started {
        core.store
            .mark_paused_start_started(project, kind, key, at)
            .unwrap();
    }
}

/// A live project at `path` named `name`, `is_git` as given, and the row it was stored as (its id and path are what a route
/// test goes on to use).
pub fn project(core: &crate::Core, path: &str, name: &str, is_git: bool) -> Project {
    core.store
        .add_project(NewProject {
            path,
            name,
            is_git,
            managed: false,
            scratch: false,
        })
        .unwrap()
}

/// What a route test varies when it stores a thread; everything else is a lead's row.
pub struct ThreadSeed<'a> {
    pub project_id: &'a str,
    pub title: &'a str,
    pub engine: &'a str,
    pub cwd: &'a str,
    /// The worktree a worker writes in, which a lead does not have.
    pub worktree: Option<Worktree>,
    /// The lead a worker answers to.
    pub parent_thread_id: Option<&'a str>,
}

impl<'a> ThreadSeed<'a> {
    /// A thread with no worktree and no parent: a lead, or a lane's reviewer.
    pub fn new(project_id: &'a str, title: &'a str, engine: &'a str, cwd: &'a str) -> Self {
        Self {
            project_id,
            title,
            engine,
            cwd,
            worktree: None,
            parent_thread_id: None,
        }
    }
}

/// Stores the thread `seed` names, and returns its row.
pub fn thread(core: &crate::Core, seed: ThreadSeed<'_>) -> Thread {
    core.store
        .create_thread(NewThread {
            project_id: seed.project_id.to_owned(),
            title: seed.title.to_owned(),
            engine: seed.engine.to_owned(),
            model: None,
            cwd: seed.cwd.to_owned(),
            worktree: seed.worktree,
            skill_profile: None,
            parent_thread_id: seed.parent_thread_id.map(str::to_owned),
            relation: None,
            scratch: false,
        })
        .unwrap()
}

/// `lane`'s first-round review of `subject_id` by the task `task_id`, at `commit`: the row a reviewer's task holds before its
/// finding is written.
pub fn review(core: &crate::Core, task_id: &str, subject_id: &str, lane: &str, commit: &str) {
    core.store
        .add_crew_review(&CrewReview {
            task_id: task_id.to_owned(),
            subject_id: subject_id.to_owned(),
            lane: lane.to_owned(),
            role: "review".to_owned(),
            round: 1,
            commit: commit.to_owned(),
            check_of: None,
        })
        .unwrap();
}

/// A prepared forge intent that published pull request `pull` (at `pull_url` when the forge named one) for `task` in `repo`.
pub fn forge_merge(core: &crate::Core, task: &str, repo: &str, pull: u64, pull_url: Option<&str>) {
    core.store
        .add_crew_forge_merge(&ForgeMerge {
            task_id: task.to_owned(),
            repo: repo.to_owned(),
            remote: "origin".to_owned(),
            branch: "main".to_owned(),
            source: "crew/task-1".to_owned(),
            candidate: "a".repeat(40),
            base: "b".repeat(40),
            combined: None,
            pull: Some(pull),
            phase: ForgePhase::Prepared,
            merge_commit: None,
            evidence: Vec::new(),
            note: None,
            merge_sent: false,
            pull_url: pull_url.map(str::to_owned),
            revision: 0,
        })
        .unwrap();
}

/// Admits an engine run of `thread_id` with `prompt` by `actor`, before anything marks it starting: the run a usage view reads.
/// Returns its row.
pub fn admit_run(core: &crate::Core, thread_id: &str, prompt: &str, actor: &str) -> Run {
    core.store
        .admit_run(Admission {
            thread_id,
            prompt,
            actor,
        })
        .unwrap()
}
