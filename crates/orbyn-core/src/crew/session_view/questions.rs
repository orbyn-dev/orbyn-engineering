//! Question/answer outline rows from recorded engine question requests.
//!
//! A row exists only for a stored `QuestionRequest` (the same record behind the
//! `ActivitySnapshot` `question` event): injected context, retried prompts and tool output are
//! never treated as questions. Answers are reduced to advertised option labels for non-secret
//! prompts; typed free text and secret answers never leave the store through this view.

use std::collections::BTreeMap;

use orbyn_contracts::{QuestionRequest, SessionQuestion, SessionQuestionPrompt};

use crate::app::Core;
use crate::crew::guard::redact;

/// Most question rows the outline returns, oldest first.
const MAX_ROWS: usize = 100;
/// Most prompts kept per question row.
const MAX_PROMPTS: usize = 10;
/// Most options kept per prompt.
const MAX_OPTIONS: usize = 20;
const QUESTION_CHARS: usize = 400;
const LABEL_CHARS: usize = 160;
const OPTION_CHARS: usize = 120;

fn clipped(value: &str, chars: usize) -> String {
    redact(value)
        .chars()
        .take(chars)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// Maps one recorded question request to a safe outline row. The Worker task link is the Crew
/// attempt task id that owns the asking worker thread, when known.
pub(super) fn outline_row(
    request: &QuestionRequest,
    selected_thread: &str,
    task_workers: &BTreeMap<String, String>,
) -> Option<SessionQuestion> {
    if request.questions.is_empty() {
        return None;
    }
    let prompts: Vec<SessionQuestionPrompt> = request
        .questions
        .iter()
        .take(MAX_PROMPTS)
        .map(|question| SessionQuestionPrompt {
            header: clipped(&question.header, LABEL_CHARS),
            question: clipped(&question.question, QUESTION_CHARS),
            options: question
                .options
                .iter()
                .take(MAX_OPTIONS)
                .map(|option| clipped(&option.label, OPTION_CHARS))
                .collect(),
            multi_select: question.multi_select,
            allow_other: question.allow_other,
            secret: question.secret,
        })
        .collect();
    // Only an answer that matches an advertised option label is surfaced, and never for a secret
    // prompt. Any other value may be free text or a masked secret and is deliberately omitted.
    let mut answer_option_labels: Vec<String> = Vec::new();
    if let Some(answers) = &request.answers {
        for question in &request.questions {
            if question.secret {
                continue;
            }
            let Some(values) = answers.get(&question.id) else {
                continue;
            };
            for value in values {
                let trimmed = value.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Some(option) = question
                    .options
                    .iter()
                    .find(|option| option.label.trim().eq_ignore_ascii_case(trimmed))
                {
                    let label = clipped(&option.label, OPTION_CHARS);
                    if !answer_option_labels.contains(&label) {
                        answer_option_labels.push(label);
                    }
                }
            }
        }
    }
    let worker_thread_id =
        (request.thread_id != selected_thread).then(|| request.thread_id.clone());
    let task_id = worker_thread_id.as_deref().and_then(|worker| {
        task_workers
            .iter()
            .find(|(_, thread)| thread.as_str() == worker)
            .map(|(task, _)| task.clone())
    });
    let state = serde_json::to_value(request.state)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_else(|| "unknown".into());
    Some(SessionQuestion {
        id: request.id.clone(),
        thread_id: request.thread_id.clone(),
        worker_thread_id,
        task_id,
        state,
        asked_at: clipped(&request.created_at, 64),
        decided_at: request.decided_at.as_deref().map(|at| clipped(at, 64)),
        answer_option_labels,
        prompts,
    })
}

/// Question/answer outline for the selected thread and its worker threads, oldest first.
pub(super) fn question_outline(
    core: &Core,
    selected_thread: &str,
    threads: &[String],
    task_workers: &BTreeMap<String, String>,
) -> Vec<SessionQuestion> {
    let mut rows: Vec<SessionQuestion> = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for thread in threads {
        if seen.contains(&thread.as_str()) {
            continue;
        }
        seen.push(thread.as_str());
        let requests = core
            .store
            .list_questions(Some(thread.as_str()), None)
            .unwrap_or_default();
        for request in &requests {
            if let Some(row) = outline_row(request, selected_thread, task_workers) {
                rows.push(row);
            }
        }
    }
    rows.sort_by(|left, right| {
        left.asked_at
            .cmp(&right.asked_at)
            .then_with(|| left.id.cmp(&right.id))
    });
    rows.truncate(MAX_ROWS);
    rows
}

#[cfg(test)]
mod tests {
    use orbyn_contracts::{Question, QuestionOption, QuestionRequest, QuestionState};

    use super::*;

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

    fn request(
        id: &str,
        thread: &str,
        questions: Vec<Question>,
        state: QuestionState,
        answers: Option<BTreeMap<String, Vec<String>>>,
    ) -> QuestionRequest {
        QuestionRequest {
            id: id.into(),
            thread_id: thread.into(),
            run_id: "run-1".into(),
            questions,
            state,
            answers,
            attachments: None,
            decided_by: None,
            decided_at: Some("2026-12-16T10:05:00Z".into()),
            created_at: "2026-12-16T10:00:00Z".into(),
        }
    }

    #[test]
    fn pending_row_maps_prompts_options_and_worker_task() {
        let mut workers = BTreeMap::new();
        workers.insert("task-u2".to_owned(), "worker-1".to_owned());
        let pending = request(
            "q-1",
            "worker-1",
            vec![prompt(
                "p-1",
                "Deploy",
                "Deploy now?",
                &["Yes", "No"],
                false,
            )],
            QuestionState::Pending,
            None,
        );
        let row = outline_row(&pending, "lead", &workers).unwrap();
        assert_eq!(row.id, "q-1");
        assert_eq!(row.thread_id, "worker-1");
        assert_eq!(row.worker_thread_id.as_deref(), Some("worker-1"));
        assert_eq!(row.task_id.as_deref(), Some("task-u2"));
        assert_eq!(row.state, "pending");
        assert_eq!(row.asked_at, "2026-12-16T10:00:00Z");
        assert!(row.decided_at.is_some());
        assert_eq!(row.prompts.len(), 1);
        assert_eq!(row.prompts[0].header, "Deploy");
        assert_eq!(row.prompts[0].question, "Deploy now?");
        assert_eq!(
            row.prompts[0].options,
            vec!["Yes".to_owned(), "No".to_owned()]
        );
        assert!(row.answer_option_labels.is_empty());

        // A question on the selected thread is not a worker row.
        let selected = request(
            "q-2",
            "lead",
            vec![prompt("p-2", "Plan", "Proceed?", &["Yes"], false)],
            QuestionState::Pending,
            None,
        );
        let row = outline_row(&selected, "lead", &workers).unwrap();
        assert!(row.worker_thread_id.is_none());
        assert!(row.task_id.is_none());
    }

    #[test]
    fn answered_row_surfaces_only_advertised_option_labels_and_never_secret_or_free_text() {
        let questions = vec![
            prompt("p-yes", "Choice", "Pick one", &["Alpha", "Beta"], false),
            prompt("p-free", "Notes", "Add notes", &["A"], false),
            prompt("p-secret", "Token", "Paste token", &[], true),
        ];
        let mut answers = BTreeMap::new();
        // A chosen option (case-insensitive) plus stray free text on the same prompt.
        answers.insert(
            "p-yes".to_owned(),
            vec!["alpha".to_owned(), "my private plan".to_owned()],
        );
        // Free text only, not an advertised label.
        answers.insert("p-free".to_owned(), vec!["my private plan".to_owned()]);
        // Secret answers are masked in storage (and skipped even if they were not).
        answers.insert("p-secret".to_owned(), vec!["[hidden]".to_owned()]);
        let answered = request(
            "q-1",
            "lead",
            questions,
            QuestionState::Answered,
            Some(answers),
        );
        let row = outline_row(&answered, "lead", &BTreeMap::new()).unwrap();
        assert_eq!(row.state, "answered");
        assert_eq!(row.answer_option_labels, vec!["Alpha".to_owned()]);
        assert!(row.prompts[2].secret);
        let serialized = serde_json::to_string(&row).unwrap();
        assert!(!serialized.contains("my private plan"));
        assert!(!serialized.contains("[hidden]"));
        assert!(!serialized.contains("free text"));
    }

    #[test]
    fn empty_requests_are_skipped_and_long_fields_are_capped() {
        let empty = request("q-empty", "lead", Vec::new(), QuestionState::Pending, None);
        assert!(outline_row(&empty, "lead", &BTreeMap::new()).is_none());

        let long = "x".repeat(900);
        let long_option = format!("option{long}");
        let big = request(
            "q-big",
            "lead",
            (0..20)
                .map(|index| {
                    prompt(
                        &format!("p-{index}"),
                        &long,
                        &long,
                        &[long_option.as_str()],
                        false,
                    )
                })
                .collect(),
            QuestionState::Pending,
            None,
        );
        let row = outline_row(&big, "lead", &BTreeMap::new()).unwrap();
        assert_eq!(row.prompts.len(), MAX_PROMPTS);
        assert!(row.prompts[0].header.chars().count() <= LABEL_CHARS);
        assert!(row.prompts[0].question.chars().count() <= QUESTION_CHARS);
        assert!(row.prompts[0].options[0].chars().count() <= OPTION_CHARS);
    }
}
