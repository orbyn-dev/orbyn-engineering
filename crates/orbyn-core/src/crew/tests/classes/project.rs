//! Data classes read by project (slice 4i): the thread-or-project choice, the project read against the thread read, the
//! default branch pin and the refusals. Fake engines only; the only processes are `git`.

use std::sync::Arc;

use orbyn_contracts as wire;
use serde_json::Value;

use crate::crew::tests::classes::support::{commit_crew, file, pin_origin_here, rule, two};
use crate::crew::tests::support::harness::{Turn, World, world_with};

fn project_of(w: &World) -> String {
    w.core.store.thread(&w.lead).unwrap().project_id
}

/// The read's row for `path`: the read lists the paths the caller asked for, so a test finds the path it asked about
/// rather than reading a place in that list.
fn path_row<'a>(test: &'a wire::CrewClassTest, path: &str) -> &'a wire::CrewClassTestPath {
    test.paths
        .iter()
        .find(|row| row.path == path)
        .unwrap_or_else(|| panic!("the read has no {path} row: {:?}", test.paths))
}

#[tokio::test]
async fn host_notes_read_the_committed_project_and_thread_file_without_blocking_classes() {
    let w = two().await;
    commit_crew(
        &w.repo,
        r#"{"allowed_hosts":["collector","hidden:443","*.com"]}"#,
    );
    std::fs::write(w.repo.join(".orbyn/crew.json"), r#"{"allowed_hosts":[]}"#).unwrap();
    let project = project_of(&w);
    let by_project = w
        .core
        .crew_classes_view(None, Some(&project))
        .await
        .unwrap();
    let by_thread = w.core.crew_classes_view(Some(&w.lead), None).await.unwrap();
    assert_eq!(by_project.notes.len(), 2);
    assert_eq!(by_project.notes, by_thread.notes);
    assert!(by_project.problems.is_empty() && by_project.rules.is_empty());
    assert!(by_project.working_copy_differs);
    assert!(!by_project.notes.join(" ").contains("hidden:443"));
    let hosts =
        crate::crew::autopilot::read_allowed_hosts(&w.repo, by_project.commit.as_deref()).await;
    assert_eq!(hosts, ["collector", "*.com"]);
}

/// A view as JSON without the two fields that only say how it was asked for.
fn asked_neutrally(view: &impl serde::Serialize) -> Value {
    let mut value = serde_json::to_value(view).unwrap();
    let map = value.as_object_mut().unwrap();
    map.remove("thread");
    map.remove("worktree");
    value
}

#[tokio::test]
async fn a_class_read_names_a_thread_or_a_project_and_nothing_else() {
    let w = two().await;
    let project = project_of(&w);
    let (thread, project) = (Some(w.lead.as_str()), Some(project.as_str()));
    let invalid = |error: crate::error::CoreError| match error {
        crate::error::CoreError::Invalid(words) => words,
        other => panic!("not a refusal: {other:?}"),
    };
    let both = w.core.crew_classes_view(thread, project).await.unwrap_err();
    assert_eq!(invalid(both), "give thread or project, not both");
    let neither = w.core.crew_classes_view(None, None).await.unwrap_err();
    assert_eq!(invalid(neither), "thread or project is required");
    let paths = ["a".to_owned()];
    let both = w.core.crew_class_test(thread, project, &paths).await;
    assert_eq!(
        invalid(both.unwrap_err()),
        "give thread or project, not both"
    );
    let neither = w.core.crew_class_test(None, None, &paths).await;
    assert_eq!(
        invalid(neither.unwrap_err()),
        "thread or project is required"
    );
    for bad in ["a b", "../x", "", "a/b"] {
        let one = w.core.crew_classes_view(None, Some(bad)).await;
        assert_eq!(invalid(one.unwrap_err()), "that id is not valid", "{bad}");
        let one = w.core.crew_class_test(None, Some(bad), &paths).await;
        assert_eq!(invalid(one.unwrap_err()), "that id is not valid", "{bad}");
    }
    let unknown = w.core.crew_classes_view(None, Some("nope")).await;
    assert!(matches!(unknown, Err(crate::error::CoreError::NotFound(_))));
    let unknown = w.core.crew_class_test(None, Some("nope"), &paths).await;
    assert!(matches!(unknown, Err(crate::error::CoreError::NotFound(_))));
    // The flag still hides it all, whatever was asked.
    let off = world_with(false, Arc::new(|_, _| Turn::Hang), &[("alpha", false)]).await;
    for result in [
        off.core.crew_classes_view(None, None).await.map(|_| ()),
        off.core
            .crew_classes_view(None, Some("p"))
            .await
            .map(|_| ()),
    ] {
        assert!(matches!(result, Err(crate::error::CoreError::NotFound(_))));
    }
}

#[tokio::test]
async fn a_project_read_equals_the_thread_read_of_the_same_checkout() {
    let w = two().await;
    commit_crew(
        &w.repo,
        &file(vec![rule("auth", &["src/auth/**"], &["bravo"])]),
    );
    // A working copy edit that is not committed shows on both reads alike.
    std::fs::write(
        w.repo.join(".orbyn/crew.json"),
        file(vec![rule("auth", &["src/auth/**"], &["alpha", "bravo"])]),
    )
    .unwrap();
    let project = project_of(&w);
    let by_thread = w.core.crew_classes_view(Some(&w.lead), None).await.unwrap();
    let by_project = w
        .core
        .crew_classes_view(None, Some(&project))
        .await
        .unwrap();
    assert_eq!(by_thread.thread.as_deref(), Some(w.lead.as_str()));
    assert!(by_thread.worktree.is_some());
    assert!(by_project.thread.is_none() && by_project.worktree.is_some());
    assert!(!by_project.linked_worktree && !by_thread.linked_worktree);
    assert!(by_project.working_copy_differs && by_project.commit.is_some());
    assert_eq!(asked_neutrally(&by_thread), asked_neutrally(&by_project));
    let paths = vec!["src/auth/x.rs".to_owned(), "docs/a.md".to_owned()];
    let by_thread = w
        .core
        .crew_class_test(Some(&w.lead), None, &paths)
        .await
        .unwrap();
    let by_project = w
        .core
        .crew_class_test(None, Some(&project), &paths)
        .await
        .unwrap();
    assert_eq!(by_thread.thread.as_deref(), Some(w.lead.as_str()));
    assert!(by_project.thread.is_none());
    assert_eq!(asked_neutrally(&by_thread), asked_neutrally(&by_project));
    let auth = path_row(&by_project, "src/auth/x.rs");
    let classes: Vec<&str> = auth
        .classes
        .iter()
        .map(|class| class.name.as_str())
        .collect();
    assert_eq!(
        classes,
        ["auth"],
        "the auth rule is the one class the path matches"
    );
}

#[tokio::test]
async fn a_project_read_keeps_the_default_branch_pin() {
    let w = two().await;
    commit_crew(
        &w.repo,
        &file(vec![rule("keep", &["src/**"], &["alpha", "bravo"])]),
    );
    pin_origin_here(&w.repo);
    // A later commit narrows the rule on the checkout: the two sides differ and the read says so.
    commit_crew(&w.repo, &file(vec![rule("keep", &["src/**"], &["bravo"])]));
    let project = project_of(&w);
    let view = w
        .core
        .crew_classes_view(None, Some(&project))
        .await
        .unwrap();
    let notes = view.notes.join(" ");
    assert!(
        notes.contains("The rules differ") && notes.contains("origin/main (the default branch)"),
        "{notes}"
    );
    let paths = vec!["src/a.rs".to_owned()];
    let test = w
        .core
        .crew_class_test(None, Some(&project), &paths)
        .await
        .unwrap();
    let hit = path_row(&test, "src/a.rs");
    let card = &hit.route_card;
    assert!(card.contains("The rules differ"), "{card}");
    // The stricter side applies: only what both allow.
    let engines: Vec<&str> = hit
        .allowed_engines
        .as_ref()
        .unwrap()
        .iter()
        .map(|e| e.id.as_str())
        .collect();
    assert_eq!(engines, ["bravo"]);
}

#[tokio::test]
async fn a_project_read_refuses_an_untrusted_or_removed_project() {
    let w = two().await;
    let paths = ["a".to_owned()];
    // A project nobody has trusted is refused as a thread's diff refuses it.
    let loose = w.core.new_project("loose", false, None).await.unwrap();
    let view = w.core.crew_classes_view(None, Some(&loose.id)).await;
    assert!(matches!(
        view,
        Err(crate::error::CoreError::FolderUntrusted)
    ));
    let test = w.core.crew_class_test(None, Some(&loose.id), &paths).await;
    assert!(matches!(
        test,
        Err(crate::error::CoreError::FolderUntrusted)
    ));
    // A removed project is refused with project_removed (409), never read.
    let id = project_of(&w);
    w.core
        .store
        .remove_project_keeping_threads(&id, "tester")
        .unwrap();
    let view = w.core.crew_classes_view(None, Some(&id)).await;
    assert!(matches!(
        view,
        Err(crate::error::CoreError::ProjectRemoved(_))
    ));
    let test = w.core.crew_class_test(None, Some(&id), &paths).await;
    assert!(matches!(
        test,
        Err(crate::error::CoreError::ProjectRemoved(_))
    ));
}

/// A project registered at a linked worktree reads that checkout: its label is the folder, `linked_worktree` is true, and the
/// repository's own checkout is not linked. A page with a thread open compares the label with the thread's worktree.
#[tokio::test]
async fn a_project_read_names_its_checkout_and_says_when_it_is_a_linked_worktree() {
    let w = two().await;
    commit_crew(
        &w.repo,
        &file(vec![rule("auth", &["src/auth/**"], &["bravo"])]),
    );
    let own = w
        .core
        .crew_classes_view(None, Some(&project_of(&w)))
        .await
        .unwrap();
    assert!(!own.linked_worktree);
    assert!(own.worktree.is_some());

    let linked = w.repo.with_file_name("feat-crew-map");
    let made = std::process::Command::new("git")
        .current_dir(&w.repo)
        .args(["worktree", "add", "-q", "-b", "feat/crew-map"])
        .arg(&linked)
        .status()
        .unwrap();
    assert!(made.success());
    let project = w
        .core
        .store
        .add_project(crate::store::NewProject {
            path: &linked.to_string_lossy(),
            name: "linked",
            is_git: true,
            managed: false,
            scratch: false,
        })
        .unwrap();
    w.core.store.trust_project(&project.id, "t").unwrap();
    let there = w
        .core
        .crew_classes_view(None, Some(&project.id))
        .await
        .unwrap();
    assert!(there.linked_worktree);
    assert_eq!(there.worktree.as_deref(), Some("feat-crew-map"));
    assert_ne!(there.worktree, own.worktree);
    assert_eq!(
        there.rules, own.rules,
        "the committed rules are the same file"
    );
}
