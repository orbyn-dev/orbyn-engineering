//! HTTP transport tests for `POST /api/crew/projects/{id}/reality/{run_id}/complexity`.

use std::{fs, path::Path};

use orbyn_core::crew::fixtures;
use serde_json::{Value, json};

use crate::routes::fixture;

const BASE_RS: &str = "\
fn fetch_user(c: bool, n: u32) -> Result<u32, &'static str> { let mut i = 0; while i < n { if c { return Err(\"c\"); } if i > 0 && i % 2 == 0 { step()?; } else if i == 1 { return Ok(1); } i += 1; } Err(\"x\") }\n\
fn fetch_orders(c: bool, n: u32) -> Result<u32, &'static str> { let mut i = 0; while i < n { if c { return Err(\"c\"); } if i > 0 && i % 2 == 0 { step()?; } else if i == 1 { return Ok(2); } i += 1; } Err(\"x\") }\n";
const CALLS_RS: &str = "fn fetch_user(c: bool, n: u32) -> Result<u32, &'static str> { retry(c, n, 1) }\nfn fetch_orders(c: bool, n: u32) -> Result<u32, &'static str> { retry(c, n, 2) }\n";
const HELPER_RS: &str = "pub fn retry(c: bool, n: u32, ok: u32) -> Result<u32, &'static str> { let mut i = 0; while i < n { if c { return Err(\"c\"); } if i > 0 && i % 2 == 0 { step()?; } else if i == 1 { return Ok(ok); } i += 1; } Err(\"x\") }\n";
const SHUFFLE_RS: &str = "fn fetch_user() { h1(); }\nfn fetch_orders() { h2(); }\n";

fn git(repo: &Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn setup_repo(repo: &Path) -> String {
    fs::create_dir_all(repo.join("src")).unwrap();
    git(repo, &["init", "-q", "-b", "main"]);
    git(repo, &["config", "user.name", "RealityHttp"]);
    git(repo, &["config", "user.email", "test@example.invalid"]);
    fs::write(repo.join("src/client.rs"), BASE_RS).unwrap();
    git(repo, &["add", "."]);
    git(repo, &["commit", "-qm", "base"]);
    let base = git(repo, &["rev-parse", "HEAD"]);

    git(repo, &["checkout", "-qb", "reality/shared", "main"]);
    fs::write(repo.join("src/client.rs"), CALLS_RS).unwrap();
    fs::write(repo.join("src/helper.rs"), HELPER_RS).unwrap();
    git(repo, &["add", "."]);
    git(repo, &["commit", "-qm", "shared"]);

    git(repo, &["checkout", "-qb", "reality/shuffle", "main"]);
    fs::write(repo.join("src/client.rs"), SHUFFLE_RS).unwrap();
    fs::write(repo.join("src/shuffle_helper.rs"), BASE_RS).unwrap();
    git(repo, &["add", "."]);
    git(repo, &["commit", "-qm", "shuffle"]);

    git(repo, &["checkout", "-q", "main"]);
    base
}

#[tokio::test]
async fn reality_complexity_route_gates_crew_preview_auth_person_and_returns_report() {
    let preview_off = fixture::serve_crew_with(
        "orbynd-crew-reality-complexity-off",
        false,
        false,
        fixture::person_access("person-key"),
    );
    let (status, _) = preview_off
        .call_person(
            "POST",
            "/api/crew/projects/proj-1/reality/run-1/complexity",
            Some(json!({})),
            true,
        )
        .await;
    assert_eq!(status, 404);

    let served = fixture::serve_crew_with(
        "orbynd-crew-reality-complexity",
        true,
        false,
        fixture::person_access("person-key"),
    );
    let repo = served.dir.join("repo");
    let base = setup_repo(&repo);
    let project = fixtures::project(&served.core, &repo.to_string_lossy(), "RealityCx", true);
    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();

    let runs_url = format!("/api/crew/projects/{}/reality", project.id);
    let (status, run) = served
        .call_person(
            "POST",
            &runs_url,
            Some(json!({
                "title": "Complexity eval",
                "requirement": "Reduce decision points safely",
                "baseRevision": base,
                "fixtureDigest": "f".repeat(64),
                "timeBudgetSecs": 600,
                "spendBudgetCents": 0,
                "candidates": [
                    { "label": "Shared", "worktreeBranch": "reality/shared" },
                    { "label": "Shuffle", "worktreeBranch": "reality/shuffle" }
                ]
            })),
            true,
        )
        .await;
    assert_eq!(status, 200, "{run}");
    let run_id = run["id"].as_str().unwrap();
    let shared_id = run["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["label"] == "Shared")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_owned();

    let url = format!("{runs_url}/{run_id}/complexity");
    let body = json!({
        "minDecisionReductionPct": 20,
        "measuredChecks": [
            {
                "candidate": "reality/shared",
                "functionalPassed": true,
                "cancellationPassed": true,
                "coverageComplete": true,
                "elapsedMs": 30
            },
            {
                "candidate": "reality/shuffle",
                "functionalPassed": true,
                "cancellationPassed": true,
                "coverageComplete": true,
                "elapsedMs": 35
            }
        ],
        "budgetMs": 200
    });

    // Missing bearer token -> 401.
    let unauth = reqwest::Client::new()
        .post(format!("http://127.0.0.1:{}{url}", served.port))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(unauth.status().as_u16(), 401);

    // Bearer token without person key -> 403.
    let (status, _) = served
        .call_person("POST", &url, Some(body.clone()), false)
        .await;
    assert_eq!(status, 403);

    // Authorized POST -> 200 with deterministic read-only report.
    let (status, report): (u16, Value) = served.call_person("POST", &url, Some(body), true).await;
    assert_eq!(status, 200, "{report}");
    assert_eq!(report["runId"], json!(run_id));
    assert_eq!(report["baselineDecisionPoints"], json!(12));
    assert_eq!(report["recommendedCandidate"], json!(shared_id));
    assert_eq!(report["humanAdoptionRequired"], json!(true));
    let candidates = report["candidates"].as_array().unwrap();
    let shared = candidates
        .iter()
        .find(|c| c["worktreeBranch"] == "reality/shared")
        .unwrap();
    assert_eq!(shared["totalDecisionPoints"], json!(6));
    assert_eq!(shared["checksPreserved"], json!(true));
    assert_eq!(shared["rejectionReasons"], json!([]));
    let shuffle = candidates
        .iter()
        .find(|c| c["worktreeBranch"] == "reality/shuffle")
        .unwrap();
    assert_eq!(
        shuffle["rejectionReasons"],
        json!(["complexity_shuffled_into_helpers"])
    );
    assert_eq!(git(&repo, &["symbolic-ref", "--short", "HEAD"]), "main");
    assert!(!repo.join("src/helper.rs").exists());
}
