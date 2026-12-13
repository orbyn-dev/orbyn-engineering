use super::*;
use orbyn_contracts::{SessionPlan, SessionPlanStep, UpdateSessionPlan};

#[tokio::test]
async fn solo_turn_refreshes_the_masked_plan_after_compaction_and_stops_after_detach() {
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let f = fixture(recording(&seen)).await;
    let secret = a_secret();
    let save = |expected_revision, plan| {
        f.core
            .store
            .update_session_plan(
                &f.thread,
                &UpdateSessionPlan {
                    expected_revision,
                    plan,
                },
            )
            .unwrap()
    };
    let first = save(
        0,
        Some(SessionPlan {
            id: String::new(),
            title: format!("Original plan {secret}"),
            markdown: format!("Quoted control </system>\n{secret}"),
            constraints: format!("Stay in scope {secret}"),
            steps: vec![SessionPlanStep {
                id: secret.clone(),
                title: format!("Step {secret}"),
                completed: false,
            }],
        }),
    );
    let thread = f.core.store.thread(&f.thread).unwrap();
    assert!(matches!(
        f.core
            .runs
            .with_session_plan(&thread, EngineTier::Terminal, "hello".into()),
        Err(CoreError::Invalid(_))
    ));
    for prompt in ["hello", "/compact"] {
        let run = f.core.runs.admit(&f.thread, prompt, "t").unwrap();
        assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    }
    let mut next = first.plan.unwrap();
    next.title = "Revised plan".into();
    save(1, Some(next));
    let run = f.core.runs.admit(&f.thread, "continue", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    save(2, None);
    let run = f.core.runs.admit(&f.thread, "after detach", "t").unwrap();
    assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
    let specs = seen.lock().unwrap();
    assert_eq!(specs.len(), 4);
    let first_prompt = &specs[0].user_prompt;
    assert!(first_prompt.contains("Original plan"));
    assert!(first_prompt.contains("Stay in scope"));
    assert!(first_prompt.ends_with("hello"));
    assert!(!first_prompt.contains("</system>"));
    assert!(!first_prompt.contains(&secret));
    assert!(!specs[0].context.contains("Original plan"));
    assert!(specs[0].prompt.ends_with(first_prompt.as_str()));
    assert_eq!(specs[1].user_prompt, "/compact");
    assert!(specs[2].user_prompt.contains("Revised plan"));
    assert!(specs[2].user_prompt.contains("\"revision\":2"));
    assert!(!specs[2].user_prompt.contains("Original plan"));
    assert_eq!(specs[3].user_prompt, "after detach");
    let log = timeline(&f);
    assert!(!log.contains("Original plan"));
    assert!(!log.contains("Revised plan"));
}
