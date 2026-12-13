//! An actual service, MCP tool calls and isolated Git fixture, with only the model scripted.
//! The lead has to resume from real channel results for every wave after the first one.

use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::AsyncWriteExt;
use tokio::net::{TcpListener, TcpStream};

use super::support::{Service, TempDir};
use super::{
    bot_json, codex_turn_prompts, crew_options, init_git_project, put_json, ready_profile_json,
};

const PROMPT: &str = "Run as a Crew goal\nObjective: Fix invoice status\nAcceptance: The invoice is approved\nDelivery: patch";

struct Session {
    service: Service,
    lead: String,
    root: PathBuf,
    workers: [TcpStream; 2],
    _dir: TempDir,
}

fn calls(service: &Service) -> Vec<Value> {
    service
        .launches()
        .into_iter()
        .filter(|launch| launch["mode"] == "crew-goal-call")
        .map(|launch| launch["args"].clone())
        .collect()
}

impl Session {
    async fn start() -> Self {
        let dir = TempDir::new();
        let root = init_git_project(&dir, "project");
        let barrier = TcpListener::bind("127.0.0.1:0").await.unwrap();
        std::fs::write(
            dir.path().join("crew-goal-scripted"),
            barrier.local_addr().unwrap().port().to_string(),
        )
        .unwrap();
        let service = Service::start(
            &dir.path().join("data"),
            crew_options(&dir.path().join("launches.jsonl")),
        );
        let project = service.project(&root, true).await;
        let lead = service.thread(&project, "codex").await;
        let roster = json!([
            bot_json("builder", "Builder", "builder", "codex", false),
            bot_json("researcher", "Researcher", "researcher", "codex", false),
            bot_json("tester", "Tester", "tester", "codex", false),
            bot_json("reviewer", "Reviewer", "reviewer", "codex", false)
        ]);
        let mut profile = ready_profile_json(&project, "team", 2, roster);
        profile["checks"] = json!(["git grep -q approved HEAD -- invoice.txt"]);
        profile["work_mode"] = json!("parallel");
        let (code, saved) = put_json(
            &service,
            &format!("/api/crew/projects/{project}/profile"),
            profile,
        )
        .await;
        assert_eq!(code, 200, "{saved}");
        let (code, run) = service
            .send(
                &format!("/api/crew/threads/{lead}/goal/start"),
                json!({"prompt": PROMPT}),
            )
            .await;
        assert_eq!(code, 202, "{run}");
        let workers = tokio::time::timeout(Duration::from_secs(45), async {
            [
                barrier.accept().await.unwrap().0,
                barrier.accept().await.unwrap().0,
            ]
        })
        .await;
        let current = service
            .json(&format!("/api/crew/threads/{lead}/bots"))
            .await;
        let workers = workers.unwrap_or_else(|_| panic!(
            "concurrent workers never reached the barrier: {current}; MCP calls {:?}; prompts {:?}",
            calls(&service), codex_turn_prompts(&service),
        ));
        let attempts = current["goal"]["attempts"].as_array().unwrap();
        assert_eq!(attempts.len(), 2, "{current}");
        assert!(
            attempts
                .iter()
                .all(|a| a["state"] == "running" && a["started_at"].is_string()),
            "{current}"
        );
        assert_eq!(attempts[0]["step_id"], "build");
        assert_eq!(attempts[1]["step_id"], "research");
        Self {
            service,
            lead,
            root,
            workers,
            _dir: dir,
        }
    }

    async fn goal(&self) -> Value {
        self.service
            .json(&format!("/api/crew/threads/{}/bots", self.lead))
            .await["goal"]
            .clone()
    }

    async fn control(&self, id: &str, action: &str) -> (u16, Value) {
        self.service
            .send(
                &format!("/api/crew/threads/{}/goal", self.lead),
                json!({"goal_id":id, "action":action}),
            )
            .await
    }
}

#[tokio::test]
async fn live_goal_runs_parallel_work_then_repairs_a_failed_check_and_reverifies() {
    let mut session = Session::start().await;
    let mut stream = session
        .service
        .sse(&format!(
            "/api/crew/threads/{}/channel/stream",
            session.lead,
        ))
        .await;
    for worker in &mut session.workers {
        worker.write_all(&[1]).await.unwrap();
    }
    let wait = tokio::time::timeout(Duration::from_secs(60), async {
        while let Ok(Some(_)) = tokio::time::timeout(Duration::from_secs(35), stream.next()).await {
            let goal = session.goal().await;
            if goal["state"] == "completed" {
                return goal;
            }
        }
        Value::Null
    })
    .await;
    let final_goal = session.goal().await;
    assert!(
        matches!(wait, Ok(ref goal) if goal["state"] == "completed"),
        "goal stalled: {final_goal}; MCP calls {:?}",
        calls(&session.service)
    );
    assert_eq!(final_goal["state"], "completed", "{final_goal}");
    assert_eq!(final_goal["summary"], "Invoice verified and reviewed.");
    assert_eq!(
        std::fs::read_to_string(session.root.join("invoice.txt"))
            .unwrap()
            .trim(),
        "approved"
    );
    let attempts = final_goal["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 7, "{final_goal}");
    assert_eq!(
        attempts[2]["state"], "failed",
        "a zero-evidence PASS must not hide a nonzero command"
    );
    assert_eq!(attempts[3]["state"], "succeeded");
    for i in [0, 2, 3] {
        assert!(attempts[i]["superseded_at"].is_string(), "{final_goal}");
    }
    assert!(
        attempts[1]["superseded_at"].is_null(),
        "independent research was reusable"
    );
    for (i, step) in [(4, "build"), (5, "check"), (6, "review")] {
        assert_eq!(attempts[i]["step_id"], step);
        assert_eq!(attempts[i]["state"], "succeeded");
        assert!(attempts[i]["ended_at"].is_string());
    }
    let revision = |i: usize| {
        attempts[i]["evidence"]
            .as_str()
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .to_owned()
    };
    assert_eq!(revision(5), revision(6));
    assert!(revision(5).starts_with("Verified HEAD "));
    assert_ne!(revision(3), revision(5));
    let refusals: Vec<_> = calls(&session.service)
        .into_iter()
        .filter(|call| call[1] == "true")
        .map(|call| serde_json::from_str::<Value>(call[0].as_str().unwrap()).unwrap())
        .collect();
    assert_eq!(refusals.len(), 2, "{refusals:?}");
    assert_eq!(refusals[0]["step_id"], "check");
    assert_eq!(refusals[1]["action"], "complete");
    let prompts = codex_turn_prompts(&session.service);
    assert_eq!(
        prompts
            .iter()
            .filter(|s| s.contains("<crew-bot-results "))
            .count(),
        4,
        "{prompts:?}"
    );
}

#[tokio::test]
async fn live_goal_control_rejects_stale_ids_and_stops_running_workers() {
    let session = Session::start().await;
    let goal = session.goal().await;
    let id = goal["id"].as_str().unwrap();
    assert_eq!(session.control("stale", "stop").await.0, 404);
    assert_eq!(session.control(id, "complete").await.0, 400);
    let (code, paused) = session.control(id, "pause").await;
    assert_eq!(code, 200, "{paused}");
    assert_eq!(paused["state"], "paused");
    assert!(
        paused["attempts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["state"] == "running")
    );
    let (code, stopped) = session.control(id, "stop").await;
    assert_eq!(code, 200, "{stopped}");
    assert!(
        stopped["attempts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| { a["state"] == "cancelled" && a["ended_at"].is_string() })
    );
    assert_eq!(session.control(id, "resume").await.0, 409);
    assert_eq!(session.goal().await["state"], "stopped");
    assert!(!session.root.join("invoice.txt").exists());
}
