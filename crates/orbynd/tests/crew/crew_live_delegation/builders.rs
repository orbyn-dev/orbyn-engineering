//! A worker signals only after its own checkout has been edited. Holding its
//! socket open lets us inspect the work before any commit or merge can occur.
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

use super::support::{Service, TempDir};
use super::{
    bot_json, codex_turn_prompts, crew_options, init_git_project, put_json, ready_profile_json,
    wait_for_bot,
};

const PROMPT: &str = "Run as a Crew goal\nObjective: Build paired export\nAcceptance: Track server.txt and client.txt\nDelivery: patch";

struct Fixture {
    service: Service,
    lead: String,
    project: String,
    saved_roster: Value,
    automatic: bool,
    root: PathBuf,
    baseline: String,
    barrier: TcpListener,
    _dir: TempDir,
}

fn git(root: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

impl Fixture {
    async fn configured(mode: &str) -> Self {
        let dir = TempDir::new();
        let root = init_git_project(&dir, "project");
        let baseline = git(&root, &["rev-parse", "HEAD"]);
        let barrier = TcpListener::bind("127.0.0.1:0").await.unwrap();
        std::fs::write(
            dir.path().join("crew-builders-scripted"),
            format!("{mode} {}", barrier.local_addr().unwrap().port()),
        )
        .unwrap();
        let service = Service::start(
            &dir.path().join("data"),
            crew_options(&dir.path().join("launches.jsonl")),
        );
        let project = service.project(&root, true).await;
        let lead = service.thread(&project, "codex").await;
        let mut roster = vec![
            bot_json("builder-a", "Builder A", "builder", "codex", true),
            bot_json("reviewer", "Reviewer", "reviewer", "codex", false),
        ];
        if mode != "missing-tester" {
            roster.push(bot_json("tester", "Tester", "tester", "codex", false));
        }
        if mode != "one-builder" && !mode.starts_with("auto-") {
            roster.push(bot_json("builder-b", "Builder B", "builder", "codex", true));
        }
        let slots = if matches!(mode, "one-slot" | "auto-one-slot") {
            1
        } else {
            2
        };
        let mut profile = ready_profile_json(&project, "team", slots, json!(roster));
        profile["work_mode"] = json!("parallel");
        // Paths named directly by a configured check are protected from service commits.
        // The automatic Tester also reads each exact file from the integrated commit.
        profile["checks"] = if mode.starts_with("auto-") {
            json!(["git grep -q ready HEAD"])
        } else {
            json!(["git ls-files --error-unmatch server.txt client.txt"])
        };
        let (code, saved) = put_json(
            &service,
            &format!("/api/crew/projects/{project}/profile"),
            profile,
        )
        .await;
        assert_eq!(code, 200, "{saved}");
        Self {
            service,
            lead,
            project,
            saved_roster: saved["roster"].clone(),
            automatic: mode.starts_with("auto-"),
            root,
            baseline,
            barrier,
            _dir: dir,
        }
    }

    async fn start_goal(&self) -> (u16, Value) {
        self.service
            .send(
                &format!("/api/crew/threads/{}/goal/start", self.lead),
                json!({"prompt":PROMPT}),
            )
            .await
    }

    async fn start(mode: &str) -> Self {
        let fixture = Self::configured(mode).await;
        if matches!(mode, "team" | "auto-team") {
            fixture
                .service
                .admit(&fixture.lead, "Build paired export")
                .await;
        } else {
            let (code, run) = fixture.start_goal().await;
            assert_eq!(code, 202, "{run}");
        }
        assert_eq!(fixture.service.finished(&fixture.lead).await, "completed");
        fixture
    }

    async fn snapshot(&self) -> Value {
        self.service
            .json(&format!("/api/crew/threads/{}/bots", self.lead))
            .await
    }

    async fn assert_roster_unchanged(&self) {
        let current = self
            .service
            .json(&format!("/api/crew/projects/{}/profile", self.project))
            .await;
        assert_eq!(current["roster"], self.saved_roster);
        assert_eq!(
            self.saved_roster
                .as_array()
                .unwrap()
                .iter()
                .filter(|b| b["role"] == "builder")
                .count(),
            1
        );
    }

    async fn writer(&self) -> (u8, TcpStream) {
        match timeout(Duration::from_secs(35), async {
            let (mut worker, _) = self.barrier.accept().await.unwrap();
            let label = worker.read_u8().await.unwrap();
            (label, worker)
        })
        .await
        {
            Ok(worker) => worker,
            Err(_) => panic!(
                "writer never edited its checkout: {}",
                self.snapshot().await
            ),
        }
    }

    async fn overlap(&self, automatic: bool) -> ([TcpStream; 2], String) {
        let mut writers = [self.writer().await, self.writer().await];
        writers.sort_by_key(|(label, _)| *label);
        let [(b'c', client), (b's', server)] = writers else {
            panic!("expected two distinct writers")
        };
        let snapshot = self.snapshot().await;
        let mut branches = Vec::new();
        let bots = snapshot["bots"].as_array().unwrap();
        let second = if automatic {
            let ids: Vec<_> = bots
                .iter()
                .filter_map(|b| b["bot_id"].as_str())
                .filter(|id| id.starts_with("auto-builder-"))
                .collect();
            assert_eq!(ids.len(), 1, "{snapshot}");
            self.assert_roster_unchanged().await;
            ids[0]
        } else {
            "builder-b"
        };
        for (id, file) in [("builder-a", "server.txt"), (second, "client.txt")] {
            let bot = bots.iter().find(|b| b["bot_id"] == id).unwrap();
            assert_eq!(bot["state"], "executing", "{snapshot}");
            assert_eq!(bot["owned_paths"], json!([file]), "{snapshot}");
            let path = PathBuf::from(bot["worktree"].as_str().expect("isolated checkout"));
            assert_ne!(path, self.root);
            assert_eq!(git(&path, &["rev-parse", "HEAD"]), self.baseline);
            assert_eq!(git(&path, &["status", "--porcelain"]), format!("?? {file}"));
            branches.push(git(&path, &["symbolic-ref", "HEAD"]));
        }
        assert_ne!(branches[0], branches[1]);
        assert_eq!(git(&self.root, &["status", "--porcelain"]), "");
        assert_eq!(git(&self.root, &["rev-parse", "HEAD"]), self.baseline);
        ([server, client], second.to_owned())
    }

    async fn finish(&self, workers: impl IntoIterator<Item = TcpStream>) -> Value {
        let mut stream = self
            .service
            .sse(&format!("/api/crew/threads/{}/channel/stream", self.lead))
            .await;
        for mut worker in workers {
            worker.write_all(&[1]).await.unwrap();
        }
        // Automatic builders hand edits to the service for commit. Only the two
        // successful writes can start a fresh budget for integration and review.
        let mut waiting_for_writers = self.automatic;
        let goal = loop {
            let result = timeout(Duration::from_secs(55), async {
                loop {
                    let goal = self.snapshot().await["goal"].clone();
                    if goal["state"] != "active" {
                        return Some(goal);
                    }
                    if waiting_for_writers
                        && ["server", "client"].iter().all(|step| {
                            goal["attempts"].as_array().unwrap().iter().any(|attempt| {
                                attempt["step_id"] == *step && attempt["state"] == "succeeded"
                            })
                        })
                    {
                        return None;
                    }
                    if stream.next().await.is_none() {
                        return Some(goal);
                    }
                }
            })
            .await;
            match result {
                Ok(Some(goal)) => break goal,
                Ok(None) => waiting_for_writers = false,
                Err(_) => {
                    let phase = if waiting_for_writers {
                        "automatic builder commits"
                    } else {
                        "goal completion"
                    };
                    panic!("timed out waiting for {phase}: {}", self.snapshot().await);
                }
            }
        };
        assert_eq!(goal["state"], "completed", "{goal}");
        let attempts = goal["attempts"].as_array().unwrap();
        let files = if attempts.get(2).is_some_and(|a| a["step_id"] == "docs") {
            &["server.txt", "client.txt", "docs.txt"][..]
        } else {
            &["server.txt", "client.txt"][..]
        };
        assert_eq!(attempts.len(), files.len() + 2, "{goal}");
        assert!(attempts.iter().all(|a| a["state"] == "succeeded"), "{goal}");
        assert_eq!(git(&self.root, &["status", "--porcelain"]), "");
        let head = git(&self.root, &["rev-parse", "HEAD"]);
        for (i, file) in files.iter().enumerate() {
            let evidence = attempts[i]["evidence"].as_str().unwrap();
            let tip = evidence
                .lines()
                .next()
                .unwrap()
                .strip_prefix("Commit ")
                .unwrap();
            if self.automatic {
                assert_eq!(attempts[i]["writer_head"], tip, "{goal}");
                assert!(
                    evidence.ends_with(&format!("Edited {file}\nRESULT: DONE")),
                    "{goal}"
                );
            }
            git(&self.root, &["merge-base", "--is-ancestor", tip, &head]);
            assert_eq!(
                git(
                    &self.root,
                    &["diff-tree", "--no-commit-id", "--name-only", "-r", tip]
                ),
                *file
            );
            assert_eq!(
                git(&self.root, &["show", &format!("HEAD:{file}")]),
                format!("ready {file}")
            );
            if i < 2 && attempts[0]["bot_id"] != attempts[1]["bot_id"] {
                assert_eq!(
                    git(&self.root, &["rev-parse", &format!("{tip}^")]),
                    self.baseline
                );
            }
        }
        for (i, bot) in [(files.len(), "tester"), (files.len() + 1, "reviewer")] {
            assert_eq!(attempts[i]["bot_id"], bot);
            assert_eq!(
                attempts[i]["evidence"]
                    .as_str()
                    .unwrap()
                    .lines()
                    .next()
                    .unwrap(),
                format!("Verified HEAD {head}")
            );
        }
        goal
    }
}

#[tokio::test]
async fn two_builders_edit_concurrently_then_verify_the_combined_goal_commit() {
    let fixture = Fixture::start("parallel").await;
    let (workers, _) = fixture.overlap(false).await;
    let snapshot = fixture.snapshot().await;
    let attempts = snapshot["goal"]["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 2);
    assert!(
        attempts.iter().all(|a| a["state"] == "running"
            && a["started_at"].is_string()
            && a["ended_at"].is_null()),
        "{snapshot}"
    );
    let goal = fixture.finish(workers).await;
    let attempts = goal["attempts"].as_array().unwrap();
    let timestamp = |index: usize, field: &str| {
        time::OffsetDateTime::parse(
            attempts[index][field].as_str().unwrap(),
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap()
    };
    let last_start = timestamp(0, "started_at").max(timestamp(1, "started_at"));
    let server_end = timestamp(0, "ended_at");
    let client_end = timestamp(1, "ended_at");
    assert!(last_start < server_end.min(client_end), "{goal}");
    for gate in [2, 3] {
        assert!(
            timestamp(gate, "started_at") >= server_end.max(client_end),
            "{goal}"
        );
    }
}

#[tokio::test]
async fn one_preset_supplies_two_concurrent_goal_builders_without_changing_the_roster() {
    let fixture = Fixture::start("auto-goal").await;
    let (workers, second) = fixture.overlap(true).await;
    let goal = fixture.finish(workers).await;
    let attempts = goal["attempts"].as_array().unwrap();
    assert_eq!(attempts[0]["bot_id"], "builder-a");
    assert_eq!(attempts[1]["bot_id"], second);
    assert_ne!(attempts[0]["writer_head"], attempts[1]["writer_head"]);
    let heads: Vec<_> = fixture
        .service
        .launches()
        .into_iter()
        .filter(|launch| launch["mode"] == "crew-goal-call")
        .filter_map(|launch| {
            let args = &launch["args"];
            let request: Value = serde_json::from_str(args[0].as_str().unwrap()).unwrap();
            if request["action"] != "integrate" {
                return None;
            }
            assert_eq!(request["goal_id"], goal["id"]);
            let reply: Value = serde_json::from_str(args[2].as_str().unwrap()).unwrap();
            Some(reply["head"].clone())
        })
        .collect();
    let head = git(&fixture.root, &["rev-parse", "HEAD"]);
    assert_eq!(heads, [json!(head), json!(head)]);
    fixture.assert_roster_unchanged().await;
}

async fn team_pair(mode: &str, automatic: bool) {
    let fixture = Fixture::start(mode).await;
    let (workers, second) = fixture.overlap(automatic).await;
    assert!(fixture.snapshot().await["goal"].is_null());
    for mut worker in workers {
        worker.write_all(&[1]).await.unwrap();
    }
    for id in ["builder-a", &second] {
        wait_for_bot(&fixture.service, &fixture.lead, id, |b| {
            b["status_label"] == "Done"
        })
        .await;
    }
    assert_eq!(git(&fixture.root, &["rev-parse", "HEAD"]), fixture.baseline);
    if automatic {
        fixture.assert_roster_unchanged().await;
    }
}

#[tokio::test]
async fn two_builders_edit_concurrently_in_ordinary_team_mode() {
    team_pair("team", false).await;
}

#[tokio::test]
async fn ordinary_team_can_request_a_temporary_builder_from_one_preset() {
    team_pair("auto-team", true).await;
}

async fn serial(mode: &str, reason: &str) {
    let fixture = Fixture::start(mode).await;
    let (_, mut worker) = fixture.writer().await;
    // The second worker can still be preparing its checkout when the first
    // reaches the barrier. Wait for its lease decision before checking why.
    let mut stream = fixture
        .service
        .sse(&format!(
            "/api/crew/threads/{}/channel/stream",
            fixture.lead
        ))
        .await;
    let snapshot = timeout(Duration::from_secs(10), async {
        loop {
            let current = fixture.snapshot().await;
            let preparing = current["goal"]["attempts"]
                .as_array()
                .unwrap()
                .iter()
                .any(|a| {
                    a["state"] == "queued"
                        && matches!(
                            a["wait_reason"].as_str(),
                            Some("Preparing the worker." | "Queue reason unavailable.")
                        )
                });
            if !preparing || stream.next().await.is_none() {
                return current;
            }
        }
    })
    .await
    .expect("scheduler did not resolve the queued writer's lease");
    drop(stream);
    let attempts = snapshot["goal"]["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 2, "{snapshot}");
    let waiting = attempts
        .iter()
        .find(|a| a["state"] == "queued")
        .unwrap_or_else(|| panic!("{snapshot}"));
    assert_eq!(waiting["wait_reason"], reason, "{snapshot}");
    assert!(waiting["started_at"].is_null());
    if mode.starts_with("auto-") || mode == "one-builder" {
        assert!(
            attempts.iter().all(|a| a["bot_id"] == "builder-a"),
            "{snapshot}"
        );
        fixture.assert_roster_unchanged().await;
    }
    worker.write_all(&[1]).await.unwrap();
    let (_, next) = fixture.writer().await;
    let goal = fixture.finish([next]).await;
    let attempts = goal["attempts"].as_array().unwrap();
    let delayed = attempts
        .iter()
        .find(|a| a["task_id"] == waiting["task_id"])
        .unwrap();
    let first = attempts[..2]
        .iter()
        .find(|a| a["task_id"] != waiting["task_id"])
        .unwrap();
    assert!(first["ended_at"].as_str().unwrap() <= delayed["started_at"].as_str().unwrap());
}

#[tokio::test]
async fn one_builder_queues_the_second_goal_step() {
    serial(
        "one-builder",
        "Waiting for this worker to finish its current task.",
    )
    .await;
}

#[tokio::test]
async fn automatic_builders_respect_the_project_slot_limit() {
    serial(
        "auto-one-slot",
        "Waiting for this worker to finish its current task.",
    )
    .await;
}

#[tokio::test]
async fn automatic_builders_serialize_overlapping_assignments_on_the_preset() {
    serial(
        "auto-overlap",
        "Waiting for this worker to finish its current task.",
    )
    .await;
}

#[tokio::test]
async fn one_project_slot_serializes_two_builders() {
    serial("one-slot", "Waiting for a project worker slot.").await;
}

#[tokio::test]
async fn overlapping_writer_scopes_serialize() {
    serial("overlap", "Another worker is writing to overlapping files.").await;
}

#[tokio::test]
async fn unscoped_writer_holds_the_project() {
    serial("unscoped", "Waiting for exclusive project write access.").await;
}

#[tokio::test]
async fn successor_starts_on_the_finished_builder_before_the_other_one_returns() {
    let fixture = Fixture::start("successor").await;
    let ([mut server, client], _) = fixture.overlap(false).await;
    server.write_all(&[1]).await.unwrap();
    let (label, docs) = fixture.writer().await;
    assert_eq!(label, b'd');
    let snapshot = fixture.snapshot().await;
    let attempts = snapshot["goal"]["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 3, "{snapshot}");
    assert_eq!(attempts[0]["state"], "succeeded");
    assert_eq!(attempts[1]["state"], "running");
    assert_eq!(attempts[2]["step_id"], "docs");
    assert_eq!(attempts[2]["state"], "running");
    assert_eq!(attempts[2]["bot_id"], attempts[0]["bot_id"]);
    let goal = fixture.finish([docs, client]).await;
    let prompts = codex_turn_prompts(&fixture.service);
    for attempt in &goal["attempts"].as_array().unwrap()[..3] {
        let task = attempt["task_id"].as_str().unwrap();
        assert_eq!(
            prompts
                .iter()
                .filter(|p| p.contains("<crew-bot-results ") && p.contains(task))
                .count(),
            1,
            "expected exactly one delivered result for {task}"
        );
    }
}

#[tokio::test]
async fn a_missing_tester_prevents_admission_before_any_worker_starts() {
    let fixture = Fixture::configured("missing-tester").await;
    let (code, error) = fixture.start_goal().await;
    assert_eq!(code, 400, "{error}");
    assert!(error.to_string().contains("Codex Tester"), "{error}");
    assert!(fixture.snapshot().await["goal"].is_null());
    assert!(codex_turn_prompts(&fixture.service).is_empty());
}
