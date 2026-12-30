//! HTTP transport tests for Engineering Time Machine (`/api/crew/projects/{id}/time-machine/replay`).

use std::path::Path;
use std::process::Command;

use orbyn_core::crew::fixtures;
use serde_json::json;

use super::fixture;

fn run_git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git command runs");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn seed_git_repo(repo: &Path) -> [String; 4] {
    run_git(repo, &["init", "-q"]);
    run_git(repo, &["config", "user.email", "tm@example.com"]);
    run_git(repo, &["config", "user.name", "TM"]);
    let write = |name: &str, text: &str| std::fs::write(repo.join(name), text).unwrap();
    let commit = |msg: &str| {
        run_git(repo, &["add", "."]);
        run_git(repo, &["commit", "-q", "-m", msg]);
        run_git(repo, &["rev-parse", "HEAD"])
    };
    write("core.txt", "v1\n");
    write("pipeline.rs", "fn r() {\n init();\n}\n");
    let c1 = commit("base");
    write("cache.rs", "fn get() -> i32 { 1 }\n");
    write("pipeline.rs", "fn r() {\n cache::get();\n init();\n}\n");
    let c2 = commit("add-cache");
    write("search.rs", "fn q() -> bool { true }\n");
    let c3 = commit("add-search");
    write("cache.rs", "fn get() -> i32 { 2 }\n");
    write(
        "pipeline.rs",
        "fn r() {\n export(cache::get());\n init();\n}\n",
    );
    let c4 = commit("add-export");
    [c1, c2, c3, c4]
}

#[tokio::test]
async fn time_machine_replay_enforces_preview_person_and_never_touches_source_repo() {
    let repo_dir = fixture::TempDir::new("tm-repo");
    let [_, c_cache, c_search, c_export] = seed_git_repo(repo_dir.path());
    let head_before = run_git(repo_dir.path(), &["rev-parse", "HEAD"]);
    let rev_list_before = run_git(repo_dir.path(), &["rev-list", "--all"]);

    // 1. Crew Preview off -> 404.
    let preview_off = fixture::serve_crew_with(
        "orbynd-crew-tm-off",
        false,
        false,
        fixture::person_access("person-key"),
    );
    let p_off = fixtures::project(
        &preview_off.core,
        &repo_dir.path().to_string_lossy(),
        "TM",
        true,
    );
    let off_path = format!("/api/crew/projects/{}/time-machine/replay", p_off.id);
    assert_eq!(
        preview_off
            .call_person(
                "POST",
                &off_path,
                Some(json!({ "targetCommit": c_cache })),
                true
            )
            .await
            .0,
        404
    );

    // 2. Crew Preview on -> auth + person + remote + trust + authorized POST -> 200.
    let served = fixture::serve_crew_with(
        "orbynd-crew-tm-on",
        true,
        false,
        fixture::person_access("person-key"),
    );
    let project = fixtures::project(&served.core, &repo_dir.path().to_string_lossy(), "TM", true);
    let path = format!("/api/crew/projects/{}/time-machine/replay", project.id);
    let body = json!({ "targetCommit": c_cache, "maxCommits": 16, "timeoutMs": 30000 });

    // Missing service token -> 401.
    assert_eq!(
        served
            .call_as("POST", &path, Some(body.clone()), None, Some("person-key"))
            .await
            .0,
        401
    );
    // Missing person key -> 403.
    assert_eq!(
        served
            .call_person("POST", &path, Some(body.clone()), false)
            .await
            .0,
        403
    );
    // Untrusted project -> 403.
    assert_eq!(
        served
            .call_person("POST", &path, Some(body.clone()), true)
            .await
            .0,
        403
    );

    // Remote viewer -> 403 local_only.
    let remote = fixture::serve_crew_with(
        "orbynd-crew-tm-remote",
        true,
        true,
        fixture::person_access("person-key"),
    );
    let remote_project =
        fixtures::project(&remote.core, &repo_dir.path().to_string_lossy(), "TM", true);
    remote
        .core
        .store
        .trust_project(&remote_project.id, "test")
        .unwrap();
    let (remote_status, remote_body) = remote
        .call_person(
            "POST",
            &format!(
                "/api/crew/projects/{}/time-machine/replay",
                remote_project.id
            ),
            Some(body.clone()),
            true,
        )
        .await;
    assert_eq!(remote_status, 403);
    assert_eq!(remote_body["code"], "local_only");

    // Trust project and run authorized replay -> 200.
    served
        .core
        .store
        .trust_project(&project.id, "test")
        .unwrap();
    let (status, resp) = served.call_person("POST", &path, Some(body), true).await;
    assert_eq!(status, 200, "{resp}");
    assert_eq!(resp["status"], "stoppedIncompatible");
    assert_eq!(resp["targetCommit"], c_cache);
    assert_eq!(resp["sourceRepoUntouched"], true);
    assert_eq!(resp["gitReplayOk"], false);
    assert_eq!(resp["buildStatus"], "notRun");
    assert_eq!(resp["testStatus"], "notRun");
    assert_eq!(resp["behaviorallyVerified"], false);
    assert!(
        resp["preservedIndependentFeatures"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(
        !resp["gitReplayedCapabilities"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(resp["firstIncompatibleCommit"]["commitId"], c_export);
    assert!(
        resp["survivingTreePaths"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p == "search.rs")
    );
    assert!(!resp["conflictFiles"].as_array().unwrap().is_empty());
    assert!(!resp["dependencyTrace"].as_array().unwrap().is_empty());
    assert_eq!(resp["directRevertComparison"]["clean"], false);

    // Bounded tipRef replay omits target cleanly -> 200 (still notRun/unverified without profile).
    let (clean_status, clean_resp) = served
        .call_person(
            "POST",
            &path,
            Some(json!({ "targetCommit": c_cache, "tipRef": c_search })),
            true,
        )
        .await;
    assert_eq!(clean_status, 200, "{clean_resp}");
    assert_eq!(clean_resp["status"], "completedClean");
    assert_eq!(clean_resp["gitReplayOk"], true);
    assert_eq!(clean_resp["buildStatus"], "notRun");
    assert_eq!(clean_resp["testStatus"], "notRun");
    assert_eq!(clean_resp["behaviorallyVerified"], false);
    assert!(
        clean_resp["preservedIndependentFeatures"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(clean_resp["sourceRepoUntouched"], true);
    assert!(clean_resp["firstIncompatibleCommit"].is_null());

    // Arbitrary shell command field is rejected by deny_unknown_fields -> 4xx.
    let (bad_status, _) = served
        .call_person(
            "POST",
            &path,
            Some(json!({ "targetCommit": c_cache, "verifyCommand": "echo pwn" })),
            true,
        )
        .await;
    assert!(bad_status == 400 || bad_status == 422, "{bad_status}");

    // Source repository history is untouched.
    assert_eq!(
        run_git(repo_dir.path(), &["rev-parse", "HEAD"]),
        head_before
    );
    assert_eq!(
        run_git(repo_dir.path(), &["rev-list", "--all"]),
        rev_list_before
    );
}
