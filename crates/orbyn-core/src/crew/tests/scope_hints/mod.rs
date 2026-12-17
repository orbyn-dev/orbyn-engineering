//! K8-a: Crew scope hints from brief write files, effective owned paths, live write
//! leases and observed changed paths; validation, dedupe and cap.

use orbyn_contracts::{CrewId, CrewMember, RunState};
use serde_json::json;

use super::replay::{arc, lighthouse};
use crate::crew::scope_hints::collect_scope_hints;
use crate::crew::tests::fake::stamper;
use crate::crew::tests::support::harness::{Turn, brief, key};
use crate::crew::workspace::leases::Grant;
use crate::project::instructions::scope_dir_for;
use crate::store::{Admission, NewThread, Snapshot};
use crate::util::unix_now;

#[tokio::test]
async fn crew_scope_hints_include_brief_lease_owned_and_changed_paths_and_drop_invalid() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let draft = brief(json!({
        "outcome": "Map the scope hints.",
        "files": [
            { "path": "docs/**", "mode": "write" },
            { "path": "notes/**", "mode": "read" }
        ]
    }));
    let s = stamper();
    let brief = s.brief(&draft).unwrap();
    let answer_key = s.answer_key(&key(), &brief.id).unwrap();
    let task = w
        .core
        .store
        .create_crew_task(&brief, &answer_key, "run-scope")
        .unwrap();
    let run_id = CrewId::new(task.run_id.clone()).unwrap();
    let holder = CrewMember::new("worker-1").unwrap();
    for lease in (Grant {
        brief: &brief,
        run_id: &run_id,
        holder: &holder,
        now: unix_now(),
    })
    .leases()
    .unwrap()
    {
        w.core.store.add_crew_lease_grant(&task.id, &lease).unwrap();
    }

    let parent = w.core.store.thread(&w.lead).unwrap();
    let thread = w
        .core
        .store
        .create_thread(NewThread {
            project_id: parent.project_id,
            title: "Scope hints".into(),
            engine: "alpha".into(),
            model: None,
            cwd: parent.cwd,
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(w.lead.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap();
    let limits = (32, 4096);
    let previous = w
        .core
        .store
        .admit_run(Admission {
            thread_id: &thread.id,
            prompt: "previous",
            actor: "crew",
        })
        .unwrap();
    w.core
        .store
        .record_change(
            &previous.id,
            "spec/feature.rs",
            Snapshot::Absent,
            false,
            limits,
        )
        .unwrap();
    w.core
        .store
        .record_change(
            &previous.id,
            "spec/feature.rs",
            Snapshot::Stored(b"changed".to_vec()),
            true,
            limits,
        )
        .unwrap();
    w.core
        .store
        .finish_run(&previous.id, RunState::Completed, None)
        .unwrap();
    w.core
        .store
        .admit_run(Admission {
            thread_id: &thread.id,
            prompt: "current",
            actor: "crew",
        })
        .unwrap();
    // Effective owned paths: a valid directory, a duplicate, and three invalid hints.
    w.core
        .crew
        .channel_runs
        .lock()
        .unwrap()
        .last_owned_paths_by_child
        .insert(
            thread.id.clone(),
            vec![
                "spec/**".into(),
                "docs/**".into(),
                "../outside".into(),
                "/etc".into(),
                "bad\npath".into(),
            ],
        );
    let current = w.core.store.thread(&thread.id).unwrap();
    let hints = w.core.scope_hints_for_run(&current, Some(&task), &w.repo);
    // Brief write (`docs`), owned (`spec`), lease write (`docs`), changed (`spec`): deduped.
    assert_eq!(
        hints,
        vec!["docs".to_owned(), "spec".to_owned()],
        "{hints:?}"
    );
    assert!(
        !hints.iter().any(|hint| hint.contains("notes")),
        "read leases are not write scopes"
    );
    assert!(
        !hints
            .iter()
            .any(|hint| hint.contains("outside") || hint.starts_with('/'))
    );
    for hint in &hints {
        assert_eq!(
            scope_dir_for(&w.repo, hint).as_deref(),
            Some(hint.as_str()),
            "hint stays a validated scope: {hint}"
        );
    }
}

#[tokio::test]
async fn scope_hints_are_bounded_deduped_and_invalid_paths_are_dropped() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    let thread = w.core.store.thread(&w.lead).unwrap();
    let owned: Vec<String> = (0..20).map(|i| format!("dir{i}/file.rs")).collect();
    let leases = vec![
        "dir3/**".to_owned(),
        "../escape".to_owned(),
        "/absolute".to_owned(),
        "C:\\Users\\x".to_owned(),
    ];
    let hints = collect_scope_hints(&w.core.store, &thread, None, &owned, &leases, &w.repo);
    assert_eq!(hints.len(), 16, "cap is MAX_SCOPE_DIRS: {hints:?}");
    assert_eq!(hints[0], "dir0");
    assert_eq!(hints[15], "dir15");
    assert_eq!(
        hints.iter().filter(|hint| hint.as_str() == "dir3").count(),
        1
    );
    assert!(
        hints
            .iter()
            .all(|hint| !hint.contains("escape") && !hint.starts_with('/'))
    );
    for hint in &hints {
        assert_eq!(scope_dir_for(&w.repo, hint).as_deref(), Some(hint.as_str()));
    }
}
