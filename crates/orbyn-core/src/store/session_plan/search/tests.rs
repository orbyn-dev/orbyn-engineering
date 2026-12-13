use super::*;
use crate::store::NewProject;
use crate::store::tests::{fixture, thread_in};
use orbyn_contracts::{SessionPlan, UpdateSessionPlan};

fn attach(store: &Store, thread: &str, count: usize) {
    let plan = SessionPlan {
        id: String::new(),
        title: "Hidden title".into(),
        markdown: "Hidden document".into(),
        constraints: "Hidden constraints".into(),
        steps: (0..count)
            .map(|i| SessionPlanStep {
                acceptance: None,
                evidence: None,
                depends_on: None,
                id: format!("s{i}"),
                title: format!("Check Éxports 100%_{i}"),
                completed: i == 0,
            })
            .collect(),
    };
    store
        .update_session_plan(
            thread,
            &UpdateSessionPlan {
                expected_revision: 0,
                plan: Some(plan),
            },
        )
        .unwrap();
}

fn search(query: &str) -> SessionPlanStepSearch {
    SessionPlanStepSearch {
        query: query.to_owned(),
        selection: None,
    }
}

#[test]
fn only_step_titles_match_and_selection_requires_exact_current_identity() {
    let f = fixture();
    let store = &f.store;
    let project = store.thread(&f.thread).unwrap().project_id;
    attach(store, &f.thread, 1);
    for query in [" hidden ", "s0", "%x", "100__"] {
        assert!(
            store
                .search_plan_steps(&project, &search(query))
                .unwrap()
                .matches
                .is_empty()
        );
    }
    for query in [" é ", &"a".repeat(101)] {
        assert!(matches!(
            store.search_plan_steps(&project, &search(query)),
            Err(CoreError::Invalid(_))
        ));
    }
    let mut request = search(" éXPORTS 100%_ ");
    let result = store.search_plan_steps(&project, &request).unwrap();
    assert!(!result.partial);
    assert_eq!(result.matches.len(), 1);
    let hit = &result.matches[0];
    assert!(hit.completed);
    assert_eq!(hit.thread_id, f.thread);
    assert_eq!(hit.step_id, "s0");
    assert_eq!(hit.revision, 1);
    assert_eq!(
        serde_json::to_value(hit)
            .unwrap()
            .as_object()
            .unwrap()
            .len(),
        6
    );
    request.selection = Some(hit.clone());
    assert_eq!(store.search_plan_steps(&project, &request).unwrap(), result);
    for field in [
        "step_id",
        "title",
        "plan_id",
        "thread_id",
        "revision",
        "completed",
    ] {
        let mut changed = serde_json::to_value(hit).unwrap();
        changed[field] = match field {
            "revision" => serde_json::json!(2),
            "completed" => serde_json::json!(false),
            _ => serde_json::json!("different"),
        };
        request.selection = Some(serde_json::from_value(changed).unwrap());
        assert!(
            store
                .search_plan_steps(&project, &request)
                .unwrap()
                .matches
                .is_empty()
        );
    }
    request.selection = Some(hit.clone());
    request.query = "different".into();
    assert!(
        store
            .search_plan_steps(&project, &request)
            .unwrap()
            .matches
            .is_empty()
    );
    request.query = "check".into();
    let plan = store.session_plan(&f.thread).unwrap().plan;
    store
        .update_session_plan(
            &f.thread,
            &UpdateSessionPlan {
                expected_revision: 1,
                plan,
            },
        )
        .unwrap();
    assert!(
        store
            .search_plan_steps(&project, &request)
            .unwrap()
            .matches
            .is_empty()
    );
    store
        .update_session_plan(
            &f.thread,
            &UpdateSessionPlan {
                expected_revision: 2,
                plan: None,
            },
        )
        .unwrap();
    assert!(
        store
            .search_plan_steps(&project, &search("check"))
            .unwrap()
            .matches
            .is_empty()
    );
}

#[test]
fn scope_is_enforced_on_search_and_again_on_open() {
    let f = fixture();
    let store = &f.store;
    let project = store.thread(&f.thread).unwrap().project_id;
    let other = store
        .add_project(NewProject {
            path: "/other",
            name: "other",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    store.trust_project(&other.id, "tester").unwrap();
    attach(store, &f.thread, 1);
    attach(store, &thread_in(store, &other.id), 1);
    for change in [
        "archived_at='yesterday'",
        "scratch=1",
        "relation='subagent'",
        "parent_thread_id=?2",
    ] {
        let hidden = thread_in(store, &project);
        attach(store, &hidden, 1);
        let sql = format!("UPDATE threads SET {change} WHERE id=?1");
        if change.contains("?2") {
            store
                .writer()
                .execute(&sql, params![hidden, f.thread])
                .unwrap();
        } else {
            store.writer().execute(&sql, [hidden]).unwrap();
        }
    }
    let mut request = search("check");
    let found = store.search_plan_steps(&project, &request).unwrap();
    assert_eq!(found.matches.len(), 1);
    assert_eq!(found.matches[0].thread_id, f.thread);
    request.selection = Some(found.matches[0].clone());
    assert!(
        store
            .search_plan_steps(&other.id, &request)
            .unwrap()
            .matches
            .is_empty()
    );
    store.move_thread(&f.thread, &other).unwrap();
    assert!(
        store
            .search_plan_steps(&project, &request)
            .unwrap()
            .matches
            .is_empty()
    );
    assert!(
        store
            .search_plan_steps(&other.id, &request)
            .unwrap()
            .matches
            .is_empty()
    );
    store
        .writer()
        .execute("UPDATE projects SET trusted=0 WHERE id=?1", [&other.id])
        .unwrap();
    for query in [request, search("check")] {
        assert!(matches!(
            store.search_plan_steps(&other.id, &query),
            Err(CoreError::FolderUntrusted)
        ));
    }
}

#[test]
fn partial_distinguishes_exhausted_matches_and_exhausted_session_budget() {
    let f = fixture();
    let store = &f.store;
    let project = store.thread(&f.thread).unwrap().project_id;
    attach(store, &f.thread, MATCH_LIMIT);
    let mut request = search("check");
    let exact = store.search_plan_steps(&project, &request).unwrap();
    assert_eq!(exact.matches.len(), MATCH_LIMIT);
    assert!(!exact.partial);
    let extra = thread_in(store, &project);
    attach(store, &extra, 1);
    let more = store.search_plan_steps(&project, &request).unwrap();
    assert_eq!(more.matches.len(), MATCH_LIMIT);
    assert!(more.partial);
    for _ in 0..SESSION_LIMIT {
        thread_in(store, &project);
    }
    let limited = store.search_plan_steps(&project, &request).unwrap();
    assert!(limited.matches.is_empty() && limited.partial);
    request.selection = Some(exact.matches[0].clone());
    let selected = store.search_plan_steps(&project, &request).unwrap();
    assert!(!selected.partial);
    assert_eq!(selected.matches, exact.matches[..1]);
}
