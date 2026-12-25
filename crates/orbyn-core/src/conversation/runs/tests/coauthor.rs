//! Run context co-author attribution guidance tests.

use std::collections::BTreeMap;
use std::path::Path;

use super::*;
use crate::source_control::attribution::run_context_guidance;
use crate::tools::skills::SkillRoute;

const COMMIT_TRAILER: &str =
    "Co-Authored-By: Orbyn Engineering <368427530+OrbynEngineering@users.noreply.github.com>";
const PR_ISSUE_ATTRIBUTION: &str =
    "Co-authored with [Orbyn Engineering](https://orbyn.dev/) (@OrbynEngineering)";

fn sample_context(coauthor_attribution: bool, library_thread: bool) -> String {
    let route = SkillRoute {
        native: false,
        limited: false,
        selection: vec![],
    };
    run_context(&RunContext {
        library: Path::new("/lib"),
        revision: "abc123",
        dirty: false,
        target_root: Path::new("/repo"),
        checkout: Path::new("/repo"),
        branch: Some("main"),
        checkout_revision: Some("def456"),
        runs_at_library: false,
        library_thread,
        route: &route,
        skill_tools: false,
        coauthor_attribution,
        files: &[],
        handoff: None,
        crew_coordinator: None,
        computer_use: None,
    })
}

#[test]
fn run_context_includes_coauthor_attribution_when_enabled() {
    let ctx = sample_context(true, false);
    assert!(ctx.contains("<orbyn_context>"));
    assert!(ctx.contains("</orbyn_context>"));
    assert!(ctx.contains(COMMIT_TRAILER), "{ctx}");
    assert!(ctx.contains(PR_ISSUE_ATTRIBUTION), "{ctx}");
    assert!(ctx.contains(&run_context_guidance(true)), "{ctx}");
}

#[test]
fn run_context_includes_opt_out_instruction_when_disabled() {
    let opt_out = run_context_guidance(false);
    assert!(!opt_out.is_empty());
    assert_ne!(opt_out, run_context_guidance(true));

    let ctx = sample_context(false, false);
    assert!(ctx.contains("<orbyn_context>"));
    assert!(ctx.contains("</orbyn_context>"));
    assert!(ctx.contains(&opt_out), "{ctx}");
    assert!(!ctx.contains(COMMIT_TRAILER), "{ctx}");
    assert!(!ctx.contains(PR_ISSUE_ATTRIBUTION), "{ctx}");
}

#[test]
fn run_context_omits_coauthor_guidance_on_library_thread() {
    let ctx = sample_context(true, true);
    assert!(!ctx.contains(COMMIT_TRAILER), "{ctx}");
    assert!(!ctx.contains(PR_ISSUE_ATTRIBUTION), "{ctx}");
}

#[tokio::test]
async fn run_prompt_respects_project_coauthor_attribution_override() {
    let seen: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
    let script: Script = {
        let seen = seen.clone();
        Arc::new(move |spec, events, _| {
            seen.lock().unwrap().push(spec.prompt);
            tokio::spawn(async move {
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
            })
        })
    };
    let f = fixture(script).await;
    let project_id = f.core.store.thread(&f.thread).unwrap().project_id;

    let first = f.core.runs.admit(&f.thread, "first turn", "t").unwrap();
    until_terminal(&f.core, &first.id).await;

    f.core
        .set_preferences(
            Some(&project_id),
            &BTreeMap::from([("orbyn_coauthor_attribution".into(), json!(false))]),
        )
        .unwrap();

    let second = f.core.runs.admit(&f.thread, "second turn", "t").unwrap();
    until_terminal(&f.core, &second.id).await;

    let prompts = seen.lock().unwrap();
    assert_eq!(prompts.len(), 2);
    assert!(prompts[0].contains(COMMIT_TRAILER), "{}", prompts[0]);
    assert!(prompts[0].contains(PR_ISSUE_ATTRIBUTION), "{}", prompts[0]);
    assert!(
        prompts[1].contains(&run_context_guidance(false)),
        "{}",
        prompts[1]
    );
    assert!(!prompts[1].contains(COMMIT_TRAILER), "{}", prompts[1]);
}
