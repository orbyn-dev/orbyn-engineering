use std::path::Path;

use serde_json::json;

use super::super::providers::github::parse_github_revision;
use super::super::pulls::revision_files;
use super::super::*;
use orbyn_util::error::CoreError;

#[test]
fn a_github_commit_reads_its_first_line_and_login() {
    let revision = parse_github_revision(&json!({
        "sha": "abc",
        "author": { "login": "ada" },
        "commit": { "message": "Rename it\n\nBecause.", "committer": { "date": "2026-10-01T00:00:00Z" } },
    }));
    assert_eq!(revision.message, "Rename it");
    assert_eq!(revision.author.as_deref(), Some("ada"));
    assert_eq!(
        revision.committed_at.as_deref(),
        Some("2026-10-01T00:00:00Z")
    );
}

#[tokio::test]
async fn a_hash_with_anything_else_in_it_never_reaches_the_forge() {
    let refused = revision_files(Forge::GitHub, Path::new("."), "abc/../x").await;
    assert!(matches!(refused, Err(CoreError::Invalid(_))));
}

#[tokio::test]
async fn delete_branch_validates_and_encodes_head_ref() {
    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Vec<String>>::new()));
    let capture = calls.clone();
    let fixture = std::sync::Arc::new(
        move |_forge: Forge,
              _cwd: &Path,
              args: &[&str],
              _input: Option<&str>|
              -> orbyn_util::error::Result<String> {
            capture
                .lock()
                .unwrap()
                .push(args.iter().map(|s| (*s).to_owned()).collect());
            Ok(String::new())
        },
    );

    for bad in ["", "../tags/v1", "main?force=1", "main#frag", "a//b", "a b"] {
        let err = with_crew_input_fixture(fixture.clone(), async {
            pull_action(Forge::GitHub, Path::new("."), 1, "delete_branch", bad).await
        })
        .await
        .unwrap_err();
        assert!(matches!(err, CoreError::Invalid(_)), "{bad}: {err:?}");
    }
    assert!(calls.lock().unwrap().is_empty());

    with_crew_input_fixture(fixture, async {
        pull_action(
            Forge::GitHub,
            Path::new("."),
            1,
            "delete_branch",
            "feat/a+b",
        )
        .await
    })
    .await
    .unwrap();
    let seen = calls.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert_eq!(
        seen[0],
        vec![
            "api",
            "-X",
            "DELETE",
            "repos/{owner}/{repo}/git/refs/heads/feat/a%2Bb",
        ]
    );
}

#[tokio::test]
async fn add_comment_enforces_expected_head_on_github_inline_comments() {
    let posted = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let posted_flag = posted.clone();
    let fixture = std::sync::Arc::new(
        move |_forge: Forge,
              _cwd: &Path,
              args: &[&str],
              _input: Option<&str>|
              -> orbyn_util::error::Result<String> {
            if args.first().copied() == Some("pr") && args.get(1).copied() == Some("view") {
                return Ok(json!({
                    "number": 7,
                    "title": "PR",
                    "state": "OPEN",
                    "url": "https://github.com/o/r/pull/7",
                    "headRefName": "feat",
                    "headRefOid": "new-sha-222",
                    "baseRefName": "main",
                    "baseRefOid": "base-sha-000"
                })
                .to_string());
            }
            if args.contains(&"POST") {
                posted_flag.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            Ok("{}".to_owned())
        },
    );

    let req = orbyn_contracts::AddPullComment {
        body: "nit".into(),
        path: Some("src/lib.rs".into()),
        line: Some(12),
        reply_to: None,
        expected_head: Some("old-sha-111".into()),
    };
    let err = with_crew_input_fixture(fixture, async {
        add_comment(Forge::GitHub, Path::new("."), 7, &req).await
    })
    .await
    .unwrap_err();
    assert!(matches!(err, CoreError::PullHeadChanged), "{err:?}");
    assert!(
        !posted.load(std::sync::atomic::Ordering::SeqCst),
        "stale expected_head must abort before posting inline comment"
    );
}
