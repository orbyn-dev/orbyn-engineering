//! Closed-task artifact retention, manual pruning, symlink safety, and Flow view consistency.

use std::sync::{Arc, LazyLock, Mutex};

use async_trait::async_trait;
use orbyn_contracts::{
    ArtifactKind, CrewId, CrewMember, CrewObject, CrewTimestamp, CrewToken,
    FlowArtifactPrunedReason, object_id,
};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::crew::browser::{BrowserHost, HostFailure, PageReport, PageRequest};
use crate::crew::tests::flow::run_page::built_noting;
use crate::crew::tests::review::support::arc;
use crate::crew::tests::support::harness::{Turn, brief, world};
use crate::crew::{DEFAULT_ARTIFACT_RETENTION_DAYS, Stamper};
use crate::error::CoreError;
use crate::store::{CrewFix, CrewReview};
#[cfg(unix)]
use crate::testing::TempDir;

fn png(shade: u8) -> Vec<u8> {
    let image = image::RgbaImage::from_pixel(2, 2, image::Rgba([shade, shade, shade, 255]));
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

static SHOT_PNG: LazyLock<Vec<u8>> = LazyLock::new(|| png(42));

struct FixedCapture(Mutex<Vec<u8>>);

#[async_trait]
impl BrowserHost for FixedCapture {
    async fn page(&self, _: PageRequest) -> Result<PageReport, HostFailure> {
        Ok(PageReport {
            status: 200,
            png: Some(self.0.lock().unwrap().clone()),
            ..PageReport::default()
        })
    }
}

fn host() -> Arc<dyn BrowserHost> {
    Arc::new(FixedCapture(Mutex::new(SHOT_PNG.clone())))
}

fn digest(bytes: &[u8]) -> String {
    crate::util::hex(&Sha256::digest(bytes))
}

fn age_task(w: &crate::crew::tests::support::harness::World, id: &str, days: i64) {
    let at = crate::util::format_unix(crate::util::unix_now() - days * 86_400);
    w.core
        .store
        .writer_for_test()
        .execute(
            "UPDATE crew_tasks SET updated_at = ?1 WHERE id = ?2",
            rusqlite::params![at, id],
        )
        .unwrap();
}

async fn until_passed(w: &crate::crew::tests::support::harness::World, id: &str) {
    w.until("task reaches a terminal state", |w| {
        matches!(
            w.task(id).state.as_str(),
            "passed" | "stopped" | "cancelled" | "needs_person"
        )
    })
    .await;
    let task = w.task(id);
    assert_eq!(task.state, "passed", "task {id} ended in {}", task.state);
}

fn seed_task_with_log(
    w: &crate::crew::tests::support::harness::World,
    crew_id: &str,
    label: &str,
    close: bool,
    log_bytes: &[u8],
) -> (String, std::path::PathBuf, String) {
    let stamper = Stamper {
        crew_id: CrewId::new(crew_id).unwrap(),
        engine: CrewToken::new("alpha").unwrap(),
        member: CrewMember::new("worker-1").unwrap(),
        now: CrewTimestamp::new("2026-10-01T00:00:00Z").unwrap(),
    };
    let b = stamper
        .brief(&json!({
            "kind": "implement",
            "outcome": format!("Seeded {label}"),
            "inputs": [],
            "files": [{ "path": "src/**", "mode": "write" }],
            "allowed_effects": ["read_repo", "write_leased", "run_checks"],
            "stop_when": ["Done."],
            "budget": { "turns": 10, "minutes": 10 }
        }))
        .unwrap();
    let k = stamper
        .answer_key(
            &json!({
                "checks": [{ "id": "chk-log", "kind": "command", "params": { "run": "true" }, "proves": "Runs." }],
                "protected_paths": []
            }),
            &b.id,
        )
        .unwrap();
    let run_id = format!("run-{label}");
    let task = w.core.store.create_crew_task(&b, &k, &run_id).unwrap();

    let hex = digest(log_bytes);
    let hash = format!("sha256:{hex}");
    let dir = w.core.crew_page_evidence_dir(&task.id);
    std::fs::create_dir_all(dir.join("objects")).unwrap();
    let blob = dir.join("objects").join(format!("{hex}.log"));
    std::fs::write(&blob, log_bytes).unwrap();

    let mut ev = json!({
        "v": 0,
        "type": "evidence",
        "id": "sha256:0000000000000000000000000000000000000000000000000000000000000000",
        "crew_id": crew_id,
        "author": { "role": "core", "engine": "orbyn" },
        "created_at": "2026-10-01T00:01:00Z",
        "run_id": run_id,
        "check": "chk-log",
        "command": "true",
        "outcome": "fail",
        "duration_ms": 1,
        "commit": "0000000000000000000000000000000000000000",
        "log_hash": hash,
        "excerpt": "log",
        "artifacts": [{ "kind": "log", "hash": hash, "name": "Check output" }],
        "proves": "Runs.",
        "does_not_prove": "Nothing."
    });
    ev["id"] = json!(object_id(&ev).unwrap().as_str());
    let ev_id = ev["id"].as_str().unwrap().to_owned();
    w.core
        .store
        .add_crew_object(&task.id, &CrewObject::parse(&ev).unwrap())
        .unwrap();

    w.core
        .store
        .move_crew_task(&task.id, "routed", None)
        .unwrap();
    w.core
        .store
        .move_crew_task(&task.id, "running", None)
        .unwrap();
    if close {
        w.core
            .store
            .move_crew_task(&task.id, "verifying", None)
            .unwrap();
        w.core.store.pass_crew_task(&task.id, &[ev_id]).unwrap();
    }
    (task.id, blob, hash)
}

#[tokio::test]
async fn closed_tasks_respect_30_day_retention_window_and_preserve_immutable_evidence() {
    let w = world(true, arc(|_, root| built_noting(root))).await;
    w.core.set_browser_host(Some(host()));

    // 1) Real completed task with screenshot + rerun/proof copies, aged 31 days -> eligible & pruned.
    let (reply, error) = w
        .start(
            brief(json!({ "engine": { "id": "alpha", "assigned_by": "person" } })),
            json!({
                "checks": [{
                    "id": "chk-shot",
                    "kind": "screenshot_only",
                    "params": { "url": "http://127.0.0.1:1/" },
                    "proves": "Page renders cleanly."
                }],
                "protected_paths": []
            }),
        )
        .await;
    assert!(!error, "{reply}");
    let old_closed = reply["task"].as_str().unwrap().to_owned();
    until_passed(&w, &old_closed).await;

    let hex = digest(&SHOT_PNG);
    let base_dir = w.core.crew_page_evidence_dir(&old_closed);
    let main_blob = base_dir.join("objects").join(format!("{hex}.png"));
    assert!(
        main_blob.is_file(),
        "main screenshot blob exists before prune"
    );

    let rerun_blob = base_dir
        .join("reruns")
        .join("objects")
        .join(format!("{hex}.log"));
    let proof_blob = base_dir
        .join("proofs")
        .join("objects")
        .join(format!("{hex}.png"));
    std::fs::create_dir_all(rerun_blob.parent().unwrap()).unwrap();
    std::fs::create_dir_all(proof_blob.parent().unwrap()).unwrap();
    std::fs::write(&rerun_blob, b"rerun log").unwrap();
    std::fs::write(&proof_blob, SHOT_PNG.as_slice()).unwrap();

    let crew_id = w.task(&old_closed).crew_id;

    // 2) Closed task aged 29 days -> NOT auto-pruned.
    let (recent_closed, recent_blob, _) =
        seed_task_with_log(&w, &crew_id, "recent-29d", true, b"recent log");

    // 3) Open (`running`) task aged 40 days -> NEVER pruned.
    let (open_id, open_blob, _) = seed_task_with_log(&w, &crew_id, "open-40d", false, b"open log");

    age_task(&w, &old_closed, 31);
    age_task(&w, &recent_closed, 29);
    age_task(&w, &open_id, 40);

    let pruned_count = w
        .core
        .prune_closed_crew_artifacts(DEFAULT_ARTIFACT_RETENTION_DAYS)
        .unwrap();
    assert_eq!(pruned_count, 1);

    assert!(!main_blob.exists(), "objects blob removed");
    assert!(!rerun_blob.exists(), "reruns/objects blob removed");
    assert!(!proof_blob.exists(), "proofs/objects blob removed");
    assert!(recent_blob.is_file(), "29-day closed task blob must stay");
    assert!(open_blob.is_file(), "open 40-day task blob must stay");

    let evidence = w.core.store.crew_evidence(&old_closed).unwrap();
    assert_eq!(evidence.len(), 1);
    assert_eq!(
        evidence[0].artifacts[0].hash.as_str(),
        format!("sha256:{hex}")
    );

    let view = w.core.crew_flow_task_artifacts(&old_closed).await.unwrap();
    let artifact = &view.checks[0].artifacts[0];
    assert_eq!(artifact.kind, ArtifactKind::Screenshot);
    assert_eq!(artifact.hash, format!("sha256:{hex}"));
    assert!(artifact.pruned_at.is_some());
    assert_eq!(
        artifact.pruned_reason,
        Some(FlowArtifactPrunedReason::Retention)
    );

    let recent_view = w
        .core
        .crew_flow_task_artifacts(&recent_closed)
        .await
        .unwrap();
    assert_eq!(recent_view.checks[0].artifacts[0].pruned_at, None);
    assert_eq!(recent_view.checks[0].artifacts[0].pruned_reason, None);

    // Audit row exists.
    let audit_count: i64 = w
        .core
        .store
        .reader()
        .query_row(
            "SELECT COUNT(*) FROM audit_events WHERE action = 'crew.artifact.prune' AND target = ?1",
            [&old_closed],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audit_count, 1);

    // Immutability trigger rejects UPDATE on crew_artifact_prunes.
    let update_err = w.core.store.writer_for_test().execute(
        "UPDATE crew_artifact_prunes SET pruned_reason = 'manual' WHERE task_id = ?1",
        [&old_closed],
    );
    assert!(
        update_err.is_err(),
        "crew_artifact_prunes must block UPDATE"
    );

    // Re-running sweep is idempotent.
    assert_eq!(
        w.core
            .prune_closed_crew_artifacts(DEFAULT_ARTIFACT_RETENTION_DAYS)
            .unwrap(),
        0
    );

    // Deleting from crew_tasks cascades cleanly without being blocked by the immutability trigger.
    w.core
        .store
        .writer_for_test()
        .execute("DELETE FROM crew_tasks WHERE id = ?1", [&old_closed])
        .unwrap();
    assert!(
        w.core
            .store
            .crew_pruned_artifacts(&old_closed)
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn open_live_task_is_refused_by_manual_and_auto_prune() {
    let w = world(true, arc(|_, _| Turn::Hang)).await;
    let (reply, err) = w
        .start(
            brief(json!({ "engine": { "id": "alpha", "assigned_by": "person" } })),
            json!({
                "checks": [{
                    "id": "chk-open",
                    "kind": "command",
                    "params": { "run": "true" },
                    "proves": "Open check."
                }],
                "protected_paths": []
            }),
        )
        .await;
    assert!(!err, "{reply}");
    let open_id = reply["task"].as_str().unwrap().to_owned();
    w.until("open task starts", |w| {
        matches!(
            w.task(&open_id).state.as_str(),
            "running" | "verifying" | "passed" | "stopped" | "needs_person"
        )
    })
    .await;
    assert_eq!(w.task(&open_id).state, "running");
    age_task(&w, &open_id, 40);

    assert_eq!(
        w.core
            .prune_closed_crew_artifacts(DEFAULT_ARTIFACT_RETENTION_DAYS)
            .unwrap(),
        0
    );
    assert!(matches!(
        w.core
            .prune_crew_task_artifacts(&open_id, FlowArtifactPrunedReason::Manual, "person"),
        Err(CoreError::Invalid(_))
    ));
}

#[tokio::test]
async fn manual_prune_is_idempotent_handles_linked_fixes_and_distinguishes_no_artifacts() {
    let w = world(true, arc(|_, root| built_noting(root))).await;

    // Task A: closed with NO artifacts.
    let (reply_empty, err_empty) = w
        .start(
            brief(json!({ "engine": { "id": "alpha", "assigned_by": "person" }, "outcome": "No artifacts" })),
            json!({
                "checks": [{
                    "id": "chk-pass",
                    "kind": "command",
                    "params": { "run": "true" },
                    "proves": "Command passes with no log artifact."
                }],
                "protected_paths": []
            }),
        )
        .await;
    assert!(!err_empty, "{reply_empty}");
    let no_artifact_task = reply_empty["task"].as_str().unwrap().to_owned();
    until_passed(&w, &no_artifact_task).await;

    // Pruning a closed task with no artifacts returns Ok(0), and Flow still shows empty artifacts (distinct from pruned).
    assert_eq!(
        w.core
            .prune_crew_task_artifacts(
                &no_artifact_task,
                FlowArtifactPrunedReason::Manual,
                "person"
            )
            .unwrap(),
        0
    );
    let empty_view = w
        .core
        .crew_flow_task_artifacts(&no_artifact_task)
        .await
        .unwrap();
    assert!(empty_view.checks[0].artifacts.is_empty());

    // Task B: closed work task linked to a closed fix task holding log evidence.
    let work_id = no_artifact_task.clone();
    let work_task = w.task(&work_id);
    let (fix_id, fix_blob, fix_hash) =
        seed_task_with_log(&w, &work_task.crew_id, "fix-task", true, b"fix log bytes");

    let stamper = Stamper {
        crew_id: CrewId::new(work_task.crew_id.clone()).unwrap(),
        engine: CrewToken::new("alpha").unwrap(),
        member: CrewMember::new("reviewer-1").unwrap(),
        now: CrewTimestamp::new("2026-10-01T00:02:00Z").unwrap(),
    };
    let rev_brief = stamper
        .brief(&json!({
            "kind": "review",
            "outcome": "Review work",
            "inputs": [],
            "files": [],
            "allowed_effects": ["read_repo"],
            "stop_when": ["Done."],
            "budget": { "turns": 5, "minutes": 5 }
        }))
        .unwrap();
    let rev_key = stamper
        .answer_key(
            &json!({
                "checks": [{ "id": "chk-rev", "kind": "command", "params": { "run": "true" }, "proves": "Ok." }],
                "protected_paths": []
            }),
            &rev_brief.id,
        )
        .unwrap();
    let rev_run_id = format!("{}-rev", work_task.run_id);
    let rev_task = w
        .core
        .store
        .create_crew_task(&rev_brief, &rev_key, &rev_run_id)
        .unwrap();
    w.core
        .store
        .move_crew_task(&rev_task.id, "routed", None)
        .unwrap();
    w.core
        .store
        .move_crew_task(&rev_task.id, "running", None)
        .unwrap();

    w.core
        .store
        .add_crew_review(&CrewReview {
            task_id: rev_task.id.clone(),
            subject_id: work_id.clone(),
            lane: "correctness".into(),
            role: "review".into(),
            round: 1,
            commit: "0000000000000000000000000000000000000000".into(),
            check_of: None,
        })
        .unwrap();

    let finding = stamper
        .finding(
            &json!({
                "severity": "high",
                "path": "src/lib.txt",
                "line": 1,
                "claim": "Needs fix.",
                "evidence": "Saw issue."
            }),
            &CrewId::new(rev_run_id).unwrap(),
            &CrewToken::new("correctness").unwrap(),
            "0000000000000000000000000000000000000000",
        )
        .unwrap();
    w.core
        .store
        .add_crew_finding(&rev_task.id, &finding, "fp-1", 10)
        .unwrap();
    w.core
        .store
        .move_crew_task(&rev_task.id, "stopped", Some("lead_stopped"))
        .unwrap();

    w.core
        .store
        .add_crew_fix(&CrewFix {
            finding_id: finding.id.as_str().to_owned(),
            subject_id: work_id.clone(),
            fix_task_id: fix_id.clone(),
            fingerprint: "fp-1".into(),
        })
        .unwrap();

    // If linked fix task is non-final, both eligibility and manual prune refuse!
    w.core
        .store
        .writer_for_test()
        .execute(
            "UPDATE crew_tasks SET state = 'running' WHERE id = ?1",
            [&fix_id],
        )
        .unwrap();
    age_task(&w, &work_id, 40);
    assert!(
        w.core
            .store
            .crew_tasks_eligible_for_artifact_pruning("2099-01-01T00:00:00Z")
            .unwrap()
            .iter()
            .all(|t| t.id != work_id),
        "work task with running fix must not be eligible"
    );
    assert!(matches!(
        w.core
            .prune_crew_task_artifacts(&work_id, FlowArtifactPrunedReason::Manual, "person"),
        Err(CoreError::Invalid(_))
    ));
    assert!(fix_blob.is_file());

    // Once fix task is final, manual prune on work_id prunes the fix's building evidence too.
    w.core
        .store
        .writer_for_test()
        .execute(
            "UPDATE crew_tasks SET state = 'passed' WHERE id = ?1",
            [&fix_id],
        )
        .unwrap();

    let pruned = w
        .core
        .prune_crew_task_artifacts(&work_id, FlowArtifactPrunedReason::Manual, "person")
        .unwrap();
    assert_eq!(pruned, 1);
    assert!(!fix_blob.exists(), "fix task blob must be deleted");

    let view = w.core.crew_flow_task_artifacts(&work_id).await.unwrap();
    let art = &view.checks[0].artifacts[0];
    assert_eq!(art.hash, fix_hash);
    assert!(art.pruned_at.is_some());
    assert_eq!(art.pruned_reason, Some(FlowArtifactPrunedReason::Manual));

    // Idempotent second call.
    assert_eq!(
        w.core
            .prune_crew_task_artifacts(&work_id, FlowArtifactPrunedReason::Manual, "person")
            .unwrap(),
        0
    );

    // Invalid / missing IDs fail closed with CoreError::Invalid.
    assert!(matches!(
        w.core
            .prune_crew_task_artifacts("../etc", FlowArtifactPrunedReason::Manual, "person"),
        Err(CoreError::Invalid(_))
    ));
    assert!(matches!(
        w.core.prune_crew_task_artifacts(
            "sha256:missing",
            FlowArtifactPrunedReason::Manual,
            "person"
        ),
        Err(CoreError::Invalid(_))
    ));
}

#[cfg(unix)]
#[tokio::test]
async fn prune_refuses_symlinks_without_touching_targets() {
    let w = world(true, arc(|_, root| built_noting(root))).await;
    w.core.set_browser_host(Some(host()));
    let (reply, error) = w
        .start(
            brief(json!({ "engine": { "id": "alpha", "assigned_by": "person" } })),
            json!({
                "checks": [{
                    "id": "chk-shot",
                    "kind": "screenshot_only",
                    "params": { "url": "http://127.0.0.1:1/" },
                    "proves": "Symlink guard."
                }],
                "protected_paths": []
            }),
        )
        .await;
    assert!(!error, "{reply}");
    let id = reply["task"].as_str().unwrap().to_owned();
    until_passed(&w, &id).await;

    let hex = digest(&SHOT_PNG);
    let blob = w
        .core
        .crew_page_evidence_dir(&id)
        .join("objects")
        .join(format!("{hex}.png"));
    std::fs::remove_file(&blob).unwrap();

    let outside = TempDir::new();
    let victim = outside.path().join("victim.png");
    std::fs::write(&victim, b"do not delete").unwrap();
    std::os::unix::fs::symlink(&victim, &blob).unwrap();

    let res = w
        .core
        .prune_crew_task_artifacts(&id, FlowArtifactPrunedReason::Manual, "person");
    assert!(matches!(res, Err(CoreError::Invalid(_))), "{res:?}");
    assert!(victim.is_file(), "symlink target must remain untouched");
    assert!(
        w.core.store.crew_pruned_artifacts(&id).unwrap().is_empty(),
        "failed symlink prune must not record tombstone"
    );
}
