use super::*;

#[test]
fn ci_needs_every_configured_check_at_the_actual_head_and_base() {
    let mut receipt = CrewPullReceipt {
        host: "fixture.invalid".into(),
        repository: "fixture/repo".into(),
        number: 1,
        source: "crew-task".into(),
        target: "main".into(),
        head: "a".repeat(40),
        base: "b".repeat(40),
        state: "open".into(),
        merge_commit: None,
        checks: vec![CrewCheckReceipt {
            name: "rust".into(),
            head: "a".repeat(40),
            state: CrewCheckState::Success,
        }],
    };
    let required = vec!["rust".into()];
    assert!(crew_ci_green(
        &receipt,
        &required,
        &"a".repeat(40),
        &"b".repeat(40)
    ));
    assert!(!crew_ci_green(&receipt, &[], &receipt.head, &receipt.base));
    assert!(!crew_ci_green(
        &receipt,
        &["web".into()],
        &receipt.head,
        &receipt.base
    ));
    assert!(!crew_ci_green(
        &receipt,
        &required,
        &"c".repeat(40),
        &receipt.base
    ));
    assert!(!crew_ci_green(
        &receipt,
        &required,
        &receipt.head,
        &"c".repeat(40)
    ));
    receipt.checks[0].state = CrewCheckState::Failed;
    assert!(!crew_ci_green(
        &receipt,
        &required,
        &receipt.head,
        &receipt.base
    ));
    receipt.checks[0].state = CrewCheckState::Success;
    receipt.checks[0].head = "c".repeat(40);
    assert!(!crew_ci_green(
        &receipt,
        &required,
        &receipt.head,
        &receipt.base
    ));
    receipt.checks.clear();
    assert!(!crew_ci_green(
        &receipt,
        &required,
        &receipt.head,
        &receipt.base
    ));
}

fn check(name: &str, state: CrewCheckState) -> CrewCheckReceipt {
    CrewCheckReceipt {
        name: name.into(),
        head: "a".repeat(40),
        state,
    }
}

fn green(checks: Vec<CrewCheckReceipt>, required: &[&str]) -> bool {
    let receipt = CrewPullReceipt {
        host: "fixture.invalid".into(),
        repository: "fixture/repo".into(),
        number: 1,
        source: "crew-task".into(),
        target: "main".into(),
        head: "a".repeat(40),
        base: "b".repeat(40),
        state: "open".into(),
        merge_commit: None,
        checks,
    };
    let required: Vec<String> = required.iter().map(|n| (*n).to_owned()).collect();
    crew_ci_green(&receipt, &required, &"a".repeat(40), &"b".repeat(40))
}

#[test]
fn skipped_and_neutral_checks_do_not_block_when_required_ones_pass() {
    use CrewCheckState::*;
    assert!(green(
        vec![
            check("Rust", Success),
            check("Web build", Neutral),
            check("Desktop cache warm", Neutral),
        ],
        &["Rust"]
    ));
}

#[test]
fn a_skipped_or_pending_required_check_or_a_missing_one_is_not_green() {
    use CrewCheckState::*;
    assert!(!green(vec![check("Rust", Neutral)], &["Rust"]));
    assert!(!green(vec![check("Rust", Pending)], &["Rust"]));
    assert!(!green(vec![check("Web build", Success)], &["Rust"]));
}

#[test]
fn another_failed_or_pending_check_is_not_green() {
    use CrewCheckState::*;
    assert!(!green(
        vec![check("Rust", Success), check("Lint", Failed)],
        &["Rust"]
    ));
    assert!(!green(
        vec![check("Rust", Success), check("Lint", Pending)],
        &["Rust"]
    ));
}

#[test]
fn check_states_map_from_github_and_gitlab_words() {
    use CrewCheckState::*;
    use serde_json::json;
    assert_eq!(
        CrewCheckState::github_run(&json!("queued"), &json!(null)),
        Pending
    );
    assert_eq!(
        CrewCheckState::github_run(&json!("completed"), &json!("skipped")),
        Neutral
    );
    assert_eq!(
        CrewCheckState::github_run(&json!("completed"), &json!("neutral")),
        Neutral
    );
    for bad in [
        "failure",
        "cancelled",
        "timed_out",
        "action_required",
        "stale",
    ] {
        assert_eq!(
            CrewCheckState::github_run(&json!("completed"), &json!(bad)),
            Failed
        );
    }
    assert_eq!(CrewCheckState::github_status(&json!("pending")), Pending);
    assert_eq!(CrewCheckState::github_status(&json!("error")), Failed);
    assert_eq!(CrewCheckState::gitlab(&json!("skipped")), Neutral);
    assert_eq!(CrewCheckState::gitlab(&json!("running")), Pending);
    assert_eq!(CrewCheckState::gitlab(&json!("canceled")), Failed);
}

#[tokio::test]
async fn gitlab_pipeline_receipt_pins_head_and_refuses_missing_pipeline() {
    use std::sync::Arc;
    let context =
        CrewRepository::from_remote("https://gitlab.fixture.invalid/fixture/repo.git").unwrap();
    let fixture = Arc::new(|_: Forge, _: &Path, args: &[&str]| -> Result<String> {
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--hostname", "gitlab.fixture.invalid"])
        );
        let value = match args {
            ["api", path, ..] if path.ends_with("/merge_requests/7") => {
                serde_json::json!({"iid":7,"source_project_id":1,"target_project_id":1,"source_branch":"crew/task","target_branch":"main","sha":"a".repeat(40),"state":"opened","head_pipeline":{"id":9,"sha":"a".repeat(40),"status":"success"}})
            }
            ["api", path, ..] if *path == "projects/fixture%2Frepo" => {
                serde_json::json!({"id":1,"path_with_namespace":"fixture/repo"})
            }
            ["api", path, ..] if path.ends_with("/branches/main") => {
                serde_json::json!({"commit":{"id":"b".repeat(40)}})
            }
            ["api", path, ..] if path.contains("/pipelines/9/jobs") => {
                serde_json::json!([{"name":"ci","status":"success"}])
            }
            _ => panic!("unexpected fake glab call {args:?}"),
        };
        Ok(value.to_string())
    });
    super::super::process::with_crew_fixture(fixture, async {
        let receipt = crew_pull(&context, Path::new("owned-fixture"), 7)
            .await
            .unwrap();
        assert!(crew_ci_green(
            &receipt,
            &["ci".into()],
            &"a".repeat(40),
            &"b".repeat(40)
        ));
    })
    .await;
    let missing = Arc::new(|_: Forge, _: &Path, args: &[&str]| -> Result<String> {
        if args[1].contains("/merge_requests/") {
            Ok(serde_json::json!({"iid":7,"source_project_id":1,"target_project_id":1,"source_branch":"crew/task","target_branch":"main","sha":"a".repeat(40),"state":"opened"}).to_string())
        } else if args[1] == "projects/fixture%2Frepo" {
            Ok(serde_json::json!({"id":1,"path_with_namespace":"fixture/repo"}).to_string())
        } else {
            Ok(serde_json::json!({"commit":{"id":"b".repeat(40)}}).to_string())
        }
    });
    super::super::process::with_crew_fixture(missing, async {
        assert!(
            crew_pull(&context, Path::new("owned-fixture"), 7)
                .await
                .is_err()
        );
    })
    .await;
}

#[test]
fn origin_identity_is_canonical_and_credential_urls_are_refused() {
    for remote in [
        "https://github.com/owner/repo.git",
        "git@github.com:owner/repo.git",
        "ssh://git@github.com/owner/repo.git",
    ] {
        let context = CrewRepository::from_remote(remote).unwrap();
        assert_eq!(context.selector(), "github.com/owner/repo");
        assert_eq!(context.api_root(), "repos/owner/repo");
    }
    for remote in [
        "https://user:secret@github.com/owner/repo.git",
        "https://github.com/owner/repo?token=secret",
        "file:///private/repo",
        "https://github.com/owner/../repo",
        "https://github.com/owner/repo/extra",
    ] {
        assert!(CrewRepository::from_remote(remote).is_err(), "{remote}");
    }
}

#[tokio::test]
async fn matching_foreign_source_and_target_cannot_substitute_for_origin() {
    use std::sync::Arc;
    let context = CrewRepository::from_remote("https://github.com/intended/repo.git").unwrap();
    let fixture = Arc::new(|_: Forge, _: &Path, args: &[&str]| -> Result<String> {
        assert_eq!(
            args,
            [
                "api",
                "repos/intended/repo/pulls/7",
                "--hostname",
                "github.com"
            ]
        );
        Ok(serde_json::json!({"number":7,"head":{"repo":{"full_name":"foreign/repo"}},"base":{"repo":{"full_name":"foreign/repo"}}}).to_string())
    });
    super::super::process::with_crew_fixture(fixture, async {
        let error = crew_pull(&context, Path::new("owned-fixture"), 7)
            .await
            .unwrap_err();
        assert!(error.public_message().contains("foreign"));
    })
    .await;
}
