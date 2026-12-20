//! HTTP transport tests for Parallel Reality Testing (`/api/crew/projects/{id}/reality`).

use orbyn_core::crew::fixtures;
use orbyn_core::{Core, CoreConfig};
use serde_json::{Value, json};
use std::sync::Arc;

use crate::http::AppState;
use crate::http::access::Access;
use crate::routes::fixture::{Server, TempDir};
use crate::routes::router;

struct Served {
    port: u16,
    core: Arc<Core>,
    dir: std::path::PathBuf,
    _served: Server,
}

async fn serve() -> Served {
    let folder = TempDir::new("orbynd-crew-reality");
    let dir = folder.path().to_owned();
    let mut config = CoreConfig::new(dir.clone(), "http://127.0.0.1:1".into());
    config.crew_preview = true;
    config.crew_confine_workers = false;
    let core = Arc::new(Core::open(config).unwrap());
    let app = router(AppState {
        core: core.clone(),
        claude_auth: Arc::new(
            orbyn_core::agents::driver::claude::account::auth::ClaudeAuthManager::new(),
        ),
        access: Arc::new(Access::new("token", vec![], None).with_person_key(Some("person-key"))),
        remote: false,
        ui_dir: None,
        images: Arc::new(orbyn_core::browser::remote_images::ImageProxy::default()),
    });
    let served = Server::start(app, folder);
    let port = served.port();
    Served {
        port,
        core,
        dir,
        _served: served,
    }
}

impl Served {
    async fn call(
        &self,
        method: &str,
        path: &str,
        person: bool,
        body: Option<Value>,
    ) -> (u16, Value) {
        let url = format!("http://127.0.0.1:{}{path}", self.port);
        let mut req = reqwest::Client::new()
            .request(method.parse().unwrap(), url)
            .bearer_auth("token");
        if person {
            req = req.header("x-orbyn-person", "person-key");
        }
        if let Some(payload) = body {
            req = req.json(&payload);
        }
        let resp = req.send().await.unwrap();
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }
}

#[tokio::test]
async fn reality_http_lifecycle_trust_person_gates_and_cancel() {
    let served = serve().await;
    let project = fixtures::project(
        &served.core,
        &served.dir.to_string_lossy(),
        "RealityHttp",
        false,
    );
    let base = format!("/api/crew/projects/{}/reality", project.id);
    // Untrusted project refused even with person key.
    assert_eq!(served.call("GET", &base, true, None).await.0, 403);
    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();
    // Local GET works once trusted.
    let (status, empty) = served.call("GET", &base, false, None).await;
    assert_eq!(status, 200, "{empty}");
    assert_eq!(empty["runs"], json!([]));
    let start_body = json!({
        "title": "Compare index structures",
        "requirement": "Speed up search queries under 50ms",
        "baseRevision": "rev-100",
        "fixtureDigest": "sha256:fix-100",
        "criteria": {
            "requireOfflineCompatible": true,
            "requireAccessibilityPassed": false
        },
        "timeBudgetSecs": 600,
        "spendBudgetCents": 250,
        "candidates": [
            { "label": "BTree", "worktreeBranch": "reality/btree" },
            { "label": "Hash", "worktreeBranch": "reality/hash" }
        ]
    });
    // POST without person key is refused (403).
    assert_eq!(
        served
            .call("POST", &base, false, Some(start_body.clone()))
            .await
            .0,
        403
    );
    // POST with person key creates the run.
    let (status, run) = served.call("POST", &base, true, Some(start_body)).await;
    assert_eq!(status, 200, "{run}");
    let run_id = run["id"].as_str().unwrap().to_owned();
    let cands = run["candidates"].as_array().unwrap();
    let cand_a = cands.iter().find(|c| c["label"] == "BTree").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let cand_b = cands.iter().find(|c| c["label"] == "Hash").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();
    // Candidate inspection is a Local read; the caller-supplied evaluate route is gone.
    let inspect_path = format!("{base}/{run_id}");
    let (status, inspected) = served.call("GET", &inspect_path, false, None).await;
    assert_eq!(status, 200, "{inspected}");
    assert_eq!(inspected["id"], json!(run_id));
    assert_eq!(inspected["candidates"].as_array().unwrap().len(), 2);
    let eval_path = format!("{base}/{run_id}/evaluate");
    let (status, _) = served.call("POST", &eval_path, true, Some(json!({}))).await;
    assert_eq!(status, 404);
    // Binding and importing name a bound comparison; a Person key is required and caller
    // scores are never accepted. An unknown comparison is refused without mutation.
    let bind_path = format!("{base}/{run_id}/bind");
    let bind_body = json!({
        "comparisonId": "missing-comparison",
        "candidateMap": [
            { "comparisonCandidateId": "a", "realityCandidateId": cand_a },
            { "comparisonCandidateId": "b", "realityCandidateId": cand_b }
        ]
    });
    assert_eq!(
        served
            .call("POST", &bind_path, false, Some(bind_body.clone()))
            .await
            .0,
        403
    );
    let (status, _) = served.call("POST", &bind_path, true, Some(bind_body)).await;
    assert_eq!(status, 404);
    let import_path = format!("{base}/{run_id}/import");
    let import_body = json!({ "comparisonId": "missing-comparison" });
    assert_eq!(
        served
            .call("POST", &import_path, false, Some(import_body.clone()))
            .await
            .0,
        403
    );
    let (status, _) = served
        .call("POST", &import_path, true, Some(import_body))
        .await;
    assert_eq!(status, 404);
    let unchanged = served.core.list_reality_runs(&project.id).unwrap();
    assert!(unchanged[0].winning_candidate_id.is_none());

    // Cancel requires person key and transitions cleanly.
    let cancel_path = format!("{base}/{run_id}/cancel");
    assert_eq!(served.call("POST", &cancel_path, false, None).await.0, 403);
    let (status, cancelled) = served.call("POST", &cancel_path, true, None).await;
    assert_eq!(status, 200, "{cancelled}");
    assert_eq!(cancelled["status"], json!("cancelled"));
    assert!(cancelled["winningCandidateId"].is_null());
}

struct HttpVariantRunner(Vec<(orbyn_contracts::ComparisonVariant, String, String, String)>);

#[async_trait::async_trait]
impl orbyn_core::crew::counterexamples::ScenarioRunner for HttpVariantRunner {
    async fn capabilities(
        &self,
    ) -> Result<orbyn_contracts::RunnerCapabilities, orbyn_core::crew::counterexamples::RunnerFailure>
    {
        let f = orbyn_contracts::CounterexampleFixture::ReviewsSwitchIdentity;
        Ok(orbyn_contracts::RunnerCapabilities {
            name: "http-runner".into(),
            version: "1".into(),
            digest: "r".repeat(64),
            fixtures: vec![orbyn_contracts::RunnerFixture {
                fixture: f,
                version: "1".into(),
                digest: orbyn_core::crew::counterexamples::fixture_digest(f).into(),
            }],
            max_schedules: 4,
            budget_ms: 60_000,
            supports_variants: true,
        })
    }

    async fn run(
        &self,
        req: &orbyn_contracts::RunnerRequest,
        _: std::time::Duration,
        _: tokio::sync::watch::Receiver<bool>,
    ) -> Result<orbyn_contracts::RunnerResponse, orbyn_core::crew::counterexamples::RunnerFailure>
    {
        use orbyn_contracts::{ComparisonVariant as V, CounterexampleSample as S};
        let slot = req.variant.as_ref().unwrap().slot;
        let (_, commit, tree, workspace) = self.0.iter().find(|t| t.0 == slot).unwrap().clone();
        let sample = |seq: u32,
                      phase: &str,
                      sel: &str,
                      det: Option<&str>,
                      body: Option<&str>,
                      act: Vec<String>,
                      loading: bool,
                      completed: bool| S {
            seq,
            t_ms: u64::from(seq) * 16,
            phase: phase.into(),
            selected: Some(sel.into()),
            detail: det.map(str::to_owned),
            body: body.map(str::to_owned),
            actions: act,
            loading,
            completed,
            mutation_boundary: false,
        };
        let initial = || {
            sample(
                0,
                "idle",
                "old",
                Some("old"),
                Some("old"),
                vec!["old".into()],
                false,
                false,
            )
        };
        let settled = || {
            sample(
                2,
                "settled",
                "new",
                Some("new"),
                Some("new"),
                vec!["new".into()],
                false,
                true,
            )
        };
        let samples = match slot {
            V::Base | V::Combined => vec![initial(), settled()],
            V::A => vec![
                initial(),
                sample(1, "switching", "new", None, None, vec![], true, false),
                settled(),
            ],
            V::B => vec![
                initial(),
                sample(
                    1,
                    "switching",
                    "new",
                    Some("old"),
                    Some("old"),
                    vec![],
                    true,
                    false,
                ),
                settled(),
            ],
        };
        Ok(orbyn_contracts::RunnerResponse {
            ok: true,
            runner: orbyn_contracts::RunnerIdentity {
                name: "http-runner".into(),
                version: "1".into(),
                digest: "r".repeat(64),
            },
            fixture: req.fixture,
            fixture_digest: orbyn_core::crew::counterexamples::fixture_digest(req.fixture).into(),
            error: None,
            completed: true,
            samples,
            duration_ms: 42,
            observed_tree: Some(orbyn_contracts::RunnerTree {
                build_stamp: Some(orbyn_contracts::RunnerBuildStamp {
                    builder: "test-builder".into(),
                    tree_digest: format!("t{tree}"),
                    tree: tree.clone(),
                    commit: commit.clone(),
                }),
                commit,
                tree_digest: format!("t{tree}"),
                tree,
                clean: true,
                workspace,
                binary_digest: "b".repeat(64),
                ui_digest: "u".repeat(64),
            }),
        })
    }
}

#[tokio::test]
async fn reality_http_bind_and_import_progresses_run_beyond_proposed() {
    use orbyn_contracts::{
        ComparisonCandidate, ComparisonStart, ComparisonState, CounterexampleFixture as F,
        ScenarioCache, ScenarioDraft, ScenarioItem, ScenarioRule, ScenarioSpec, ScenarioStep,
    };
    let served = serve().await;
    let repo = served.dir.join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let git = |args: &[&str]| -> String {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["config", "user.name", "RealityHttp"]);
    git(&["config", "user.email", "test@example.invalid"]);
    std::fs::write(repo.join("f.txt"), "base\n").unwrap();
    git(&["add", "."]);
    git(&["commit", "-qm", "base"]);
    let base = git(&["rev-parse", "HEAD"]);
    for (br, file) in [("reality/a", "a.txt"), ("reality/b", "b.txt")] {
        git(&["checkout", "-q", "-b", br, "main"]);
        std::fs::write(repo.join(file), br).unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", br]);
    }
    let a = git(&["rev-parse", "refs/heads/reality/a"]);
    let b = git(&["rev-parse", "refs/heads/reality/b"]);
    git(&["checkout", "-q", "-b", "reality/combined", "reality/a"]);
    git(&["merge", "--no-ff", "-m", "merge", "reality/b"]);
    let combined = git(&["rev-parse", "HEAD"]);
    git(&["checkout", "-q", "main"]);
    let mut trees = Vec::new();
    for (slot, name, rev) in [
        (orbyn_contracts::ComparisonVariant::Base, "wt-base", &base),
        (orbyn_contracts::ComparisonVariant::A, "wt-a", &a),
        (orbyn_contracts::ComparisonVariant::B, "wt-b", &b),
        (
            orbyn_contracts::ComparisonVariant::Combined,
            "wt-c",
            &combined,
        ),
    ] {
        let wt = served.dir.join(name);
        git(&[
            "worktree",
            "add",
            "-q",
            "--detach",
            &wt.to_string_lossy(),
            rev,
        ]);
        trees.push((
            slot,
            rev.clone(),
            git(&["rev-parse", &format!("{rev}^{{tree}}")]),
            std::fs::canonicalize(&wt)
                .unwrap()
                .to_string_lossy()
                .into_owned(),
        ));
    }
    let project = fixtures::project(
        &served.core,
        &repo.to_string_lossy(),
        "RealityBindHttp",
        true,
    );
    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();
    let scenario = served
        .core
        .crew_counterexample_create(
            &project.id,
            ScenarioDraft {
                title: "Keep identity".into(),
                thread_id: None,
                message_id: None,
                decision_id: None,
                spec: ScenarioSpec {
                    fixture: F::ReviewsSwitchIdentity,
                    cache: ScenarioCache::Cold,
                    rule: ScenarioRule::Identity,
                    items: vec![
                        ScenarioItem {
                            key: "old".into(),
                            label: "#1".into(),
                            title: "One".into(),
                        },
                        ScenarioItem {
                            key: "new".into(),
                            label: "#2".into(),
                            title: "Two".into(),
                        },
                    ],
                    steps: vec![
                        ScenarioStep::Open,
                        ScenarioStep::Select { item: "old".into() },
                        ScenarioStep::Select { item: "new".into() },
                    ],
                },
            },
            true,
        )
        .unwrap();
    let ws_a = trees
        .iter()
        .find(|t| t.0 == orbyn_contracts::ComparisonVariant::A)
        .unwrap()
        .3
        .clone();
    let ws_b = trees
        .iter()
        .find(|t| t.0 == orbyn_contracts::ComparisonVariant::B)
        .unwrap()
        .3
        .clone();
    served
        .core
        .set_counterexample_runner_for_test(Some(Arc::new(HttpVariantRunner(trees))));
    let started = served
        .core
        .crew_counterexample_compare_start(
            &project.id,
            ComparisonStart {
                scenario_id: scenario.id,
                digest: scenario.digest,
                schedule_id: None,
                question: None,
                finding_id: None,
                thread_id: None,
                candidates: vec![
                    ComparisonCandidate {
                        id: "c-a".into(),
                        label: "A".into(),
                        paths: vec!["f.txt".into()],
                        behaviors: vec![],
                        revision: Some(a),
                    },
                    ComparisonCandidate {
                        id: "c-b".into(),
                        label: "B".into(),
                        paths: vec!["f.txt".into()],
                        behaviors: vec![],
                        revision: Some(b),
                    },
                ],
            },
        )
        .await
        .unwrap();
    let mut view = served
        .core
        .crew_counterexample_comparison(&project.id, &started.comparison.id)
        .await
        .unwrap();
    for _ in 0..100 {
        if view.comparison.state != ComparisonState::Running {
            break;
        }
        tokio::task::yield_now().await;
        view = served
            .core
            .crew_counterexample_comparison(&project.id, &started.comparison.id)
            .await
            .unwrap();
    }
    assert_eq!(
        view.comparison.state,
        ComparisonState::AwaitingDecision,
        "comparison ended as {:?}: {:?}",
        view.comparison.state,
        view.comparison.error
    );
    let base_url = format!("/api/crew/projects/{}/reality", project.id);
    let (st, run) = served
        .call(
            "POST",
            &base_url,
            true,
            Some(json!({
                "title": "Reality E2E", "requirement": "Keep identity", "baseRevision": base,
                "fixtureDigest": scenario.fixture_digest, "timeBudgetSecs": 600, "spendBudgetCents": 100,
                "candidates": [
                    { "label": "A", "worktreeBranch": "reality/a", "worktreePath": ws_a },
                    { "label": "B", "worktreeBranch": "reality/b", "worktreePath": ws_b }
                ]
            })),
        )
        .await;
    assert_eq!(st, 200, "{run}");
    let run_id = run["id"].as_str().unwrap();
    let cand_id = |lbl: &str| {
        run["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["label"] == lbl)
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let bind_body = json!({
        "comparisonId": started.comparison.id,
        "candidateMap": [
            { "comparisonCandidateId": "c-a", "realityCandidateId": cand_id("A") },
            { "comparisonCandidateId": "c-b", "realityCandidateId": cand_id("B") }
        ]
    });
    assert_eq!(
        served
            .call(
                "POST",
                &format!("{base_url}/{run_id}/bind"),
                false,
                Some(bind_body.clone())
            )
            .await
            .0,
        403
    );
    let (st, bound) = served
        .call(
            "POST",
            &format!("{base_url}/{run_id}/bind"),
            true,
            Some(bind_body),
        )
        .await;
    assert_eq!(st, 200, "{bound}");
    assert_eq!(bound["state"], "bound");
    let gate = |args: &[&str]| json!({ "program": "git", "args": args, "timeoutSecs": 30 });
    let import_body = json!({
        "comparisonId": started.comparison.id,
        "gateProfile": {
            "unmetered": true,
            "tests": gate(&["status", "--porcelain"]),
            "migration": gate(&["rev-parse", "HEAD"]),
            "security": gate(&["diff", "--exit-code"])
        }
    });
    assert_eq!(
        served
            .call(
                "POST",
                &format!("{base_url}/{run_id}/import"),
                false,
                Some(import_body.clone())
            )
            .await
            .0,
        403
    );
    let (st, compared) = served
        .call(
            "POST",
            &format!("{base_url}/{run_id}/import"),
            true,
            Some(import_body),
        )
        .await;
    assert_eq!(st, 200, "{compared}");
    assert_eq!(compared["status"], "compared");
    assert!(
        compared["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["status"] == "passed")
    );
}
