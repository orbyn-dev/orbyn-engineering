//! A crew WORKER run's `AskUserQuestion` is a wait of the task (M23, lead ruling a): one `task_needs_person` item, read from the
//! live pending question joined to the worker's own thread, so it is the question's own wait and ends with it. These tests drive
//! the real question desk and run store with the fake engine; nothing stores a second row that could outlive the question.

use std::time::Duration;

use orbyn_contracts::{NeedsYouItem, NeedsYouKind, NeedsYouRef, Question, QuestionState, RunState};
use tokio::task::JoinHandle;

use crate::conversation::questions::Answers;
use crate::crew::needs_you::Scope;
use crate::crew::tests::needs_you::needs_you::{items, started_hanging};
use crate::crew::tests::review::support::{arc, crew};
use crate::crew::tests::support::harness::{Turn, World, world_publication};

fn ask_of(text: &str) -> Question {
    Question {
        id: text.to_owned(),
        header: "Pick".into(),
        question: text.to_owned(),
        options: Vec::new(),
        multi_select: false,
        allow_other: true,
        secret: false,
    }
}

fn answer_of(text: &str) -> Answers {
    Answers::from([(text.to_owned(), vec!["Yes".to_owned()])])
}

/// The run of a thread, which a started worker's fake turn keeps open.
fn active_run(w: &World, thread: &str) -> String {
    w.core
        .store
        .thread(thread)
        .unwrap()
        .active_run
        .expect("the thread's run is open")
        .id
}

/// What the engine's blocked request hears, kept so a test can read the answer or the nothing.
type Heard = JoinHandle<Option<Answers>>;

/// The engine of `run` asks `questions`; waits until the person's read lists the question as pending.
async fn ask(w: &World, run: &str, questions: Vec<Question>) -> (Heard, String) {
    // An engine asks once its run has started, so the question finds the run in `starting` or `running`.
    w.until("the run has started", |w| {
        w.core.store.run(run).unwrap().state != RunState::Admitted
    })
    .await;
    w.core.store.mark_running(run).unwrap();
    let desk = w.core.questions.clone();
    let run = run.to_owned();
    let thread = w.core.store.run(&run).unwrap().thread_id;
    let heard = tokio::spawn(async move { desk.ask(&run, questions).await });
    let mut id = None;
    w.until("the question is open", |w| {
        id = w
            .core
            .store
            .list_questions(Some(&thread), Some(QuestionState::Pending))
            .unwrap()
            .into_iter()
            .next()
            .map(|request| request.id);
        id.is_some()
    })
    .await;
    (heard, id.unwrap())
}

fn of_task(w: &World, task: &str) -> Vec<NeedsYouItem> {
    items(w)
        .into_iter()
        .filter(|item| item.id == task)
        .collect()
}

/// A task whose worker asked `text`, with the engine's waiting request.
async fn asked(w: &World, text: &str) -> (String, Heard, String) {
    let id = started_hanging(w, "Pick the redirect target.").await;
    let run = active_run(w, &w.worker(&id));
    let (heard, question) = ask(w, &run, vec![ask_of(text)]).await;
    (id, heard, question)
}

#[tokio::test]
async fn a_worker_question_is_one_item_of_its_task_with_the_workers_words() {
    let w = crew(arc(|_, _| Turn::Hang)).await;
    let text = "Which target wins when both next and returnTo are set?";
    let (id, _heard, _) = asked(&w, text).await;

    let ours = of_task(&w, &id);
    assert_eq!(ours.len(), 1, "one question, one item: {ours:?}");
    let item = &ours[0];
    assert_eq!(item.kind, NeedsYouKind::TaskNeedsPerson);
    assert_eq!(item.question.as_deref(), Some(text));
    assert_eq!(item.reason.as_deref(), Some(text));
    assert!(!item.question_hidden);
    assert!(!item.dismissible, "it is answered, not hidden");
    assert_eq!(item.name.as_deref(), Some("Pick the redirect target."));
    // The row opens the thread the question is answered in: the worker's own.
    assert_eq!(item.thread_id.as_deref(), Some(w.worker(&id).as_str()));
    assert_ne!(item.thread_id.as_deref(), Some(w.lead.as_str()));
    assert_eq!(w.core.crew_needs_you().unwrap().count, 1);

    // Every reader reads the one field: this crew's read has it and another crew's has not.
    let crew_id = w.task(&id).crew_id;
    assert_eq!(
        w.core.needs_you_all(Scope::Crew(&crew_id)).unwrap().len(),
        1
    );
    assert!(
        w.core
            .needs_you_all(Scope::Crew("another"))
            .unwrap()
            .is_empty()
    );
    // It cannot be dismissed, and a window announces it once.
    assert!(
        w.core
            .crew_needs_you_dismiss(NeedsYouKind::TaskNeedsPerson, &id, "person")
            .is_err()
    );
    let refs = [NeedsYouRef {
        kind: NeedsYouKind::TaskNeedsPerson,
        id: id.clone(),
    }];
    assert_eq!(
        w.core.crew_needs_you_notify(&refs).unwrap().claimed.len(),
        1
    );
    assert!(
        w.core
            .crew_needs_you_notify(&refs)
            .unwrap()
            .claimed
            .is_empty()
    );
}

#[tokio::test]
async fn answering_the_question_clears_the_item_and_the_worker_hears_it() {
    let w = crew(arc(|_, _| Turn::Hang)).await;
    let text = "Keep the old export name?";
    let (id, heard, question) = asked(&w, text).await;
    assert_eq!(of_task(&w, &id).len(), 1);

    w.core
        .questions
        .answer(&question, answer_of(text), Default::default(), "person")
        .unwrap();
    assert_eq!(heard.await.unwrap(), Some(answer_of(text)));
    assert!(of_task(&w, &id).is_empty(), "{:?}", items(&w));
    // The task stays running: nothing but the item moved.
    assert_eq!(w.task(&id).state, "running");
    let run = active_run(&w, &w.worker(&id));
    assert_eq!(w.core.store.run(&run).unwrap().state, RunState::Running);
}

#[tokio::test]
async fn dismissing_the_question_clears_the_item() {
    let w = crew(arc(|_, _| Turn::Hang)).await;
    let (id, heard, question) = asked(&w, "Use pnpm?").await;
    w.core.questions.dismiss(&question, "person").unwrap();
    assert_eq!(heard.await.unwrap(), None);
    assert!(of_task(&w, &id).is_empty(), "{:?}", items(&w));
}

#[tokio::test]
async fn cancelling_the_task_clears_the_item_and_leaves_no_open_question() {
    let w = crew(arc(|_, _| Turn::Hang)).await;
    let (id, heard, question) = asked(&w, "Which database?").await;
    assert_eq!(of_task(&w, &id).len(), 1);

    w.core.crew_cancel_task(&id, None, "user").await.unwrap();
    // The forced stop kills the engine, which drops its blocked request; the desk's waiter is not what this test reads.
    heard.abort();
    assert_eq!(w.task(&id).state, "cancelled");
    assert!(of_task(&w, &id).is_empty(), "{:?}", items(&w));
    assert_ne!(
        w.core.store.question(&question).unwrap().state,
        QuestionState::Pending
    );
}

#[tokio::test]
async fn an_unanswered_question_that_times_out_clears_the_item() {
    let w = world_publication(arc(|_, _| Turn::Hang), Some(Duration::from_secs(2))).await;
    let (id, heard, question) = asked(&w, "Still there?").await;
    assert_eq!(of_task(&w, &id).len(), 1, "it is listed while it waits");

    assert_eq!(heard.await.unwrap(), None, "no answer came in time");
    assert_eq!(
        w.core.store.question(&question).unwrap().state,
        QuestionState::Expired
    );
    assert!(of_task(&w, &id).is_empty(), "{:?}", items(&w));
}

#[tokio::test]
async fn a_run_that_ends_with_the_question_unanswered_clears_the_item() {
    let w = crew(arc(|_, _| Turn::Hang)).await;
    let (id, heard, question) = asked(&w, "Which branch?").await;
    let run = active_run(&w, &w.worker(&id));

    w.core
        .store
        .finish_run(&run, RunState::Failed, Some("engine exited"))
        .unwrap();
    assert_eq!(
        w.core.store.question(&question).unwrap().state,
        QuestionState::Expired
    );
    assert!(of_task(&w, &id).is_empty(), "{:?}", items(&w));
    drop(heard);
}

#[tokio::test]
async fn a_pending_row_whose_run_is_no_longer_waiting_is_never_an_item() {
    // A row left `pending` beside a run that is not waiting on it (a crash between the two writes) is not a wait.
    let w = crew(arc(|_, _| Turn::Hang)).await;
    let (id, _heard, question) = asked(&w, "Left behind?").await;
    let run = active_run(&w, &w.worker(&id));
    let db = rusqlite::Connection::open(w._dir.path().join("data/orbyn.sqlite3")).unwrap();
    db.busy_timeout(Duration::from_secs(5)).unwrap();
    db.execute("UPDATE runs SET state = 'failed' WHERE id = ?1", [&run])
        .unwrap();
    assert_eq!(
        w.core.store.question(&question).unwrap().state,
        QuestionState::Pending
    );
    assert!(of_task(&w, &id).is_empty(), "{:?}", items(&w));
}

#[tokio::test]
async fn a_lead_thread_question_raises_no_item() {
    let w = crew(arc(|_, _| Turn::Hang)).await;
    // A running worker task beside it, so the read has something to be confused by.
    let task = started_hanging(&w, "Another job.").await;
    let mut admitted = None;
    w.until("the lead can be admitted", |w| {
        match w.core.store.admit_run(crate::store::Admission {
            thread_id: &w.lead,
            prompt: "Plan.",
            actor: "test",
        }) {
            Ok(run) => {
                admitted = Some(run);
                true
            }
            Err(crate::error::CoreError::ThreadBusy) => false,
            Err(error) => panic!("lead admission: {error}"),
        }
    })
    .await;
    let lead_run = admitted.unwrap();
    w.core.store.mark_starting(&lead_run.id).unwrap();
    w.core.store.mark_running(&lead_run.id).unwrap();

    let (_heard, _question) = ask(&w, &lead_run.id, vec![ask_of("Which color?")]).await;
    assert!(items(&w).is_empty(), "{:?}", items(&w));
    assert!(of_task(&w, &task).is_empty());
    // The question itself is still open for the person in the lead thread, as before.
    assert_eq!(
        w.core
            .store
            .list_questions(Some(&w.lead), Some(QuestionState::Pending))
            .unwrap()
            .len(),
        1
    );
}

#[tokio::test]
async fn the_workers_text_is_scrubbed_capped_on_one_line_and_never_markup() {
    let w = crew(arc(|_, _| Turn::Hang)).await;
    let hostile = format!(
        "<img src=x onerror=alert(1)> **bold** [x](javascript:alert(1))\n{}",
        "word ".repeat(400)
    );
    let (id, _heard, _) = asked(&w, &hostile).await;
    let item = of_task(&w, &id).remove(0);
    let question = item.question.expect("a clean question is shown");
    assert!(
        question.chars().count() <= 600,
        "{}",
        question.chars().count()
    );
    assert!(!question.contains('\n'), "{question}");
    // The text is the worker's, carried as plain characters: nothing is stripped or rewritten into markup.
    assert!(
        question.starts_with("<img src=x onerror=alert(1)> **bold**"),
        "{question}"
    );
    let reason = item.reason.expect("a reason");
    assert!(reason.chars().count() <= 160, "{}", reason.chars().count());
    assert!(!reason.contains('\n'));
}

#[tokio::test]
async fn a_question_that_holds_a_secret_shows_no_part_of_it() {
    let w = crew(arc(|_, _| Turn::Hang)).await;
    let secret = format!("ghp_{}", "a1B2c3D4e5".repeat(4));
    let (id, _heard, _) = asked(&w, &format!("Is it fine to use {secret} for the deploy?")).await;
    let item = of_task(&w, &id).remove(0);
    assert!(item.question_hidden);
    assert!(item.question.is_none(), "{:?}", item.question);
    assert!(item.reason.is_none(), "{:?}", item.reason);
    let everything = serde_json::to_string(&w.core.crew_needs_you().unwrap()).unwrap();
    assert!(
        !everything.contains("ghp_") && !everything.contains("deploy"),
        "{everything}"
    );
}

#[tokio::test]
async fn several_questions_in_one_request_are_still_one_item() {
    let w = crew(arc(|_, _| Turn::Hang)).await;
    let id = started_hanging(&w, "Pick.").await;
    let run = active_run(&w, &w.worker(&id));
    let _kept = ask(
        &w,
        &run,
        vec![ask_of("First?"), ask_of("Second?"), ask_of("Third?")],
    )
    .await;
    let ours = of_task(&w, &id);
    assert_eq!(ours.len(), 1, "{ours:?}");
    assert_eq!(
        ours[0].question.as_deref(),
        Some("First? (3 questions in one request)")
    );
}
