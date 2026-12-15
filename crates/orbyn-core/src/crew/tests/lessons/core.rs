//! Crew lessons (KC5 slice 1) on a real `Core`: the one write path and the three sources, on the harness's fake
//! engines and the escape and merge rigs. Nothing here routes or verifies differently: a lesson is data only.

use std::sync::Arc;

use orbyn_contracts as wire;
use serde_json::json;

use crate::crew::lessons::{LessonScope, PersonCorrectionSubtype, TEXT_MAX};
use crate::crew::tests::areas::support::{DAY, rig};
use crate::crew::tests::autopilot::watch::NOW;
use crate::crew::tests::forge::merge_queue::{merging, passed};
use crate::crew::tests::support::harness::{Turn, World, brief, key, report, world};
use crate::crew::{Answering, Mode, Page, Stamper};
use crate::error::CoreError;
use crate::store::{CrewLesson, LessonEvidence};

fn page() -> Page {
    Page::new(Some(200), None).unwrap()
}

fn project_of(w: &World) -> String {
    w.core.store.thread(&w.lead).unwrap().project_id
}

fn lessons_of(w: &World, project: &str) -> Vec<CrewLesson> {
    w.core.store.crew_lessons("repo", Some(project)).unwrap()
}

fn evidence(kind: &str, id: &str) -> LessonEvidence {
    LessonEvidence {
        kind: kind.to_owned(),
        id: id.to_owned(),
    }
}

/// The lesson of `source` a read returned, found by the source it records rather than by the place the read put it:
/// the store's ordering is not a fixture a test can rely on.
fn sourced<'a>(lessons: &'a [CrewLesson], source: &str) -> &'a CrewLesson {
    lessons
        .iter()
        .find(|lesson| lesson.source == source)
        .unwrap_or_else(|| panic!("no {source} lesson: {lessons:?}"))
}

/// The lesson evidence of `kind`, found by the kind it records: the write path's order is not a fixture either.
fn evidence_of<'a>(lesson: &'a CrewLesson, kind: &str) -> &'a LessonEvidence {
    lesson
        .evidence
        .iter()
        .find(|recorded| recorded.kind == kind)
        .unwrap_or_else(|| panic!("no {kind} evidence: {:?}", lesson.evidence))
}

fn decide(project: &str) -> wire::EscapeDecide {
    wire::EscapeDecide {
        project: project.to_owned(),
        seen: wire::EscapeSeen {
            state: wire::EscapeState::Possible,
            gap: None,
        },
        note: None,
    }
}

fn bad(root: &std::path::Path) {
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::write(root.join("docs/bad.txt"), "outside\n").unwrap();
}

/// A start whose brief is its own, so two tasks of one repository are two tasks, not one.
async fn started_doing(w: &World, outcome: &str) -> String {
    let (answer, error) = w.start(brief(json!({ "outcome": outcome })), key()).await;
    assert!(!error, "{answer}");
    answer["task"].as_str().unwrap().to_owned()
}

/// The task's leases are released with its end; a following start of the same files waits for that.
async fn until_released(w: &World, task: &str) {
    let crew = w.task(task).crew_id.clone();
    w.until("the task's leases to be released", |w| {
        w.core
            .live_crew_leases(&crew, crate::util::unix_now())
            .unwrap()
            .is_empty()
    })
    .await;
}

/// A core with a preview on and no run, for the person's own write path.
async fn person_world() -> World {
    world(true, Arc::new(|_, _| Turn::Hang)).await
}

#[tokio::test]
async fn two_tasks_of_one_repository_with_the_same_failure_write_one_lesson() {
    // Every turn leaves the same file outside the lease, so every task fails the same check the same way.
    let w = world(
        true,
        Arc::new(|_, root| {
            bad(root);
            Turn::Report(report("done"))
        }),
    )
    .await;
    let project = project_of(&w);
    let first = started_doing(&w, "First task.").await;
    w.until_state(&first, "stopped").await;
    until_released(&w, &first).await;
    assert!(
        lessons_of(&w, &project).is_empty(),
        "one task with a failure is not a repeated failure"
    );

    // The second task's first failure is the same fingerprint on a second task of the repository.
    let second = started_doing(&w, "Second task.").await;
    w.until("the repeated-failure lesson", |w| {
        !lessons_of(w, &project).is_empty()
    })
    .await;
    let lessons = lessons_of(&w, &project);
    assert_eq!(lessons.len(), 1);
    let lesson = sourced(&lessons, "fingerprint");
    assert_eq!(lesson.scope.as_str(), "repo");
    assert_eq!(lesson.project_id.as_deref(), Some(project.as_str()));
    let ids: Vec<&str> = lesson
        .evidence
        .iter()
        .map(|evidence| evidence.id.as_str())
        .collect();
    assert!(
        ids.contains(&first.as_str()) && ids.contains(&second.as_str()),
        "{ids:?}"
    );
    // The sentence names the check's KIND, never its id: H1 keeps every part of the key out of a lesson.
    assert!(
        lesson
            .text
            .starts_with("Checks like `file_scope` failed on files under `docs` before:"),
        "{}",
        lesson.text
    );
    assert!(
        !lesson.text.contains("chk-"),
        "a check id never enters a lesson: {}",
        lesson.text
    );
    assert!(lesson.text.chars().count() <= TEXT_MAX, "{}", lesson.text);
    assert!(lesson.names_path, "{}", lesson.text);
    assert_eq!(
        (lesson.check_kind.as_deref(), lesson.path_class.as_deref()),
        (Some("file_scope"), Some("docs")),
        "the group key comes from the failing kind and path area"
    );
    assert_eq!(
        (lesson.uses, lesson.hidden_by_cap),
        (0, false),
        "a learned lesson starts unused and visible"
    );
    assert_eq!((lesson.seen_count, lesson.window_days), (Some(2), Some(60)));
    assert_eq!(lesson.correction_subtype, None);

    // A third task with the same failure updates seen_count without rewriting or duplicating the lesson.
    w.until_state(&second, "stopped").await;
    until_released(&w, &second).await;
    let third = started_doing(&w, "Third task.").await;
    w.until_state(&third, "stopped").await;
    until_released(&w, &third).await;
    let after_third = lessons_of(&w, &project);
    assert_eq!(after_third.len(), 1);
    let updated = sourced(&after_third, "fingerprint");
    assert_eq!(updated.seen_count, Some(3));
    assert_eq!(updated.window_days, Some(60));
    assert_eq!(updated.rev, 1);
}

#[tokio::test]
async fn a_possible_escape_writes_nothing_and_a_confirmed_one_writes_one_lesson() {
    let mut rig = rig().await;
    let task = rig.merge(&["src/a"], NOW - 3 * DAY).await;
    rig.revert(&task, NOW);
    let log = rig
        .w
        .core
        .crew_escape_log(&rig.project, None, page())
        .unwrap();
    let escape = log
        .rows
        .iter()
        .find(|row| row.merge_task_id == task)
        .expect("the reverted merge's escape row")
        .clone();
    assert_eq!(escape.state, wire::EscapeState::Possible);
    assert!(
        lessons_of(&rig.w, &rig.project).is_empty(),
        "a possible escape is not learned"
    );

    rig.w
        .core
        .crew_escape_confirm(&escape.id, &decide(&rig.project))
        .unwrap();
    let lessons = lessons_of(&rig.w, &rig.project);
    assert_eq!(lessons.len(), 1);
    let lesson = sourced(&lessons, "revert");
    assert_eq!(
        lesson.text, "A change in `src/a` was reverted.",
        "{}",
        lesson.text
    );
    assert!(lesson.names_path);
    assert_eq!(
        (lesson.check_kind.as_deref(), lesson.path_class.as_deref()),
        (None, Some("src/a")),
        "an escape lesson groups by its first area"
    );
    assert_eq!(
        lesson.evidence,
        [evidence("escape", &escape.id), evidence("merge", &task)]
    );

    // The same confirm again is one lesson, still.
    rig.w
        .core
        .crew_escape_confirm(&escape.id, &decide(&rig.project))
        .unwrap();
    assert_eq!(lessons_of(&rig.w, &rig.project).len(), 1);

    // A person's mark is a confirm: one escape lesson, from the person's recorded reason.
    let marked = rig.merge(&["src/b"], NOW - 2 * DAY).await;
    let marked_escape = rig
        .w
        .core
        .crew_escape_mark(&wire::EscapeMark {
            project: rig.project.clone(),
            merge_task_id: marked.clone(),
            seen: None,
            note: Some("It broke the login page.".to_owned()),
        })
        .unwrap();
    let lessons = lessons_of(&rig.w, &rig.project);
    assert_eq!(lessons.len(), 2);
    let escape_lesson = sourced(&lessons, "escape");
    assert_eq!(
        escape_lesson.text,
        "A change in `src/b` escaped: It broke the login page."
    );
    assert_eq!(
        escape_lesson.evidence,
        [
            evidence("escape", &marked_escape.id),
            evidence("merge", &marked)
        ]
    );
}

#[tokio::test]
async fn a_person_who_reverts_a_merge_leaves_one_revert_lesson() {
    let m = merging(Mode::Full, |_| vec![("docs/note.md", "A note.\n")]).await;
    let id = passed(&m.w, &["docs/**"], "Add a note.").await;
    let _entry =
        m.w.core
            .crew_queue_merge(&id, &m.target, NOW)
            .await
            .unwrap();
    let outcomes = m.process(NOW).await;
    assert!(
        matches!(
            outcomes.as_slice(),
            [crate::crew::MergeOutcome::Merged { .. }]
        ),
        "{outcomes:?}"
    );
    let record = m.w.core.store.crew_merge(&id).unwrap().unwrap();
    let project = project_of(&m.w);
    m.w.core
        .autopilot_answer(
            &id,
            &wire::AutopilotAnswerBody {
                merge_commit: record.merge_commit.clone(),
                text: None,
                reason: None,
                scope: None,
            },
            Answering::Revert,
            NOW + 10,
        )
        .await
        .unwrap();
    let lessons = lessons_of(&m.w, &project);
    assert_eq!(lessons.len(), 1);
    let lesson = sourced(&lessons, "revert");
    assert_eq!(
        lesson.text, "A change in `docs/note.md` was reverted.",
        "{}",
        lesson.text
    );
    assert_eq!(evidence_of(lesson, "merge"), &evidence("merge", &id));

    // A later confirm of the escape it logged does not write a second lesson for one merge.
    let escape = m.w.core.store.crew_escape_of_merge(&id).unwrap().unwrap();
    m.w.core
        .crew_escape_confirm(&escape.id, &decide(&project))
        .unwrap();
    assert_eq!(lessons_of(&m.w, &project).len(), 1);
}

#[tokio::test]
async fn a_persons_correction_stores_only_their_words_as_a_persons_lesson() {
    let w = person_world().await;
    let project = project_of(&w);
    let lesson = w
        .core
        .crew_lesson_from_person_correction(
            LessonScope::Repo(project.clone()),
            "Use pnpm, not npm; the lockfile is pnpm-lock.yaml.",
            vec![evidence("task", "sha256:one")],
        )
        .unwrap();
    assert_eq!(
        (lesson.source.as_str(), lesson.scope.as_str()),
        ("person", "repo")
    );
    assert_eq!(lesson.project_id.as_deref(), Some(project.as_str()));
    assert_eq!(
        lesson.text,
        "Use pnpm, not npm; the lockfile is pnpm-lock.yaml."
    );
    assert!(lesson.edited_by_person);
    assert!(lesson.names_path, "the text names a repository file");
    assert_eq!(lesson.evidence, [evidence("task", "sha256:one")]);
    assert_eq!(lessons_of(&w, &project), vec![lesson]);

    // A global lesson names path classes, not paths.
    let refused = w
        .core
        .crew_lesson_from_person_correction(
            LessonScope::Global,
            "Edit pnpm-lock.yaml before the install.",
            Vec::new(),
        )
        .unwrap_err();
    assert!(refused.to_string().contains("path"), "{refused}");
    let global = w
        .core
        .crew_lesson_from_person_correction(LessonScope::Global, "Use pnpm, not npm.", Vec::new())
        .unwrap();
    assert_eq!(
        (global.scope.as_str(), global.project_id.as_deref()),
        ("global", None)
    );
    assert!(!global.names_path);
    assert_eq!(w.core.store.crew_lessons("global", None).unwrap(), [global]);
}

#[tokio::test]
async fn the_person_write_path_refuses_empty_long_and_secret_words() {
    let w = person_world().await;
    let project = project_of(&w);
    let repo = || LessonScope::Repo(project.clone());
    assert!(matches!(
        w.core
            .crew_lesson_from_person_correction(repo(), "   ", Vec::new()),
        Err(CoreError::Invalid(_))
    ));
    assert!(matches!(
        w.core
            .crew_lesson_from_person_correction(repo(), &"x".repeat(TEXT_MAX + 1), Vec::new()),
        Err(CoreError::Invalid(_))
    ));
    assert!(matches!(
        w.core
            .crew_lesson_from_person_correction(repo(), "A note\u{7}here.", Vec::new()),
        Err(CoreError::Invalid(_))
    ));

    let secret = format!("The token is ghp_{}", "q".repeat(36));
    let refused = w
        .core
        .crew_lesson_from_person_correction(repo(), &secret, Vec::new())
        .unwrap_err();
    match refused {
        CoreError::Refused {
            status,
            code,
            message,
            ..
        } => assert_eq!(
            (status, code, message.as_str()),
            (
                400,
                "secret_refused",
                // Word for word from the wire contract (docs/crew-lessons.md, "Errors").
                "Not saved: this looks like it holds a secret. Edit it and save again."
            )
        ),
        other => panic!("{other}"),
    }
    assert!(
        lessons_of(&w, &project).is_empty(),
        "a refused lesson is not stored"
    );
}

#[tokio::test]
async fn a_global_lesson_refuses_every_way_of_naming_a_path() {
    let w = person_world().await;
    for words in [
        "Update parser.c before the build.",
        "Keep lessons.h in sync.",
        "Check /etc/hosts first.",
        "Look in ../secrets/notes first.",
    ] {
        let refused = w
            .core
            .crew_lesson_from_person_correction(LessonScope::Global, words, Vec::new())
            .unwrap_err();
        assert!(refused.to_string().contains("path"), "{words}: {refused}");
    }
    // An abbreviation is not a file name, and a path class stays allowed.
    for words in [
        "Prefer small commits, e.g. one per fix.",
        "Mind the test folders, i.e. all of them.",
    ] {
        let lesson = w
            .core
            .crew_lesson_from_person_correction(LessonScope::Global, words, Vec::new())
            .unwrap();
        assert!(!lesson.names_path, "{words}");
    }
}

#[tokio::test]
async fn a_lesson_keeps_at_most_five_evidence_ids_on_every_write_path() {
    let w = person_world().await;
    let project = project_of(&w);
    let six: Vec<LessonEvidence> = (0..6)
        .map(|n| evidence("task", &format!("sha256:{n}")))
        .collect();
    let lesson = w
        .core
        .crew_lesson_from_person_correction(LessonScope::Repo(project.clone()), "Use pnpm.", six)
        .unwrap();
    assert_eq!(lesson.evidence.len(), 5, "{:?}", lesson.evidence);
    // The cap keeps the first evidence ids the caller passed, so the first place here is the truncation contract, not
    // a fixture read.
    assert_eq!(lesson.evidence[0], evidence("task", "sha256:0"));
}

/// A task written straight to the harness's store, with a stamped brief and key, so the sample read needs no engine
/// turn: the read is a read of the record.
fn sampled_task(
    w: &World,
    outcome: &str,
    run: &str,
    used: &[String],
    left_out: &[String],
) -> String {
    let stamper = Stamper {
        crew_id: wire::CrewId::new("crew-1").unwrap(),
        engine: wire::CrewToken::new("claude").unwrap(),
        member: wire::CrewMember::new("lead-01").unwrap(),
        now: wire::CrewTimestamp::new("2026-11-12T10:00:00Z").unwrap(),
    };
    let stamped = stamper
        .brief(&brief(json!({ "outcome": outcome })))
        .unwrap();
    let key = stamper.answer_key(&key(), &stamped.id).unwrap();
    w.core
        .store
        .create_crew_task_with_lessons(&stamped, &key, run, used, left_out)
        .unwrap()
        .id
}

#[tokio::test]
async fn the_task_sample_read_answers_the_recorded_row_and_the_one_outcome() {
    let w = person_world().await;
    let task = sampled_task(&w, "A sampled task.", "run-one", &[], &[]);
    let read = w.core.crew_task_samples(&task).unwrap();
    assert_eq!(read.task_id, task);
    assert_eq!(read.samples.len(), 1, "one task records exactly one sample");
    let sample = &read.samples[0];
    assert_eq!(sample.task_id, task);
    assert_eq!(
        sample.project_id, None,
        "the run's lead thread is not there at creation"
    );
    assert_eq!(sample.kind, "implement");
    assert!(!sample.had_lessons);
    assert!(sample.lesson_ids.is_empty());
    assert!(sample.left_out_ids.is_empty());
    assert_eq!(sample.outcome, None);
    assert_eq!(sample.stop_reason, None);
    assert_eq!(sample.engine, None);
    assert_eq!(sample.finished_at, None);
    assert!(!sample.created_at.is_empty(), "the row keeps its times");

    // A brief that carried lessons and left one out keeps both id lists in the sample, ids only.
    let used = vec!["les_one".to_owned(), "les_two".to_owned()];
    let left_out = vec!["les_three".to_owned()];
    let lessoned = sampled_task(&w, "A lessoned task.", "run-two", &used, &left_out);
    let read = w.core.crew_task_samples(&lessoned).unwrap();
    assert!(read.samples[0].had_lessons);
    assert_eq!(read.samples[0].lesson_ids, used);
    assert_eq!(read.samples[0].left_out_ids, left_out);

    // The store's own state move writes the one outcome, and the read answers it with a finish time. Reading twice
    // changes nothing: the record is the same answer.
    w.core
        .store
        .move_crew_task(&task, "cancelled", None)
        .unwrap();
    let finished = w.core.crew_task_samples(&task).unwrap();
    assert_eq!(finished.samples[0].outcome.as_deref(), Some("cancelled"));
    assert_eq!(finished.samples[0].stop_reason, None);
    assert!(finished.samples[0].finished_at.is_some());
    assert_eq!(w.core.crew_task_samples(&task).unwrap(), finished);

    // An unknown task is not found, and with Preview off the read is a route that is not there.
    assert!(matches!(
        w.core.crew_task_samples("sha256:none"),
        Err(CoreError::NotFound(_))
    ));
    // With Preview off the read is refused by the core gate even for a task of that world.
    let off = world(false, Arc::new(|_, _| Turn::Hang)).await;
    let off_task = sampled_task(&off, "A task in the off world.", "run-off", &[], &[]);
    assert!(matches!(
        off.core.crew_task_samples(&off_task),
        Err(CoreError::NotFound(_))
    ));
}

#[tokio::test]
async fn a_persons_correction_subtype_round_trips_for_answer_override_and_finding_edit() {
    let w = person_world().await;
    let project = project_of(&w);
    let cases = [
        (PersonCorrectionSubtype::Answer, "answer"),
        (PersonCorrectionSubtype::Override, "override"),
        (PersonCorrectionSubtype::FindingEdit, "finding_edit"),
    ];
    for (kind, expected) in cases {
        let written = w
            .core
            .crew_lesson_from_person_correction_subtype(
                LessonScope::Repo(project.clone()),
                &format!("Correction for {expected}."),
                vec![evidence("task", "sha256:one")],
                Some(kind),
            )
            .unwrap();
        assert_eq!(written.source, "person");
        assert_eq!(written.correction_subtype.as_deref(), Some(expected));
        assert_eq!(written.seen_count, None);
        assert_eq!(written.window_days, None);
        let read = w.core.store.crew_lesson(&written.id).unwrap().unwrap();
        assert_eq!(read.correction_subtype.as_deref(), Some(expected));
    }

    let plain = w
        .core
        .crew_lesson_from_person_correction(
            LessonScope::Repo(project),
            "Added without subtype.",
            Vec::new(),
        )
        .unwrap();
    assert_eq!(plain.correction_subtype, None);
}
