//! `GET /api/gate/history` over HTTP: empty and populated responses without requiring `crew_preview`.

use std::path::PathBuf;
use std::sync::Arc;

use orbyn_contracts::{
    AnswerKey, Brief, BriefBudget, BriefEffect, BriefKind, CheckKind, CheckOutcome, CrewAuthor,
    CrewCheck, CrewCommit, CrewHash, CrewId, CrewMember, CrewObject, CrewRole, CrewShortText,
    CrewTimestamp, CrewToken, Evidence, Gate, GateDecider, GateDecision, GateHistoryOutcome,
    GateHistorySummary, GateStage, Worktree,
};
use orbyn_core::store::{NewProject, NewThread};
use orbyn_core::{Core, CoreConfig};
use serde_json::json;
use tokio::net::TcpListener;

use super::router;
use crate::http::AppState;
use crate::http::access::Access;

struct Served {
    port: u16,
    core: Arc<Core>,
    dir: PathBuf,
}

async fn serve(name: &str) -> Served {
    let dir =
        std::env::temp_dir().join(format!("orbynd-gate-history-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut config = CoreConfig::new(dir.join("data"), "http://127.0.0.1:1".into());
    config.engines.known_engine_ids = Some(Vec::new());
    config.engines.lookup_latest = false;
    config.crew_preview = false;
    let core = Arc::new(Core::open(config).unwrap());
    let app = router(AppState {
        core: core.clone(),
        access: Arc::new(Access::new("token", vec![], None)),
        remote: false,
        ui_dir: None,
        images: Arc::new(orbyn_core::browser::remote_images::ImageProxy::default()),
    });
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await });
    Served { port, core, dir }
}

impl Served {
    async fn history(&self) -> (u16, String) {
        let response = reqwest::Client::new()
            .get(format!("http://127.0.0.1:{}/api/gate/history", self.port))
            .bearer_auth("token")
            .send()
            .await
            .unwrap();
        (response.status().as_u16(), response.text().await.unwrap())
    }
}

impl Drop for Served {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn hash(tag: u8) -> CrewHash {
    CrewHash::new(format!("sha256:{}", format!("{tag:02x}").repeat(32))).unwrap()
}

fn now_rfc3339() -> CrewTimestamp {
    let text = time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap();
    CrewTimestamp::new(text).unwrap()
}

#[tokio::test]
async fn gate_history_returns_empty_summary_without_crew_preview() {
    let app = serve("empty").await;
    let (status, body) = app.history().await;
    assert_eq!(status, 200, "{body}");
    let summary: GateHistorySummary = serde_json::from_str(&body).unwrap();
    assert_eq!(summary.period_label, "Last 7 days");
    assert_eq!(summary.counts.reviews, 0);
    assert_eq!(summary.counts.passed, 0);
    assert_eq!(summary.counts.blocked, 0);
    assert_eq!(summary.counts.overridden, 0);
    assert!(summary.entries.is_empty());
    assert!(summary.error_notice.is_none());
}

#[tokio::test]
async fn gate_history_returns_populated_entries_over_http() {
    let app = serve("populated").await;
    let stamp = now_rfc3339();
    let repo_dir = app.dir.join("repo");
    std::fs::create_dir_all(&repo_dir).unwrap();
    let project = app
        .core
        .store
        .add_project(NewProject {
            path: repo_dir.to_str().unwrap(),
            name: "repo",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    let lead = app
        .core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "Lead".into(),
            engine: "claude".into(),
            model: None,
            cwd: project.path.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let worker = app
        .core
        .store
        .create_thread(NewThread {
            project_id: project.id.clone(),
            title: "Worker".into(),
            engine: "claude".into(),
            model: None,
            cwd: project.path.clone(),
            worktree: Some(Worktree {
                path: project.path.clone(),
                branch: "fix/gate-route".into(),
                base: "main".into(),
            }),
            skill_profile: None,
            parent_thread_id: Some(lead.id.clone()),
            relation: None,
            scratch: false,
        })
        .unwrap();

    let crew_id = CrewId::new("crew-01").unwrap();
    let mut brief = Brief {
        v: 0,
        id: hash(1),
        crew_id: crew_id.clone(),
        author: CrewAuthor {
            role: CrewRole::Lead,
            engine: CrewToken::new("claude").unwrap(),
            member: Some(CrewMember::new("lead-a").unwrap()),
        },
        created_at: stamp.clone(),
        kind: BriefKind::Implement,
        outcome: "Verify gate HTTP route".into(),
        inputs: vec![],
        files: vec![],
        allowed_effects: vec![BriefEffect::ReadRepo, BriefEffect::RunChecks],
        stop_when: vec![CrewShortText::new("Tests pass").unwrap()],
        budget: BriefBudget {
            turns: 10,
            minutes: 30,
        },
        needs: None,
        engine: None,
        refs: None,
    };
    brief.id = CrewObject::Brief(brief.clone()).computed_id().unwrap();

    let mut key = AnswerKey {
        v: 0,
        id: hash(2),
        crew_id: crew_id.clone(),
        author: CrewAuthor {
            role: CrewRole::Lead,
            engine: CrewToken::new("claude").unwrap(),
            member: Some(CrewMember::new("lead-a").unwrap()),
        },
        created_at: stamp.clone(),
        brief: brief.id.clone(),
        checks: vec![CrewCheck {
            id: CrewId::new("chk-tests").unwrap(),
            kind: CheckKind::Command,
            params: json!({ "run": "cargo test" }),
            proves: CrewShortText::new("Unit tests pass").unwrap(),
            does_not_prove: None,
        }],
        protected_paths: vec![],
    };
    key.id = CrewObject::AnswerKey(key.clone()).computed_id().unwrap();

    let task = app
        .core
        .store
        .create_crew_task(&brief, &key, "run-http-1")
        .unwrap();
    app.core
        .store
        .add_crew_run(&task.id, &lead.id, "worker-a")
        .unwrap();
    app.core
        .store
        .set_crew_worker(&task.id, &worker.id, &project.path, None)
        .unwrap();

    let mut ev = Evidence {
        v: 0,
        id: hash(3),
        crew_id: crew_id.clone(),
        author: CrewAuthor {
            role: CrewRole::Core,
            engine: CrewToken::new("orbyn").unwrap(),
            member: None,
        },
        created_at: stamp.clone(),
        run_id: CrewId::new("run-http-1").unwrap(),
        check: CrewId::new("chk-tests").unwrap(),
        claim: None,
        command: CrewShortText::new("cargo test").unwrap(),
        outcome: CheckOutcome::Fail,
        exit_code: Some(1),
        duration_ms: 500,
        commit: CrewCommit::new("0123456789abcdef0123456789abcdef01234567").unwrap(),
        log_hash: hash(4),
        excerpt: "FAIL tests/gate.test.ts".into(),
        artifacts: vec![],
        proves: CrewShortText::new("Unit tests pass").unwrap(),
        does_not_prove: CrewShortText::new("Nothing else").unwrap(),
        page: None,
    };
    ev.id = CrewObject::Evidence(ev.clone()).computed_id().unwrap();
    app.core
        .store
        .add_crew_object(&task.id, &CrewObject::Evidence(ev.clone()))
        .unwrap();

    let mut gate = Gate {
        v: 0,
        id: hash(5),
        crew_id,
        author: CrewAuthor {
            role: CrewRole::Core,
            engine: CrewToken::new("orbyn").unwrap(),
            member: None,
        },
        created_at: stamp,
        run_id: CrewId::new("run-http-1").unwrap(),
        stage: GateStage::Checks,
        subject: CrewHash::new(&task.id).unwrap(),
        decision: GateDecision::Fail,
        decided_by: GateDecider::Code,
        evidence: vec![ev.id],
        reason: CrewShortText::new("Check failed").unwrap(),
        lane: None,
    };
    gate.id = CrewObject::Gate(gate.clone()).computed_id().unwrap();
    app.core
        .store
        .add_crew_object(&task.id, &CrewObject::Gate(gate.clone()))
        .unwrap();

    let (status, body) = app.history().await;
    assert_eq!(status, 200, "{body}");
    let summary: GateHistorySummary = serde_json::from_str(&body).unwrap();
    assert_eq!(summary.counts.reviews, 1);
    assert_eq!(summary.counts.blocked, 1);
    assert_eq!(summary.entries.len(), 1);
    let entry = &summary.entries[0];
    assert_eq!(entry.id, gate.id.as_str());
    assert_eq!(entry.title, "Verify gate HTTP route");
    assert_eq!(entry.branch, "fix/gate-route");
    assert_eq!(entry.outcome, GateHistoryOutcome::Blocked);
    assert_eq!(entry.exit_code, Some(1));
    assert_eq!(entry.log.as_deref(), Some("FAIL tests/gate.test.ts"));
    assert_eq!(entry.thread_id.as_deref(), Some(worker.id.as_str()));
}
