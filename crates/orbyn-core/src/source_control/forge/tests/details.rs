use std::path::Path;

use super::*;

#[tokio::test]
async fn details_core_cache_and_wire_keep_unknown_distinct_from_zero() {
    use orbyn_contracts::{PullDetailsRef, PullDetailsRequest};
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering},
    };
    let dir = crate::testing::TempDir::new();
    let folder = dir.path().join("repo");
    std::fs::create_dir(&folder).unwrap();
    crate::testing::run_git(&folder, &["init", "-q", "-b", "main"]);
    crate::testing::run_git(
        &folder,
        &[
            "remote",
            "add",
            "origin",
            "https://github.com/example/fixture.git",
        ],
    );
    let mut config = crate::CoreConfig::new(dir.path().join("data"), "http://127.0.0.1:1".into());
    config.engines.lookup_latest = false;
    config.engines.known_engine_ids = Some(Vec::new());
    let core = crate::Core::open(config).unwrap();
    let project = core
        .store
        .add_project(crate::store::NewProject {
            path: folder.to_str().unwrap(),
            name: "fixture",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    core.store.trust_project(&project.id, "fixture").unwrap();
    let answer = Arc::new(Mutex::new(details_response()));
    answer.lock().unwrap()["data"]["repository"]["p3"]["reviews"]["pageInfo"]["hasNextPage"] =
        true.into();
    let calls = Arc::new(AtomicUsize::new(0));
    let (read_answer, read_calls) = (answer.clone(), calls.clone());
    let fixture = Arc::new(move |forge, _cwd: &Path, args: &[&str]| {
        assert_eq!(forge, Forge::GitHub);
        assert_eq!(&args[..2], &["api", "graphql"]);
        assert!(args.last().unwrap().contains("pageInfo{hasNextPage}"));
        read_calls.fetch_add(1, Ordering::SeqCst);
        Ok(read_answer.lock().unwrap().to_string())
    });
    super::super::process::with_crew_fixture(fixture, async {
        let mut request = PullDetailsRequest {
            pulls: [3, 4, 3]
                .into_iter()
                .map(|number| PullDetailsRef {
                    project_id: project.id.clone(),
                    repo_id: None,
                    number,
                    updated_at: Some("unchanged".into()),
                })
                .collect(),
            fresh: false,
        };
        let first = core.pull_details(&request).await.unwrap();
        assert_eq!(first.details.len(), 2);
        let wire = serde_json::to_value(&first).unwrap();
        let rows = wire["details"].as_array().unwrap();
        assert!(
            rows.iter()
                .find(|r| r["number"] == 3)
                .unwrap()
                .get("comment_count")
                .is_none()
        );
        assert_eq!(
            rows.iter().find(|r| r["number"] == 4).unwrap()["comment_count"],
            0
        );
        assert_eq!(
            core.pull_details(&request).await.unwrap().details,
            first.details
        );
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        *answer.lock().unwrap() = details_response();
        request.fresh = true;
        let complete = core.pull_details(&request).await.unwrap();
        assert_eq!(
            complete
                .details
                .iter()
                .find(|r| r.number == 3)
                .unwrap()
                .comment_count,
            Some(5)
        );
        assert_eq!(calls.load(Ordering::SeqCst), 2);
    })
    .await;
}
