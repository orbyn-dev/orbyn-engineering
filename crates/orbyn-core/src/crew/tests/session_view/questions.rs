//! R4 question/answer outline integration: only recorded QuestionRequest rows count; answers are
//! reduced to advertised option labels and secret or free-text values never appear.

use std::collections::BTreeMap;

use orbyn_contracts::{Question, QuestionOption, QuestionState};

use serde_json::json;

use super::super::replay::{arc, board, lighthouse};
use crate::crew::goal::CrewGoalStore;
use crate::crew::tests::fake::stamper;
use crate::crew::tests::support::harness::{Turn, World, brief, key};
use crate::store::Admission;

fn prompt(id: &str, header: &str, question: &str, options: &[&str], secret: bool) -> Question {
    Question {
        id: id.into(),
        header: header.into(),
        question: question.into(),
        options: options
            .iter()
            .map(|label| QuestionOption {
                label: (*label).into(),
                description: String::new(),
            })
            .collect(),
        multi_select: false,
        allow_other: false,
        secret,
    }
}

fn start_run(w: &World, thread: &str) -> String {
    let run = w
        .core
        .store
        .admit_run(Admission {
            thread_id: thread,
            prompt: "question turn",
            actor: "person",
        })
        .unwrap();
    w.core.store.mark_starting(&run.id).unwrap();
    w.core.store.mark_running(&run.id).unwrap();
    run.id
}

/// One real crew task and its worker thread, linked to a goal attempt so the session view reads
/// the worker thread and maps the question to its Crew attempt.
fn attempt_task(w: &World, label: &str) -> (String, String) {
    let s = stamper();
    let draft = brief(json!({ "outcome": format!("Work {label}.") }));
    let brief = s.brief(&draft).unwrap();
    let answer_key = s.answer_key(&key(), &brief.id).unwrap();
    let task = w
        .core
        .store
        .create_crew_task(&brief, &answer_key, &crate::util::new_id())
        .unwrap();
    let parent = w.core.store.thread(&w.lead).unwrap();
    let worker = w
        .core
        .store
        .create_thread(crate::store::NewThread {
            project_id: parent.project_id,
            title: format!("worker-{label}"),
            engine: "alpha".into(),
            model: None,
            cwd: parent.cwd.clone(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: Some(w.lead.clone()),
            relation: Some("subagent".into()),
            scratch: false,
        })
        .unwrap()
        .id;
    w.core.store.add_crew_run(&task.id, &w.lead, label).unwrap();
    w.core
        .store
        .set_crew_worker(&task.id, &worker, &parent.cwd, None)
        .unwrap();
    (task.id, worker)
}

#[tokio::test]
async fn question_outline_reads_recorded_questions_and_never_leaks_free_text_or_secret_answers() {
    let w = lighthouse(arc(|_, _| Turn::Silent)).await;
    // A pending question on the selected thread.
    let lead_run = start_run(&w, &w.lead);
    w.core
        .store
        .create_question(
            "q-lead",
            &lead_run,
            &[prompt(
                "lead-1",
                "Deploy",
                "Deploy now?",
                &["Yes", "No"],
                false,
            )],
        )
        .unwrap();

    // An answered question on a worker thread linked to a goal attempt, with option, free-text and
    // secret answers.
    let goal = w
        .core
        .store
        .create_crew_goal(&w.lead, board(), None)
        .unwrap();
    let (task_id, worker) = attempt_task(&w, "u2");
    w.core
        .store
        .claim_crew_goal_step(
            &w.lead,
            &goal.id,
            "T-controls",
            &task_id,
            "U2",
            "U2",
            "Owns it.",
        )
        .unwrap();
    let worker_run = start_run(&w, &worker);
    let prompts = vec![
        prompt("p-choice", "Choice", "Pick one", &["Alpha", "Beta"], false),
        prompt("p-free", "Notes", "Add notes", &["A"], false),
        prompt("p-secret", "Token", "Paste token", &[], true),
    ];
    w.core
        .store
        .create_question("q-worker", &worker_run, &prompts)
        .unwrap();
    let mut answers: BTreeMap<String, Vec<String>> = BTreeMap::new();
    answers.insert(
        "p-choice".into(),
        vec!["Alpha".into(), "free text answer".into()],
    );
    answers.insert("p-free".into(), vec!["my private plan".into()]);
    answers.insert("p-secret".into(), vec!["[hidden]".into()]);
    w.core
        .store
        .settle_question(
            "q-worker",
            QuestionState::Answered,
            Some(&answers),
            None,
            "person",
        )
        .unwrap();

    // Ordinary text and tool activity on the same threads must not create question rows.
    for (thread, event) in [
        (
            &w.lead,
            orbyn_contracts::AgUiEvent::TextMessageContent {
                message_id: "m-1".into(),
                delta: "Should I deploy?".into(),
            },
        ),
        (
            &worker,
            orbyn_contracts::AgUiEvent::ToolCallStart {
                tool_call_id: "tc-1".into(),
                tool_call_name: "AskUserQuestion".into(),
            },
        ),
    ] {
        w.core.store.append_thread_event(thread, &event).unwrap();
    }

    let view = w.core.crew_thread_session(&w.lead).await.unwrap();
    assert_eq!(
        view.questions.len(),
        2,
        "only recorded questions: {:?}",
        view.questions
    );
    let lead = view
        .questions
        .iter()
        .find(|row| row.id == "q-lead")
        .expect("lead question row");
    assert_eq!(lead.thread_id, w.lead);
    assert!(lead.worker_thread_id.is_none());
    assert!(lead.task_id.is_none());
    assert_eq!(lead.state, "pending");
    assert!(lead.decided_at.is_none());
    assert!(lead.answer_option_labels.is_empty());
    assert_eq!(lead.prompts.len(), 1);
    assert_eq!(lead.prompts[0].header, "Deploy");
    assert_eq!(lead.prompts[0].question, "Deploy now?");
    assert_eq!(
        lead.prompts[0].options,
        vec!["Yes".to_owned(), "No".to_owned()]
    );
    assert!(!lead.prompts[0].secret);

    let worker_row = view
        .questions
        .iter()
        .find(|row| row.id == "q-worker")
        .expect("worker question row");
    assert_eq!(worker_row.thread_id, worker);
    assert_eq!(
        worker_row.worker_thread_id.as_deref(),
        Some(worker.as_str())
    );
    // The worker thread maps to its Crew attempt task.
    assert_eq!(worker_row.task_id.as_deref(), Some(task_id.as_str()));
    assert_eq!(worker_row.state, "answered");
    assert!(worker_row.decided_at.is_some());
    assert_eq!(worker_row.answer_option_labels, vec!["Alpha".to_owned()]);
    assert_eq!(worker_row.prompts.len(), 3);
    assert!(worker_row.prompts[2].secret);
    let serialized = serde_json::to_string(&view.questions).unwrap();
    assert!(!serialized.contains("free text answer"));
    assert!(!serialized.contains("my private plan"));
    assert!(!serialized.contains("[hidden]"));
    assert!(!serialized.contains("Should I deploy?"));
    // Reading the view again is stable and writes nothing.
    let again = w.core.crew_thread_session(&w.lead).await.unwrap();
    assert_eq!(again.questions, view.questions);
}
