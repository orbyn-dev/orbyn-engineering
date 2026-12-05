//! A person's proof of a task's checks on its pull request's current head (frame `runpage-stale`): a real `Core`, real git
//! repositories (the lead's, a bare remote and the task's own checkout) and a fake forge reply. The pull request is published
//! through the real forge lane; a person's later push to its branch is a real commit in the remote. Nothing here is faked about the
//! run: the key's commands run in a checkout of the new head, and what the tests read back is what the verifier wrote.

use std::path::Path;
use std::sync::Arc;
use std::sync::Mutex;

use orbyn_contracts::ActionKind;
use serde_json::{Value, json};

use super::autopilot_merge::gitq;
use super::autopilot_support::{request, words};
use super::forge_merge::{NOW, RemoteState, Setup, fake};
use super::harness::{Turn, brief, report, world_forge};
use super::review_support::commit_all;
use crate::crew::MergeTarget;
use crate::crew::fixtures::audit_actions;
use crate::crew::prove_head::{MIN_GAP_SECS, PROOF_MAX, tests_panic};
use crate::error::CoreError;
use crate::source_control::forge::with_crew_fixture;
use crate::store::ProofOutcome;
use crate::testing::{TempDir, run_git};

const INTENT: &str = "crew.task.prove_head";
const DONE: &str = "crew.task.prove_head_done";
const FAILED: &str = "crew.task.prove_head_failed";

/// The worker writes `src/feature.txt`; the key's one check passes while that file says it was implemented.
fn key_reads_feature() -> Value {
    json!({
        "checks": [{ "id": "chk-feature", "kind": "command",
            "params": { "run": "grep -rq implemented . --exclude-dir=.git --exclude-dir=.orbyn" },
            "proves": "The feature file says it was implemented." }],
        "protected_paths": ["tests/**"]
    })
}

/// A passed task whose forge lane has published pull request 7 and waits for CI, with the fake forge for it.
async fn published() -> (Setup, Arc<Mutex<RemoteState>>, super::forge_merge::Fake) {
    published_with(key_reads_feature()).await
}

async fn published_with(key: Value) -> (Setup, Arc<Mutex<RemoteState>>, super::forge_merge::Fake) {
    let w = world_forge(Arc::new(|turn, repo| {
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::write(
            repo.join("src/feature.txt"),
            format!("implemented {turn}\n"),
        )
        .unwrap();
        commit_all(repo, "feature");
        Turn::Report(report("done"))
    }))
    .await;
    std::fs::create_dir_all(w.repo.join(".orbyn")).unwrap();
    std::fs::write(
        w.repo.join(".orbyn/crew.json"),
        r#"{"checks":[{"run":"echo repository-check"}]}"#,
    )
    .unwrap();
    commit_all(&w.repo, "repository checks");
    let branch = gitq(&w.repo, &["branch", "--show-current"]).await;
    let remote = TempDir::new();
    run_git(remote.path(), &["init", "--bare", "-q"]);
    run_git(
        &w.repo,
        &["remote", "add", "origin", &remote.path().to_string_lossy()],
    );
    run_git(
        &w.repo,
        &["push", "-q", "origin", &format!("HEAD:refs/heads/{branch}")],
    );
    let target = MergeTarget {
        repo: w.repo.clone(),
        branch,
        owed: Some(Vec::new()),
    };
    let (answer, error) = w
        .start(
            brief(json!({ "files": [{ "path": "src/**", "mode": "write" }],
                "outcome": "Implement a small feature." })),
            key,
        )
        .await;
    assert!(!error, "{answer}");
    let task = answer["task"].as_str().unwrap().to_owned();
    w.until_state(&task, "passed").await;
    let s = Setup {
        w,
        remote,
        target,
        task,
    };
    let (state, fixture) = fake(&s).await;
    state.lock().unwrap().pending = true;
    with_crew_fixture(fixture.clone(), async {
        s.w.core
            .crew_queue_forge_merge(&s.task, &s.target, NOW)
            .await
            .unwrap();
        let out =
            s.w.core
                .crew_process_forge_merges(&s.target, NOW)
                .await
                .unwrap();
        eprintln!("PROCESS {out:?}");
    })
    .await;
    let intent = s.w.core.store.crew_forge_merge(&s.task).unwrap().unwrap();
    assert_eq!(
        intent.pull,
        Some(7),
        "the pull request was published {intent:?}"
    );
    (s, state, fixture)
}

/// A person pushes one more commit to the pull request's branch, as an edit to a clone of the remote, and the forge now reports it
/// as the head. Answers the new head.
async fn push_new_head(
    s: &Setup,
    state: &Arc<Mutex<RemoteState>>,
    edit: impl FnOnce(&Path),
) -> String {
    let source = state.lock().unwrap().source.clone();
    let clone = TempDir::new();
    run_git(
        clone.path(),
        &["clone", "-q", &s.remote.path().to_string_lossy(), "."],
    );
    run_git(
        clone.path(),
        &["checkout", "-q", "-b", "next", &format!("origin/{source}")],
    );
    edit(clone.path());
    commit_all(clone.path(), "more");
    run_git(
        clone.path(),
        &["push", "-q", "origin", &format!("HEAD:refs/heads/{source}")],
    );
    let head = gitq(clone.path(), &["rev-parse", "HEAD"]).await;
    state.lock().unwrap().head = head.clone();
    head
}

/// A new head that leaves the key's file alone and adds another.
async fn adds_a_file(s: &Setup, state: &Arc<Mutex<RemoteState>>) -> String {
    push_new_head(s, state, |dir| {
        std::fs::write(dir.join("src/more.txt"), "more\n").unwrap();
    })
    .await
}

/// A new head that takes the key's file away.
async fn removes_the_file(s: &Setup, state: &Arc<Mutex<RemoteState>>) -> String {
    push_new_head(s, state, |dir| {
        std::fs::remove_file(dir.join("src/feature.txt")).unwrap();
    })
    .await
}

fn proofs_audit(s: &Setup) -> Vec<String> {
    audit_actions(&s.w.core, "crew.task.prove")
}

fn scratch_left(s: &Setup) -> usize {
    std::fs::read_dir(s.w.core.config.data_dir.join("crew-proof"))
        .map(|dir| dir.count())
        .unwrap_or(0)
}

/// Puts a fixture task under the world's own lead thread, so its project is the world's trusted one.
fn under_the_worlds_lead(s: &Setup, task: &str) {
    let lead =
        s.w.core
            .store
            .crew_run(&s.task)
            .unwrap()
            .unwrap()
            .lead_thread_id;
    s.w.core
        .store
        .reader()
        .execute(
            "UPDATE crew_runs SET lead_thread_id = ?1 WHERE task_id = ?2",
            [&lead, task],
        )
        .unwrap();
}

#[tokio::test]
async fn runpage_stale_the_checks_run_on_the_pull_requests_new_head_and_the_proof_is_keyed_to_it() {
    let (s, state, fixture) = published().await;
    let core = &s.w.core;
    let candidate = core
        .store
        .crew_forge_merge(&s.task)
        .unwrap()
        .unwrap()
        .candidate;
    let head = adds_a_file(&s, &state).await;
    assert_ne!(head, candidate);
    let own = core
        .store
        .crew_run(&s.task)
        .unwrap()
        .unwrap()
        .worktree
        .unwrap();
    let before = (
        core.store.crew_evidence(&s.task).unwrap().len(),
        core.store.crew_gates(&s.task).unwrap().len(),
        gitq(Path::new(&own), &["rev-parse", "HEAD"]).await,
    );

    let done = with_crew_fixture(fixture, core.crew_prove_head(&s.task, "user"))
        .await
        .unwrap();

    assert_eq!(
        (done.task.as_str(), done.pull, done.head.as_str()),
        (s.task.as_str(), 7, head.as_str())
    );
    assert_eq!(
        (
            done.total,
            done.ran,
            done.passed,
            done.refused,
            done.skipped
        ),
        (2, 2, 2, 0, 0)
    );
    assert_eq!(done.gate, orbyn_contracts::CrewRerunGate::Pass);
    // The Evidence is the proof's own, keyed to the head it ran on.
    let proof = core.store.crew_head_proof(&s.task).unwrap().unwrap();
    assert_eq!(
        (proof.head.as_str(), proof.outcome),
        (head.as_str(), ProofOutcome::Passed)
    );
    assert_eq!(proof.evidence.len(), 2);
    assert_eq!(
        proof.evidence[0].commit.as_str(),
        head,
        "the check ran on the new head"
    );
    assert!(proof.evidence.iter().all(|e| e.commit.as_str() == head));
    assert_eq!(
        core.store
            .crew_head_proof_at(&s.task, &head)
            .unwrap()
            .unwrap()
            .head,
        head
    );
    assert!(
        core.store
            .crew_head_proof_at(&s.task, &candidate)
            .unwrap()
            .is_none()
    );
    // Review and the merge proof count the task's own rows: none was added, the state is the task's, and its checkout was not moved.
    assert_eq!(core.store.crew_evidence(&s.task).unwrap().len(), before.0);
    assert_eq!(core.store.crew_gates(&s.task).unwrap().len(), before.1);
    assert_eq!(
        gitq(Path::new(&own), &["rev-parse", "HEAD"]).await,
        before.2
    );
    assert_eq!(s.w.task(&s.task).state, "passed");
    assert_eq!(scratch_left(&s), 0, "the checkout of the head is removed");
    assert_eq!(proofs_audit(&s), [INTENT, DONE]);
    assert!(
        core.store
            .crew_run(&s.task)
            .unwrap()
            .unwrap()
            .verifying_since
            .is_none()
    );
}

#[tokio::test]
async fn runpage_stale_a_check_that_fails_on_the_new_head_stores_a_failed_proof() {
    let (s, state, fixture) = published().await;
    let head = removes_the_file(&s, &state).await;

    let done = with_crew_fixture(fixture, s.w.core.crew_prove_head(&s.task, "user"))
        .await
        .unwrap();

    assert_eq!(done.gate, orbyn_contracts::CrewRerunGate::Fail);
    assert_eq!((done.ran, done.passed), (2, 1));
    let proof = s.w.core.store.crew_head_proof(&s.task).unwrap().unwrap();
    assert_eq!(
        (proof.head.as_str(), proof.outcome),
        (head.as_str(), ProofOutcome::Failed)
    );
    assert_eq!(
        s.w.task(&s.task).state,
        "passed",
        "a failed proof changes no state"
    );
}

#[tokio::test]
async fn runpage_stale_the_run_read_carries_the_stored_proof_and_asks_the_forge_nothing() {
    let (s, state, fixture) = published().await;
    let core = &s.w.core;
    let before = core.crew_flow_run(&s.task).unwrap();
    assert!(
        before.pull.as_ref().unwrap().proof.is_none(),
        "no proof until one ran"
    );
    let head = adds_a_file(&s, &state).await;
    with_crew_fixture(fixture, core.crew_prove_head(&s.task, "user"))
        .await
        .unwrap();

    // No forge fixture is installed here: the read answers from the store alone, so it could not ask the forge.
    let read = core.crew_flow_run(&s.task).unwrap();
    let pull = read.pull.unwrap();
    let proof = pull.proof.expect("the proof the person stored");
    assert_eq!(
        (proof.head.as_str(), proof.outcome.as_str()),
        (head.as_str(), "passed")
    );
    assert_eq!(proof.checks.len(), 2);
    assert!(
        proof
            .checks
            .iter()
            .all(|c| c.outcome == "pass" && c.commit == head)
    );
    assert!(
        proof
            .checks
            .iter()
            .any(|c| c.label == "grep -rq implemented . --exclude-dir=.git --exclude-dir=.orbyn"),
        "a final task shows its check's command"
    );
    assert_ne!(
        Some(proof.head),
        pull.head,
        "the published head is the run's own and is not replaced"
    );
    // The run's own checks are the task's, not the proof's.
    assert_eq!(read.checks.len(), before.checks.len());
    assert_ne!(read.checks[0].commit, head);
}

#[tokio::test]
async fn runpage_stale_a_proof_covers_the_head_it_ran_on_and_not_a_later_one() {
    let (s, state, fixture) = published().await;
    let core = &s.w.core;
    let first = adds_a_file(&s, &state).await;
    with_crew_fixture(fixture.clone(), async {
        core.prove_within(&s.task, "user", PROOF_MAX, 0)
            .await
            .unwrap()
    })
    .await;
    let second = push_new_head(&s, &state, |dir| {
        std::fs::write(dir.join("src/again.txt"), "again\n").unwrap();
    })
    .await;
    assert_ne!(first, second);
    assert!(
        core.store
            .crew_head_proof_at(&s.task, &second)
            .unwrap()
            .is_none()
    );
    assert_eq!(
        core.store.crew_head_proof(&s.task).unwrap().unwrap().head,
        first,
        "the read still names the head the proof covers, which the page compares with the pull request's"
    );
    with_crew_fixture(fixture.clone(), async {
        core.prove_within(&s.task, "user", PROOF_MAX, 0)
            .await
            .unwrap()
    })
    .await;
    assert_eq!(
        core.store.crew_head_proof(&s.task).unwrap().unwrap().head,
        second
    );
    // The same head again replaces its row rather than adding one.
    with_crew_fixture(fixture, async {
        core.prove_within(&s.task, "user", PROOF_MAX, 0)
            .await
            .unwrap()
    })
    .await;
    let rows: i64 = core
        .store
        .reader()
        .query_row("SELECT COUNT(*) FROM crew_head_proofs", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(rows, 2);
}

#[tokio::test]
async fn runpage_stale_a_pull_request_that_is_not_open_has_no_head_to_prove() {
    let (s, state, fixture) = published().await;
    adds_a_file(&s, &state).await;
    state.lock().unwrap().closed = true;

    let error = with_crew_fixture(fixture, s.w.core.crew_prove_head(&s.task, "user"))
        .await
        .unwrap_err();

    assert_eq!(
        (error.code(), error.status()),
        ("task_busy", 409),
        "{error}"
    );
    assert!(s.w.core.store.crew_head_proof(&s.task).unwrap().is_none());
    assert_eq!(proofs_audit(&s), [INTENT, FAILED]);
    assert!(
        s.w.core
            .store
            .crew_run(&s.task)
            .unwrap()
            .unwrap()
            .verifying_since
            .is_none(),
        "the claim is let go"
    );
    assert_eq!(scratch_left(&s), 0);
}

#[tokio::test]
async fn runpage_stale_a_task_with_no_pull_request_or_not_passed_is_refused_before_anything_runs() {
    let (s, _state, _fixture) = published().await;
    let core = &s.w.core;
    // A task with no forge intent.
    let dir = s.w._dir.path().join("plain");
    std::fs::create_dir_all(&dir).unwrap();
    run_git(&dir, &["init", "-q"]);
    let bare = crate::crew::rerun::fixtures::task_in(core, &dir, &["exit 0"], "passed").await;
    under_the_worlds_lead(&s, &bare);
    let error = core.crew_prove_head(&bare, "user").await.unwrap_err();
    assert_eq!(
        (error.code(), error.status()),
        ("unsupported", 422),
        "{error}"
    );
    // An intent on a task that is still running.
    let running = crate::crew::rerun::fixtures::task_in(core, &dir, &["exit 0"], "running").await;
    under_the_worlds_lead(&s, &running);
    let mut intent = core.store.crew_forge_merge(&s.task).unwrap().unwrap();
    intent.task_id = running.clone();
    intent.pull = Some(8);
    intent.phase = crate::store::ForgePhase::Prepared;
    intent.combined = None;
    intent.evidence = Vec::new();
    intent.revision = 0;
    core.store.add_crew_forge_merge(&intent).unwrap();
    let error = core.crew_prove_head(&running, "user").await.unwrap_err();
    assert_eq!(
        (error.code(), error.status()),
        ("task_busy", 409),
        "{error}"
    );
    // An unknown task.
    let error = core
        .crew_prove_head("no-such-task", "user")
        .await
        .unwrap_err();
    assert_eq!(error.status(), 404);
    assert!(proofs_audit(&s).is_empty(), "a refused request wrote a row");
}

#[tokio::test]
async fn runpage_stale_a_second_proof_inside_the_gap_waits_and_one_that_panics_frees_the_claim() {
    let (s, state, fixture) = published().await;
    let core = &s.w.core;
    adds_a_file(&s, &state).await;
    with_crew_fixture(fixture.clone(), async {
        core.crew_prove_head(&s.task, "user").await.unwrap();
        let error = core.crew_prove_head(&s.task, "user").await.unwrap_err();
        assert_eq!(error.code(), "task_busy", "{error}");
        assert!(error.to_string().contains("Try again in"), "{error}");
        assert_eq!(MIN_GAP_SECS, 10);
        tests_panic::arm(&s.task);
        let error = core
            .prove_within(&s.task, "user", PROOF_MAX, 0)
            .await
            .unwrap_err();
        assert!(matches!(error, CoreError::Internal(_)), "{error}");
    })
    .await;
    assert!(
        core.store
            .crew_run(&s.task)
            .unwrap()
            .unwrap()
            .verifying_since
            .is_none()
    );
    assert_eq!(proofs_audit(&s), [INTENT, DONE, INTENT, FAILED]);
}

#[tokio::test]
async fn runpage_stale_a_command_the_screen_refuses_is_not_run_and_keeps_the_proof_from_passing() {
    let outside = TempDir::new();
    let key = json!({
        "checks": [
            { "id": "chk-feature", "kind": "command",
              "params": { "run": "grep -rq implemented . --exclude-dir=.git --exclude-dir=.orbyn" }, "proves": "The feature file says it was implemented." },
            { "id": "chk-refused", "kind": "command",
              "params": { "run": format!("rm -rf {}", outside.path().display()) }, "proves": "The command exits 0." }
        ],
        "protected_paths": ["tests/**"]
    });
    let (s, state, fixture) = published_with(key).await;
    let core = &s.w.core;
    // The live verification ran the key as written; what is checked now is whether the proof runs it again.
    std::fs::create_dir_all(outside.path()).unwrap();
    std::fs::write(outside.path().join("keep"), "keep").unwrap();
    let head = adds_a_file(&s, &state).await;

    let done = with_crew_fixture(fixture, core.crew_prove_head(&s.task, "user"))
        .await
        .unwrap();

    assert!(
        outside.path().join("keep").exists(),
        "the command outside the checkout ran"
    );
    assert_eq!(
        (done.total, done.ran, done.passed, done.refused),
        (3, 2, 2, 1)
    );
    assert_eq!(done.gate, orbyn_contracts::CrewRerunGate::Fail);
    assert_eq!(
        done.refused_checks.as_deref(),
        Some(&["chk-refused".to_owned()][..])
    );
    let proof = core.store.crew_head_proof(&s.task).unwrap().unwrap();
    assert_eq!((proof.head, proof.outcome), (head, ProofOutcome::Failed));
    let rows = serde_json::to_string(&core.store.list_audit(None, 500).unwrap()).unwrap();
    assert!(
        !rows.contains("rm -rf"),
        "a refused command was kept in the audit rows"
    );
}

#[tokio::test]
async fn runpage_stale_an_agents_request_to_the_route_is_refused_by_n1() {
    let (w, id) = super::autopilot_support::running().await;
    let target = format!("curl -X POST http://127.0.0.1:9/api/crew/tasks/{id}/prove-head");
    let verdict = request(&w, &id, ActionKind::Command, &target).await;
    assert!(words(&verdict).contains("N1"), "{}", words(&verdict));
    assert!(crate::crew::changes::changes_crew_state(
        "/api/crew/tasks/t-1/prove-head"
    ));
    assert!(
        crate::crew::changes::STATE_CHANGING.contains(&("POST", "/api/crew/tasks/{id}/prove-head"))
    );
}

/// Nothing the proof writes or makes exists after a refusal at the trust gate, and the forge was never asked.
fn assert_nothing_started(s: &Setup, error: &CoreError) {
    assert_eq!(
        (error.code(), error.status()),
        ("folder_untrusted", 403),
        "{error}"
    );
    assert!(proofs_audit(s).is_empty(), "an intent row was written");
    assert!(
        s.w.core
            .store
            .crew_run(&s.task)
            .unwrap()
            .unwrap()
            .verifying_since
            .is_none(),
        "the claim was set"
    );
    assert!(!s.w.core.config.data_dir.join("crew-proof").exists());
    assert!(s.w.core.store.crew_head_proof(&s.task).unwrap().is_none());
}

#[tokio::test]
async fn runpage_stale_an_untrusted_project_is_refused_before_anything_is_claimed_written_or_run() {
    let (s, state, fixture) = published().await;
    adds_a_file(&s, &state).await;
    let asked = state.lock().unwrap().pull_reads;
    s.w.core
        .store
        .reader()
        .execute_batch("UPDATE projects SET trusted = 0")
        .unwrap();

    let error = with_crew_fixture(fixture, s.w.core.crew_prove_head(&s.task, "user"))
        .await
        .unwrap_err();

    assert_nothing_started(&s, &error);
    assert_eq!(
        state.lock().unwrap().pull_reads,
        asked,
        "the forge was asked"
    );
}

#[tokio::test]
async fn runpage_stale_an_unknown_project_is_refused_the_same_way() {
    let (s, state, fixture) = published().await;
    adds_a_file(&s, &state).await;
    let asked = state.lock().unwrap().pull_reads;
    // The lead's thread is gone from the project's point of view: no project can be found for the task.
    s.w.core
        .store
        .reader()
        .execute_batch(
            "PRAGMA foreign_keys = OFF; UPDATE crew_runs SET lead_thread_id = 'no-such-thread'",
        )
        .unwrap();

    let error = with_crew_fixture(fixture, s.w.core.crew_prove_head(&s.task, "user"))
        .await
        .unwrap_err();

    assert_nothing_started(&s, &error);
    assert_eq!(
        state.lock().unwrap().pull_reads,
        asked,
        "the forge was asked"
    );
}
