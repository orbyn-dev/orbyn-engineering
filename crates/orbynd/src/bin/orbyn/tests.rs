use serde_json::json;

use super::client::encoded;
use super::launch::inside_git_repo;
use super::update::checked_app_request;

#[test]
fn ids_cannot_change_the_path_they_go_into() {
    assert_eq!(encoded("a/../b c"), "a%2F..%2Fb%20c");
}

#[test]
fn update_consent_requires_the_checked_release_and_a_valid_operation() {
    for app in [
        json!({}),
        json!({"release_id":null,"operation":0}),
        json!({"release_id":"","operation":0}),
        json!({"release_id":" ","operation":0}),
        json!({"release_id":42,"operation":0}),
        json!({"release_id":"r1"}),
        json!({"release_id":"r1","operation":null}),
        json!({"release_id":"r1","operation":-1}),
        json!({"release_id":"r1","operation":"0"}),
        json!({"release_id":"r1","operation":0.5}),
        json!({"release_id":"r1","operation":u64::from(u32::MAX)+1}),
    ] {
        assert_eq!(
            checked_app_request(&app).unwrap_err().message,
            "The service did not identify the checked update. Check again before updating.",
            "{app}"
        );
    }
    for operation in [0, u32::MAX] {
        let selected =
            checked_app_request(&json!({"release_id":"checked-release","operation":operation}))
                .unwrap_or_else(|failure| panic!("{}", failure.message));
        assert_eq!(selected.release_id, "checked-release");
        assert_eq!(selected.operation, operation);
    }
}

#[test]
fn inside_git_repo_walks_up_from_a_nested_folder() {
    let root = std::env::temp_dir().join(format!(
        "orbyn-inside-git-repo-{}",
        orbyn_core::util::new_id()
    ));
    let nested = root.join("src").join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    assert!(!inside_git_repo(&nested), "no .git yet");
    std::fs::create_dir(root.join(".git")).unwrap();
    assert!(inside_git_repo(&nested));
    std::fs::remove_dir_all(&root).unwrap();
}
