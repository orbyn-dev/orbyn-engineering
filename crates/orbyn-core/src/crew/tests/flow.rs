//! The Flow reads (Crew Preview) on fake engines: the cells of a task's line follow the task through its review, a
//! reviewer's run is a lane and not a row, the reads change nothing, the flag off hides them, and a task that is not
//! final never shows check text.

use orbyn_contracts::{
    CrewObject, FlowCellState as State, FlowStage as Stage, FlowTaskDetail, FlowTaskList,
    FlowTaskRow, object_id,
};
use serde_json::{Value, json};

use super::harness::{KEY_MARKER, Turn, brief, key, world};
use super::review_support::{arc, built, commit_all, crew, finding, reviewed};
use crate::crew::Page;
use crate::store::FindingRepro;

/// A second finished task in the same crew. A task's id is the hash of its brief, which carries the second it was written
/// in, so two identical briefs started together are one task; this one has an outcome of its own.
pub(super) async fn built_another(w: &super::harness::World, outcome: &str, key: Value) -> String {
    let (answer, error) = w
        .start(
            brief(
                json!({ "outcome": outcome, "engine": { "id": "alpha", "assigned_by": "person" } }),
            ),
            key,
        )
        .await;
    assert!(!error, "the second task did not start");
    let id = answer["task"].as_str().unwrap().to_owned();
    w.until_state(&id, "passed").await;
    id
}

pub(super) fn page() -> Page {
    Page::new(None, None).unwrap()
}

/// The list's row for `task`, found by id: the read owns the row order, so a test does not.
fn task_row<'a>(list: &'a FlowTaskList, task: &str) -> &'a FlowTaskRow {
    list.tasks
        .iter()
        .find(|t| t.id == task)
        .expect("the task's row in its crew's list")
}

fn state(list: &FlowTaskList, task: &str, stage: Stage) -> State {
    task_row(list, task)
        .cells
        .iter()
        .find(|c| c.stage == stage)
        .unwrap()
        .state
}

/// Every row of every crew table, by table, read from the store's own connection.
pub(super) fn crew_rows(w: &super::harness::World) -> Vec<(String, i64)> {
    let conn = w.core.store.reader();
    let names: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'crew\\_%' ESCAPE '\\' ORDER BY name")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    names
        .into_iter()
        .map(|name| {
            let count = conn
                .query_row(&format!("SELECT COUNT(*) FROM {name}"), [], |row| {
                    row.get(0)
                })
                .unwrap();
            (name, count)
        })
        .collect()
}

/// Every Flow read for a task and its crew, separated into `(non_lane_text, lane_text)`, so a leak anywhere shows while
/// allowing `FlowLaneDetail` to carry `worker_thread_*` and `lane_thread_*` for `#/threads/{thread_id}` routing (#2893).
async fn everything_parts(
    w: &super::harness::World,
    crew_id: &str,
    task: &str,
) -> (String, String) {
    let list = w
        .core
        .crew_flow_tasks(crew_id, None, None, None, page())
        .unwrap();
    let detail = w.core.crew_flow_task(task).unwrap();
    let crews = w.core.crew_flow_crews(page()).unwrap();
    // Each lane on its own, named as the zoom shows it.
    let mut lanes: Vec<String> = Vec::new();
    for lane in &detail.lanes {
        lanes.push(
            serde_json::to_string(&w.core.crew_flow_lane(task, &lane.lane).await.unwrap()).unwrap(),
        );
    }
    (
        format!(
            "{} {} {}",
            serde_json::to_string(&list).unwrap(),
            serde_json::to_string(&detail).unwrap(),
            serde_json::to_string(&crews).unwrap(),
        ),
        lanes.join(" "),
    )
}

/// Every Flow read for a task and its crew, as one text, so a leak anywhere shows.
async fn everything(w: &super::harness::World, crew_id: &str, task: &str) -> String {
    let (non_lane, lane_text) = everything_parts(w, crew_id, task).await;
    format!("{non_lane} {lane_text}")
}

#[tokio::test]
async fn the_cells_follow_a_task_through_its_review_and_the_reads_change_nothing() {
    let w = crew(arc(|n, root| match n {
        0 => built(root),
        _ => reviewed(vec![finding(
            "src/lib.txt",
            1,
            "It wraps on a large value.",
        )]),
    }))
    .await;
    let subject = w.built_work().await;
    let crew_id = w.task(&subject).crew_id;

    // Built and checked, nothing reviewed yet: the line stops at Checks.
    let before = crew_rows(&w);
    let list = w
        .core
        .crew_flow_tasks(&crew_id, None, None, None, page())
        .unwrap();
    assert_eq!(list.tasks.len(), 1);
    let row = task_row(&list, &subject);
    assert_eq!(row.cells.len(), 10);
    assert_eq!(state(&list, &subject, Stage::Build), State::Done);
    let checks = row.cells.iter().find(|c| c.stage == Stage::Checks).unwrap();
    assert_eq!(checks.state, State::Done);
    assert!(checks.passed.unwrap() >= 1 && checks.passed <= checks.of);
    assert_eq!(state(&list, &subject, Stage::Code), State::Pending);
    assert_eq!(state(&list, &subject, Stage::Merge), State::Pending);
    assert_eq!(list.counts.passed, 1);

    // Two lanes run: the reviewers' tasks are lanes of this task, not rows of the list.
    let lanes = w.review(&subject, &["correctness", "security"]).await;
    for lane in &lanes {
        w.until_state(lane, "passed").await;
    }
    let list = w
        .core
        .crew_flow_tasks(&crew_id, None, None, None, page())
        .unwrap();
    assert_eq!(list.tasks.len(), 1, "a review run is not a work task");
    assert_eq!(list.total, 1);
    assert_eq!(state(&list, &subject, Stage::Code), State::Done);
    assert_eq!(state(&list, &subject, Stage::Security), State::Done);
    assert_eq!(task_row(&list, &subject).round, 1);

    let detail = w.core.crew_flow_task(&subject).unwrap();
    assert_eq!(detail.lanes.len(), 2);
    let lane = detail
        .lanes
        .iter()
        .find(|lane| lane.group == "code")
        .expect("the code lane");
    assert_eq!(
        serde_json::to_value(lane)
            .unwrap()
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>(),
        [
            "added_after_pass",
            "added_by_person",
            "commit",
            "confirmed",
            "engine",
            "findings",
            "group",
            "lane",
            "level",
            "model",
            "round",
            "same_engine",
            "same_engine_allowed_by",
            "state",
            "task",
            "tier",
            "unconfirmed"
        ]
    );
    assert_eq!(lane.group, "code");
    assert_eq!(lane.level.as_deref(), Some("reviewer"));
    assert_eq!(
        lane.tier.as_deref(),
        Some("lead"),
        "the code lane is owed to a merge"
    );
    let security = detail.lanes.iter().find(|l| l.group == "security").unwrap();
    assert_eq!(security.tier.as_deref(), Some("lead"));
    assert!(
        lane.same_engine_allowed_by.is_none(),
        "a cross-vendor review has no same-engine consent authority"
    );
    assert!(lane.commit.as_ref().is_some_and(|c| !c.is_empty()));
    assert_eq!(
        lane.same_engine,
        Some(false),
        "alpha built and beta reviewed"
    );
    assert!(detail.lanes.iter().any(|l| l.group == "security"));
    assert!(
        detail
            .lanes
            .iter()
            .all(|l| l.engine.as_deref() == Some("beta"))
    );
    assert_eq!(detail.findings.len(), 2, "each lane filed the finding");
    assert!(
        detail
            .findings
            .iter()
            .all(|f| !f.blocks && f.check == "unchecked")
    );
    assert_eq!(detail.rounds.len(), 1);
    assert_eq!(detail.brief.purpose, "Add a parse_duration function.");
    // A reviewer's task is not a task to zoom into.
    for lane in &lanes {
        assert!(
            w.core.crew_flow_task(lane).is_err(),
            "a reviewer's task zoomed"
        );
    }

    // A lane is read on its own: the row the zoom shows, what it was given, and the finding it filed with the
    // reviewer's own evidence.
    let one = w
        .core
        .crew_flow_lane(&subject, "correctness")
        .await
        .unwrap();
    assert_eq!(one.task, subject);
    assert_eq!(one.crew, crew_id);
    assert_eq!(
        (one.lane.lane.as_str(), one.lane.group.as_str()),
        ("correctness", "code")
    );
    assert_eq!(one.lane.findings, 1);
    assert_eq!(one.lane.confirmed, 0, "the finding is unchecked");
    assert!(one.lane.commit.is_some(), "the commit the lane read");
    assert!(one.lane.task != subject, "the lane's own task is named");
    assert_eq!(one.given.purpose, "Add a parse_duration function.");
    assert!(one.given.checks_of.is_some_and(|of| of >= 1));
    assert!(one.given.checks_passed.is_some());
    assert_eq!(one.given.commit, one.lane.commit);
    assert_eq!(one.findings.len(), 1);
    let filed = one
        .findings
        .iter()
        .find(|finding| finding.path == "src/lib.txt")
        .expect("the correctness lane's finding");
    assert_eq!((filed.lane.as_str(), filed.line), ("correctness", 1));
    assert_eq!(filed.claim, "It wraps on a large value.");
    assert_eq!(filed.evidence, "Reading the code shows it.");
    assert_eq!(filed.severity, "high");
    assert!(!one.truncated);
    // The security lane is read for itself and does not carry the code lane's finding.
    let security = w.core.crew_flow_lane(&subject, "security").await.unwrap();
    assert_eq!(security.lane.group, "security");
    assert!(security.findings.iter().all(|f| f.lane == "security"));
    // A lane that did not run, a reviewer's own task and a name that is not a lane are refused.
    for lane in &lanes {
        assert!(
            w.core.crew_flow_lane(lane, "correctness").await.is_err(),
            "a reviewer's own task answered for {lane}"
        );
    }
    for (task, lane) in [
        (&subject, "nope"),
        (&subject, "Correctness"),
        (&subject, "a lane"),
    ] {
        assert!(
            w.core.crew_flow_lane(task, lane).await.is_err(),
            "{lane} answered for {task}"
        );
    }

    // Filters: nothing needs the person, so that filter is empty and the counts still say all.
    let none = w
        .core
        .crew_flow_tasks(&crew_id, Some("needs_you"), None, None, page())
        .unwrap();
    assert!(none.tasks.is_empty() && none.counts.all == 1);
    let by_engine = w
        .core
        .crew_flow_tasks(&crew_id, None, Some("alpha"), Some("PARSE"), page())
        .unwrap();
    assert_eq!(by_engine.tasks.len(), 1);
    let other = w
        .core
        .crew_flow_tasks(&crew_id, None, Some("beta"), None, page())
        .unwrap();
    assert!(other.tasks.is_empty());
    assert!(
        w.core
            .crew_flow_tasks(&crew_id, Some("nothing"), None, None, page())
            .is_err()
    );
    let crews = w.core.crew_flow_crews(page()).unwrap();
    assert_eq!(crews.crews.len(), 1);
    let listed = crews
        .crews
        .iter()
        .find(|crew| crew.id == crew_id)
        .expect("the crew's row");
    assert_eq!(listed.tasks, 1);

    // Reading changed no row of any crew table, and no task's state or time.
    let moved = w.task(&subject).updated_at;
    let rows = crew_rows(&w);
    for _ in 0..3 {
        everything(&w, &crew_id, &subject).await;
    }
    assert_eq!(rows, crew_rows(&w));
    assert_eq!(moved, w.task(&subject).updated_at);
    assert!(before.len() >= 20, "every crew table was counted");
}

/// The lane read answers what the lane pages draw and what the Map's lane chips name: the repository rule that asked for
/// the lane, read at the commit the work started from as the review read it, and the change the lane read, pinned at the
/// commit it read. It answers for one lane, and for the work's own task.
#[tokio::test]
async fn a_lane_read_serves_its_rule_and_the_change_it_read_alone() {
    let w = crew(arc(|n, root| match n {
        0 => {
            // The work is committed before it reports, so the checks verify a commit of its own and a lane can be pinned to
            // it: a review of a checkout with nothing committed reads the commit the work started from.
            let turn = built(root);
            commit_all(root, "the work");
            turn
        }
        _ => reviewed(vec![finding(
            "src/lib.txt",
            1,
            "It wraps on a large value.",
        )]),
    }))
    .await;
    // The rules of the commit the work starts from: a locked rule asks for `security` under `src/**`, a rule asks for no
    // lane the change runs, and no rule names `correctness`, which the review call names itself.
    super::review::commit_rules(
        &w,
        &json!({ "required": ["checks"], "lanes": [
            { "lane": "security", "when": { "paths": ["src/**"] }, "locked": true },
            { "lane": "docs", "when": { "paths": ["docs/**"] } },
        ] })
        .to_string(),
    );
    let subject = w.built_work().await;
    let base = w
        .core
        .store
        .crew_run(&subject)
        .unwrap()
        .unwrap()
        .base_commit
        .expect("the commit the work started from");
    let lanes = w.review(&subject, &["correctness", "security"]).await;
    for lane in &lanes {
        w.until_state(lane, "passed").await;
    }

    // The security lane: a rule of the repository asks for it, locks it, and names the paths the change must touch.
    let security = w.core.crew_flow_lane(&subject, "security").await.unwrap();
    assert!(security.given.read_only_checkout);
    assert!(!security.given.author_transcript_shared);
    assert_eq!(security.rule_absent, None);
    let rule = security.rule.expect("the security lane's rule");
    assert!(rule.by_rule, "a rule of the repository asks for it");
    assert!(rule.locked, "the rule locks the lane");
    assert_eq!(rule.when_paths, Some(vec!["src/**".to_owned()]));
    assert_eq!(
        rule.rules,
        vec![orbyn_contracts::FlowLaneRuleEntry {
            title: "security".to_owned(),
            source_path: ".orbyn/crew.json".to_owned(),
            locked: true,
            when_paths: Some(vec!["src/**".to_owned()]),
        }]
    );
    // The change it read: the builder's committed file, as counts and never a patch, from the commit the work started from.
    assert_eq!(security.given.diff_absent, None);
    let diff = security.given.diff.expect("the change the lane read");
    assert_eq!(diff.base, base);
    assert!(diff.files_total >= 1);
    assert!(diff.added >= 1);
    let added = diff
        .files
        .iter()
        .find(|file| file.path == "src/lib.txt")
        .expect("the file the builder committed is in the change the lane read");
    assert_eq!(added.status, "added");
    assert_eq!(security.given.commit, security.lane.commit);
    // The diff is pinned at the commit the lane read: a commit made after the review is not in it.
    std::fs::write(w.repo.join("src/after.txt"), "after the review\n").unwrap();
    commit_all(&w.repo, "after the review");
    let after = w.core.crew_flow_lane(&subject, "security").await.unwrap();
    assert!(
        after
            .given
            .diff
            .expect("the change the lane read")
            .files
            .iter()
            .all(|file| file.path != "src/after.txt"),
        "the lane's diff reads the commit it read, not the checkout's head"
    );
    // The lane read answers one lane: the code lane has its own rule (no rule names it) and its own findings, and the
    // security lane's rule is not in it.
    let code = w
        .core
        .crew_flow_lane(&subject, "correctness")
        .await
        .unwrap();
    assert_eq!(code.rule_absent, None);
    assert!(code.given.read_only_checkout);
    assert!(!code.given.author_transcript_shared);
    let code_rule = code.rule.expect("the code lane answers its rule");
    assert!(!code_rule.by_rule, "no rule of the repository names it");
    assert!(!code_rule.locked);
    assert_eq!(code_rule.when_paths, None, "no rule names it at all");
    assert!(code_rule.rules.is_empty());
    assert_eq!(code.lane.lane, "correctness");
    assert!(code.findings.iter().all(|f| f.lane == "correctness"));
    assert!(security.findings.iter().all(|f| f.lane == "security"));
    assert!(
        code.given.diff.is_some(),
        "the code lane read the same commit"
    );
    // The rule of another lane is not the lane's: `docs` runs for no line of this change, and its paths are not `code`'s.
    assert_ne!(code_rule.when_paths, Some(vec!["docs/**".to_owned()]));
}

#[tokio::test]
async fn a_redacted_commit_still_reads_the_change_the_lane_saw() {
    // The response shows the lane's commit scrubbed, while the change is read from the stored revision: a scrubbed
    // value is not a revision, so reading the shown one would report a readable change as unreadable.
    use orbyn_contracts::{PatternKind, PatternScope, RedactionPatternInput};

    let w = crew(arc(|n, root| match n {
        0 => {
            let turn = built(root);
            commit_all(root, "the work");
            turn
        }
        _ => reviewed(vec![finding(
            "src/lib.txt",
            1,
            "It wraps on a large value.",
        )]),
    }))
    .await;
    let subject = w.built_work().await;
    let lanes = w.review(&subject, &["correctness"]).await;
    for lane in &lanes {
        w.until_state(lane, "passed").await;
    }
    let first = w
        .core
        .crew_flow_lane(&subject, "correctness")
        .await
        .unwrap();
    let commit = first.given.commit.clone().expect("the lane's commit");
    assert_eq!(first.given.diff_absent, None);
    // A personal pattern that matches the commit itself: the row's commit is scrubbed, the revision is not.
    w.core
        .save_redaction_pattern(
            "local",
            None,
            &RedactionPatternInput {
                name: "A commit".into(),
                pattern: commit.clone(),
                kind: PatternKind::Text,
                applies_to: PatternScope::Anywhere,
                accept_broad: None,
            },
        )
        .unwrap();
    let redacted = w
        .core
        .crew_flow_lane(&subject, "correctness")
        .await
        .unwrap();
    let shown = redacted.given.commit.clone().unwrap_or_default();
    assert!(
        shown != commit && shown.contains("A commit"),
        "the response shows the person's own mask over the commit: {shown}"
    );
    assert_eq!(
        redacted.given.diff_absent, None,
        "the change is still read, from the stored revision"
    );
    let diff = redacted.given.diff.expect("the change the lane read");
    assert!(
        diff.files.iter().any(|file| file.path == "src/lib.txt"),
        "the change is the one the lane read"
    );
}

#[tokio::test]
async fn the_answer_key_and_a_checks_text_are_never_in_a_read() {
    let w = crew(arc(|n, root| match n {
        0 => built(root),
        _ => reviewed(vec![]),
    }))
    .await;
    let subject = w.built_work().await;
    let crew_id = w.task(&subject).crew_id;
    let lanes = w.review(&subject, &["correctness"]).await;
    for lane in &lanes {
        w.until_state(lane, "passed").await;
    }

    let stored = w.core.store.crew_evidence(&subject).unwrap();
    assert!(!stored.is_empty());
    let key = w.core.store.crew_answer_key(&subject).unwrap().unwrap();
    let mut forbidden: Vec<String> = vec![key.id.as_str().to_owned()];
    for e in &stored {
        forbidden.extend([
            e.command.as_str().to_owned(),
            e.proves.as_str().to_owned(),
            e.does_not_prove.as_str().to_owned(),
            e.check.as_str().to_owned(),
        ]);
        if !e.excerpt.is_empty() {
            forbidden.push(e.excerpt.clone());
        }
    }
    for check in &key.checks {
        forbidden.push(check.id.as_str().to_owned());
    }
    let (non_lane_text, lane_text) = everything_parts(&w, &crew_id, &subject).await;
    let text = format!("{non_lane_text} {lane_text}");
    for (n, needle) in forbidden.iter().filter(|n| n.len() > 3).enumerate() {
        assert!(
            !text.contains(needle.as_str()),
            "a read holds stored check text number {n}"
        );
    }
    for field in ["worktree", "thread", "protected", "repro", "answer_key"] {
        assert!(!non_lane_text.contains(field), "a read names {field}");
    }
    for field in ["worktree", "protected", "repro", "answer_key"] {
        assert!(!lane_text.contains(field), "a lane read names {field}");
    }
    let worktree = w.core.store.crew_run(&subject).unwrap().unwrap().worktree;
    if let Some(path) = worktree {
        assert!(!text.contains(&path), "a read holds a path on this machine");
    }
}

#[tokio::test]
async fn a_findings_evidence_is_withheld_and_cut_and_keeps_a_path() {
    // A key's command is a needle: longer than the eight characters `withhold` matches, it is replaced wherever it is
    // quoted. The absolute path is not: nothing strips one from a text a Flow screen reads, here or in a claim.
    let command = format!("echo {KEY_MARKER}");
    let path = "/home/someone/repo/src/lib.rs";
    let tail = "words ".repeat(200).trim_end().to_owned();
    let written = format!("The command {command} ran on {path}. {tail}");
    let mut draft = finding("src/lib.txt", 1, "It wraps on a large value.");
    draft["evidence"] = json!(written);
    let w = crew(arc(move |n, root| match n {
        0 => built(root),
        _ => reviewed(vec![draft.clone()]),
    }))
    .await;
    let subject = w.built_work().await;
    let crew_id = w.task(&subject).crew_id;
    let lanes = w.review(&subject, &["correctness"]).await;
    for lane in &lanes {
        w.until_state(lane, "passed").await;
    }

    // What the reviewer wrote is stored whole; only a read scrubs it.
    let stored = w.core.store.crew_findings_of(&subject).unwrap();
    assert_eq!(stored.len(), 1);
    let filed = stored
        .iter()
        .find(|finding| finding.finding.claim.as_str() == "It wraps on a large value.")
        .expect("the filed finding");
    assert_eq!(filed.finding.evidence.as_str(), written);
    let key_id = w
        .core
        .store
        .crew_answer_key(&subject)
        .unwrap()
        .unwrap()
        .id
        .as_str()
        .to_owned();

    let detail = w.core.crew_flow_task(&subject).unwrap();
    let filed = detail
        .findings
        .iter()
        .find(|finding| finding.claim == "It wraps on a large value.")
        .expect("the filed finding");
    let evidence = &filed.evidence;
    assert!(
        !evidence.contains(&command),
        "the key's command reached a read: {evidence}"
    );
    assert!(
        evidence.contains("[check]"),
        "it is withheld, not dropped: {evidence}"
    );
    assert!(
        evidence.contains(path),
        "an absolute path is not stripped: {evidence}"
    );
    assert!(
        evidence.chars().count() <= 300,
        "the text is cut at 300: {}",
        evidence.chars().count()
    );
    assert_ne!(
        evidence, "Withheld.",
        "withholding happens before the leak check"
    );
    // The lane read serves the same scrubbed text, and never the key's id.
    let one = w
        .core
        .crew_flow_lane(&subject, "correctness")
        .await
        .unwrap();
    let filed = one
        .findings
        .iter()
        .find(|finding| finding.claim == "It wraps on a large value.")
        .expect("the lane's finding");
    assert_eq!(&filed.evidence, evidence);
    assert!(!filed.evidence.contains(&key_id));
    // The crew's whole read surface is held to it, the lane read included.
    let everything = everything(&w, &crew_id, &subject).await;
    assert!(
        !everything.contains(KEY_MARKER),
        "the key's command reached a read"
    );
    assert!(!everything.contains(&key_id), "the key's id reached a read");
}

#[tokio::test]
async fn a_task_that_is_not_final_shows_no_check_text_and_no_gate_reason() {
    // The first task finishes and leaves Evidence and a Gate; the second never ends.
    let w = crew(arc(|n, root| match n {
        0 => built(root),
        _ => Turn::Hang,
    }))
    .await;
    let done = w.built_work().await;
    let (answer, error) = w.start(brief(json!({})), key()).await;
    assert!(!error, "the second task did not start");
    let running = answer["task"].as_str().unwrap().to_owned();
    let task = w.task(&running);
    assert_eq!(task.state, "running");

    // Give the running task Evidence and a Gate that carry text a reader must not see, built at run time.
    let nonce = format!(
        "nonce-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    );
    // Template rows: any row of the finished task works, because the graft below replaces every field
    // a read looks at.
    let evidence = w.core.store.crew_evidence(&done).unwrap().remove(0);
    let gate = w.core.store.crew_gates(&done).unwrap().remove(0);
    for (object, fields) in [
        (
            CrewObject::Evidence(evidence),
            vec![
                ("check", "chk-graft".to_owned()),
                ("command", format!("run {nonce}")),
                ("excerpt", format!("out {nonce}")),
                ("proves", format!("proves {nonce}")),
                ("does_not_prove", format!("not {nonce}")),
            ],
        ),
        (
            CrewObject::Gate(gate),
            vec![("reason", format!("reason {nonce}"))],
        ),
    ] {
        let mut value: Value = object.to_value();
        value["run_id"] = json!(task.run_id);
        value["crew_id"] = json!(task.crew_id);
        for (key, text) in fields {
            value[key] = json!(text);
        }
        value["id"] = json!(object_id(&value).unwrap());
        w.core
            .store
            .add_crew_object(&running, &CrewObject::parse(&value).unwrap())
            .unwrap();
    }

    let text = everything(&w, &task.crew_id, &running).await;
    assert!(
        !text.contains(&nonce),
        "check text reached a read of a task that is running"
    );
    let detail: FlowTaskDetail = w.core.crew_flow_task(&running).unwrap();
    assert!(detail.gates.iter().all(|g| g.reason.is_none()));
    // The finished one may show its gates' reasons.
    let finished = w.core.crew_flow_task(&done).unwrap();
    assert!(finished.gates.iter().all(|g| g.reason.is_some()));
    // Running sorts nowhere special, and the line says so.
    let list = w
        .core
        .crew_flow_tasks(&task.crew_id, None, None, None, page())
        .unwrap();
    assert_eq!(list.tasks.len(), 2);
    let row = list.tasks.iter().find(|t| t.id == running).unwrap();
    assert_eq!(
        row.cells
            .iter()
            .find(|c| c.stage == Stage::Build)
            .unwrap()
            .state,
        State::Running
    );
}

#[tokio::test]
async fn a_merge_waiting_for_the_person_needs_you_and_rises_to_the_top() {
    let w = crew(arc(|_, root| built(root))).await;
    let first = w.built_work().await;
    let crew_id = w.task(&first).crew_id;
    let second = built_another(&w, "Add a second function.", key()).await;
    assert_ne!(first, second);
    // The older task waits for a person at the merge queue.
    let entry = crate::crew::fixtures::merge_entry(&first, "/repo", "waiting");
    w.core.store.add_merge_entry(&entry).unwrap();

    let list = w
        .core
        .crew_flow_tasks(&crew_id, None, None, None, page())
        .unwrap();
    // Order is the read's contract here: the task that needs the person comes first.
    assert_eq!(
        list.tasks[0].id, first,
        "the row that needs the person comes first"
    );
    let merge = list
        .tasks
        .iter()
        .find(|t| t.id == first)
        .expect("the first row")
        .cells
        .iter()
        .find(|c| c.stage == Stage::Merge)
        .unwrap();
    assert_eq!(merge.state, State::NeedsYou);
    assert_eq!(list.counts.needs_you, 1);
    let only = w
        .core
        .crew_flow_tasks(&crew_id, Some("needs_you"), None, None, page())
        .unwrap();
    assert_eq!(only.tasks.len(), 1);
    // A page of one still says where the next starts.
    let paged = w
        .core
        .crew_flow_tasks(
            &crew_id,
            None,
            None,
            None,
            Page::new(Some(1), None).unwrap(),
        )
        .unwrap();
    assert_eq!(
        (paged.tasks.len(), paged.total, paged.next_offset),
        (1, 2, Some(1))
    );
    let detail = w.core.crew_flow_task(&first).unwrap();
    assert_eq!(detail.merge.unwrap().state, "waiting");
}

#[tokio::test]
async fn with_the_flag_off_the_reads_are_not_found() {
    let w = world(false, arc(|_, _| Turn::Silent)).await;
    assert!(matches!(
        w.core.crew_flow_crews(page()),
        Err(crate::error::CoreError::NotFound(_))
    ));
    assert!(matches!(
        w.core.crew_flow_tasks("crew-1", None, None, None, page()),
        Err(crate::error::CoreError::NotFound(_))
    ));
    assert!(matches!(
        w.core.crew_flow_task("sha256:abc"),
        Err(crate::error::CoreError::NotFound(_))
    ));
}

#[tokio::test]
async fn bad_input_is_refused_and_an_empty_crew_is_an_empty_list() {
    let w = crew(arc(|_, root| built(root))).await;
    for crew in ["", "a b", "../x", &"x".repeat(97)] {
        assert!(
            w.core
                .crew_flow_tasks(crew, None, None, None, page())
                .is_err(),
            "{crew}"
        );
    }
    assert!(w.core.crew_flow_task("../etc").is_err());
    assert!(
        w.core
            .crew_flow_tasks("crew-1", None, None, Some(&"q".repeat(81)), page())
            .is_err()
    );
    let empty = w
        .core
        .crew_flow_tasks("nobody", None, None, None, page())
        .unwrap();
    assert!(empty.tasks.is_empty() && empty.counts.all == 0 && !empty.truncated);
    assert!(matches!(
        w.core.crew_flow_task("sha256:ffff"),
        Err(crate::error::CoreError::NotFound(_))
    ));
}

/// A runtime value that is unique to this run and appears in no constant.
pub(super) fn nonce(label: &str) -> String {
    format!(
        "{label}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    )
}

#[tokio::test]
async fn a_gate_reason_that_quotes_a_repro_or_another_tasks_check_is_withheld() {
    let w = crew(arc(|n, root| match n {
        1 => reviewed(vec![finding(
            "src/lib.txt",
            1,
            "It wraps on a large value.",
        )]),
        _ => built(root),
    }))
    .await;
    let subject = w.built_work().await;
    let crew_id = w.task(&subject).crew_id;
    let lanes = w.review(&subject, &["correctness"]).await;
    for lane in &lanes {
        w.until_state(lane, "passed").await;
    }

    // Another task of the crew has a key whose check is a command of its own.
    let other_check = format!("echo {}", nonce("other-check"));
    let other_key = json!({
        "checks": [{ "id": "chk-other", "kind": "command", "params": { "run": other_check },
            "proves": "It runs." }],
        "protected_paths": ["tests/**"]
    });
    let other = built_another(&w, "Add another function.", other_key).await;
    assert_ne!(other, subject);

    // The lead's repro for the finding is stored apart from any key.
    let repro_command = format!("echo {}", nonce("repro"));
    let repro = json!({ "id": "repro-x", "kind": "command", "params": { "run": repro_command },
        "proves": "It fails." });
    w.core
        .store
        .add_finding_repro(&FindingRepro {
            finding_id: w.first_finding(&subject),
            subject_id: subject.clone(),
            repro: repro.to_string(),
        })
        .unwrap();

    // The lead's free-text reason on a Gate is checked for secrets when written, not for key text.
    // Any gate of the task is a template: its reason is replaced below and its id recomputed.
    let mut gate =
        CrewObject::Gate(w.core.store.crew_gates(&subject).unwrap().remove(0)).to_value();
    gate["reason"] = json!(format!("ran {repro_command} and {other_check}"));
    gate["id"] = json!(object_id(&gate).unwrap());
    w.core
        .store
        .add_crew_object(&subject, &CrewObject::parse(&gate).unwrap())
        .unwrap();
    assert_eq!(
        w.task(&subject).state,
        "passed",
        "the task is final, so reasons are read"
    );

    let text = everything(&w, &crew_id, &subject).await;
    assert!(
        text.contains("ran "),
        "the reason is read once the task is final"
    );
    for (label, secret) in [
        ("the repro command", &repro_command),
        ("the other task's check", &other_check),
    ] {
        assert!(!text.contains(secret.as_str()), "a read holds {label}");
    }
}

#[tokio::test]
async fn only_the_security_lane_is_the_security_review() {
    let w = crew(arc(|n, root| match n {
        0 => built(root),
        _ => reviewed(vec![]),
    }))
    .await;
    let subject = w.built_work().await;
    let crew_id = w.task(&subject).crew_id;
    let lanes = w.review(&subject, &["secrets", "keys"]).await;
    for lane in &lanes {
        w.until_state(lane, "passed").await;
    }
    let list = w
        .core
        .crew_flow_tasks(&crew_id, None, None, None, page())
        .unwrap();
    assert_eq!(
        state(&list, &subject, Stage::Security),
        State::Pending,
        "a lane named secrets is not the Security review"
    );
    assert_eq!(state(&list, &subject, Stage::Code), State::Done);
    let detail = w.core.crew_flow_task(&subject).unwrap();
    assert!(detail.lanes.iter().all(|l| l.group == "code"));
}

/// The You cell of a task's row: the list's and the zoom's, which must agree.
fn you_cell(w: &super::harness::World, crew_id: &str, id: &str) -> State {
    let list = w
        .core
        .crew_flow_tasks(crew_id, None, None, None, page())
        .unwrap();
    let row = list
        .tasks
        .iter()
        .find(|row| row.id == id)
        .expect("the task's row");
    let listed = row
        .cells
        .iter()
        .find(|cell| cell.stage == Stage::You)
        .unwrap()
        .state;
    let zoomed = w
        .core
        .crew_flow_task(id)
        .unwrap()
        .row
        .cells
        .iter()
        .find(|cell| cell.stage == Stage::You)
        .unwrap()
        .state;
    assert_eq!(listed, zoomed, "the list and the zoom agree");
    listed
}

/// KC3: the You cell reads the one needs-you field, never its own answer. A merge whose break waits on a person is the
/// field's MergeWaiting item, so the cell says Needs you; the same waiting merge with no note that the field names is the
/// ordinary review wait; and a reverted merge is Failed.
#[tokio::test]
async fn the_you_cell_reads_the_one_needs_you_field() {
    let w = crew(arc(|_, root| built(root))).await;
    let id = w.built_work().await;
    let crew_id = w.task(&id).crew_id;
    let mut record = crate::crew::fixtures::merge_record(&id, "/repo", "main", "a break");
    record.crew_id = crew_id.clone();
    record.review_state = "waiting".to_owned();
    record.needs_person = Some("The break needs a person.".to_owned());
    w.core.store.add_crew_merge(&record).unwrap();

    // The field names a merge wait, so the cell says Needs you from that one field.
    let field = w.core.crew_needs_you().unwrap().items;
    let item = field
        .iter()
        .find(|item| item.id == id)
        .expect("the field names the merge wait");
    assert_eq!(item.kind, orbyn_contracts::NeedsYouKind::MergeWaiting);
    assert_eq!(you_cell(&w, &crew_id, &id), State::NeedsYou);

    // Without a note for a person the field no longer names it: the cell is the ordinary review wait, not Needs you.
    w.core.store.set_merge_needs_person(&id, None).unwrap();
    assert!(
        w.core
            .crew_needs_you()
            .unwrap()
            .items
            .iter()
            .all(|item| item.id != id),
        "the field no longer names the merge"
    );
    assert_eq!(you_cell(&w, &crew_id, &id), State::ReviewWaiting);

    // A reverted merge is Failed, and the field names nothing.
    w.core
        .store
        .set_merge_review(&id, "reverted", None)
        .unwrap();
    assert!(
        w.core
            .crew_needs_you()
            .unwrap()
            .items
            .iter()
            .all(|item| item.id != id)
    );
    assert_eq!(you_cell(&w, &crew_id, &id), State::Failed);
}

#[tokio::test]
async fn a_lane_read_reports_read_only_checkout_rules_and_keeps_h1_withheld() {
    let command = format!("echo {KEY_MARKER}");
    let mut draft = finding("src/lib.txt", 1, "It wraps on a large value.");
    draft["evidence"] = json!(format!("The command {command} triggered a failure."));
    let w = crew(arc(move |n, root| match n {
        0 => {
            let turn = built(root);
            commit_all(root, "the work");
            turn
        }
        _ => reviewed(vec![draft.clone()]),
    }))
    .await;
    super::review::commit_rules(
        &w,
        &json!({ "required": ["checks"], "lanes": [
            { "lane": "correctness", "locked": false },
            { "lane": "security", "when": { "paths": ["src/**", &format!("{command}/**")] }, "locked": true },
        ] })
        .to_string(),
    );
    let subject = w.built_work().await;
    let lanes = w.review(&subject, &["correctness", "security"]).await;
    for lane in &lanes {
        w.until_state(lane, "passed").await;
    }

    let correctness = w
        .core
        .crew_flow_lane(&subject, "correctness")
        .await
        .unwrap();
    assert!(correctness.given.read_only_checkout);
    assert!(!correctness.given.author_transcript_shared);
    let c_rule = correctness.rule.as_ref().expect("correctness rule");
    assert_eq!(c_rule.rules.len(), 1);
    assert_eq!(c_rule.rules[0].title, "correctness");
    assert_eq!(c_rule.rules[0].source_path, ".orbyn/crew.json");
    assert!(!c_rule.rules[0].locked);
    assert_eq!(c_rule.rules[0].when_paths, None);

    let security = w.core.crew_flow_lane(&subject, "security").await.unwrap();
    assert!(security.given.read_only_checkout);
    assert!(!security.given.author_transcript_shared);
    let s_rule = security.rule.as_ref().expect("security rule");
    assert_eq!(s_rule.rules.len(), 1);
    assert_eq!(s_rule.rules[0].title, "security");
    assert_eq!(s_rule.rules[0].source_path, ".orbyn/crew.json");
    assert!(s_rule.rules[0].locked);
    assert!(
        s_rule.rules[0]
            .when_paths
            .as_ref()
            .is_some_and(|paths| paths.iter().any(|p| p == "src/**"))
    );

    let key = w.core.store.crew_answer_key(&subject).unwrap().unwrap();
    let run = w.core.store.crew_run(&subject).unwrap().unwrap();
    let json = format!(
        "{} {}",
        serde_json::to_string(&correctness).unwrap(),
        serde_json::to_string(&security).unwrap()
    );
    assert!(!json.contains(&command), "H1: key command leaked");
    assert!(!json.contains(KEY_MARKER), "H1: key marker leaked");
    assert!(!json.contains(key.id.as_str()), "H1: key id leaked");
    if let Some(worktree) = run.worktree.as_deref() {
        assert!(!json.contains(worktree), "H1: worktree leaked");
    }
    if let Some(thread) = run.worker_thread_id.as_deref() {
        assert_eq!(correctness.worker_thread_id.as_deref(), Some(thread));
        assert_eq!(security.worker_thread_id.as_deref(), Some(thread));
        let task_detail = serde_json::to_string(&w.core.crew_flow_task(&subject).unwrap()).unwrap();
        assert!(
            !task_detail.contains(thread),
            "H1: thread id leaked into task detail"
        );
    }
}

#[tokio::test]
async fn task_gates_endpoint_returns_provenance_and_withholds_reason_until_final() {
    let w = crew(arc(|n, root| match n {
        0 => built(root),
        _ => reviewed(vec![]),
    }))
    .await;
    let subject = w.built_work().await;
    let run = w.core.store.crew_run(&subject).unwrap().unwrap();
    let task = w.task(&subject);

    // Run a review lane so a review gate exists too.
    let lanes = w.review(&subject, &["correctness"]).await;
    for lane in &lanes {
        w.until_state(lane, "passed").await;
    }

    // Add a ConfirmedFinding gate and a Person gate to cover all three deciders ("code", "finding", "person").
    let ev = w.core.store.crew_evidence(&subject).unwrap().remove(0);
    let mut finding_gate = orbyn_contracts::Gate {
        v: 0,
        id: ev.id.clone(),
        crew_id: orbyn_contracts::CrewId::new(&task.crew_id).unwrap(),
        author: orbyn_contracts::CrewAuthor {
            engine: orbyn_contracts::CrewToken::new("core").unwrap(),
            member: None,
            role: orbyn_contracts::CrewRole::Core,
        },
        created_at: orbyn_contracts::CrewTimestamp::new("2026-11-12T10:05:00Z").unwrap(),
        run_id: orbyn_contracts::CrewId::new(&task.run_id).unwrap(),
        stage: orbyn_contracts::GateStage::FindingCheck,
        subject: ev.id.clone(),
        decision: orbyn_contracts::GateDecision::Confirmed,
        decided_by: orbyn_contracts::GateDecider::ConfirmedFinding,
        evidence: vec![ev.id.clone()],
        reason: orbyn_contracts::CrewShortText::new("Repro confirmed the finding.").unwrap(),
        lane: None,
    };
    finding_gate.id = CrewObject::Gate(finding_gate.clone())
        .computed_id()
        .unwrap();
    w.core
        .store
        .add_crew_object(&subject, &CrewObject::Gate(finding_gate))
        .unwrap();

    let mut person_gate = orbyn_contracts::Gate {
        v: 0,
        id: ev.id.clone(),
        crew_id: orbyn_contracts::CrewId::new(&task.crew_id).unwrap(),
        author: orbyn_contracts::CrewAuthor {
            engine: orbyn_contracts::CrewToken::new("person").unwrap(),
            member: None,
            role: orbyn_contracts::CrewRole::Person,
        },
        created_at: orbyn_contracts::CrewTimestamp::new("2026-11-12T10:10:00Z").unwrap(),
        run_id: orbyn_contracts::CrewId::new(&task.run_id).unwrap(),
        stage: orbyn_contracts::GateStage::Checks,
        subject: ev.id.clone(),
        decision: orbyn_contracts::GateDecision::Pass,
        decided_by: orbyn_contracts::GateDecider::Person,
        evidence: Vec::new(),
        reason: orbyn_contracts::CrewShortText::new("Verified manually by person.").unwrap(),
        lane: None,
    };
    person_gate.id = CrewObject::Gate(person_gate.clone()).computed_id().unwrap();
    w.core
        .store
        .add_crew_object(&subject, &CrewObject::Gate(person_gate))
        .unwrap();

    // Finished task: reasons are visible, commits are >=7 chars, deciders map strictly.
    let finished = w.core.crew_flow_task_gates(&subject).await.unwrap();
    assert!(finished.finished);
    assert!(!finished.truncated);
    assert!(finished.gates.iter().any(|g| g.decider == "code"
        && g.rule == "Checks"
        && g.commit.as_deref().is_some_and(|c| c.len() >= 7)
        && g.reason.is_some()));
    assert!(finished.gates.iter().any(|g| g.decider == "finding"
        && g.stage == "finding_check"
        && g.rule == "Finding check"
        && g.outcome == "confirmed"
        && g.commit.as_deref() == Some(ev.commit.as_str())
        && g.reason.as_deref() == Some("Repro confirmed the finding.")));
    assert!(finished.gates.iter().any(|g| g.decider == "person"
        && g.stage == "checks"
        && g.reason.as_deref() == Some("Verified manually by person.")));
    assert!(finished.gates.iter().any(|g| g.stage == "review"
        && g.lane.as_deref() == Some("correctness")
        && g.rule.starts_with("Review · correctness")
        && g.commit.as_deref().is_some_and(|c| c.len() >= 7)));

    // Open task: H1 withholds every gate `reason`, while keeping provenance fields.
    {
        let conn = w.core.store.reader();
        conn.execute(
            "UPDATE crew_tasks SET state = 'verifying' WHERE id = ?1",
            rusqlite::params![subject],
        )
        .unwrap();
    }
    let open = w.core.crew_flow_task_gates(&subject).await.unwrap();
    assert!(!open.finished);
    assert!(!open.gates.is_empty());
    assert!(open.gates.iter().all(|g| g.reason.is_none()));
    let open_json = serde_json::to_string(&open).unwrap();
    assert!(!open_json.contains("Repro confirmed the finding."));
    assert!(!open_json.contains("Verified manually by person."));
    if let Some(wt) = &run.worktree {
        assert!(!open_json.contains(wt));
    }
    if let Some(worker_thread) = &run.worker_thread_id {
        assert!(!open_json.contains(worker_thread));
    }
    if run.lead_thread_id != task.crew_id {
        assert!(!open_json.contains(&run.lead_thread_id));
    }
    assert!(!open_json.contains("thread_id"));
}

#[tokio::test]
async fn flow_task_and_lane_expose_route_rejections_titles_branch_and_dismissed_findings() {
    use orbyn_contracts::{PatternKind, PatternScope, RedactionPatternInput, RejectionWhy};

    let w = crew(arc(|n, root| match n {
        0 => {
            std::fs::write(root.join("src/lib.txt"), "fn parse_duration() {}\n").unwrap();
            Turn::Report(json!({
                "summary": "done",
                "branch": "crew/work-branch",
            }))
        }
        _ => reviewed(vec![finding(
            "src/lib.txt",
            1,
            "It wraps on a large value.",
        )]),
    }))
    .await;
    let subject = w.built_work().await;
    let crew_id = w.task(&subject).crew_id;
    let lanes = w.review(&subject, &["correctness", "security"]).await;
    for lane in &lanes {
        w.until_state(lane, "passed").await;
    }

    // Add a synthetic task RouteDecision carrying a rejected engine whose reason quotes key text,
    // so we verify FlowTaskDetail.route.rejected is mapped and scrubbed.
    let key = w.core.store.crew_answer_key(&subject).unwrap().unwrap();
    let check_cmd = key
        .checks
        .iter()
        .find_map(|c| c.command())
        .unwrap()
        .to_owned();
    let mut task_route = CrewObject::RouteDecision(
        w.core
            .store
            .crew_route_decisions(&subject)
            .unwrap()
            .pop()
            .unwrap(),
    )
    .to_value();
    task_route["rejected"] = json!([{
        "engine": "gamma",
        "why": "disabled",
        "text": format!("Skipped because {check_cmd} is disabled.")
    }]);
    task_route["id"] = json!(object_id(&task_route).unwrap());
    w.core
        .store
        .add_crew_object(&subject, &CrewObject::parse(&task_route).unwrap())
        .unwrap();

    // Dismiss the security finding with a reason masked by a personal pattern.
    let security_finding = w
        .core
        .store
        .crew_findings_of(&subject)
        .unwrap()
        .into_iter()
        .find(|f| f.lane == "security")
        .unwrap();
    w.core
        .crew_dismiss_finding(
            security_finding.finding.id.as_str(),
            &json!({
                "reason": "False positive for secret-token-marker."
            }),
        )
        .await
        .unwrap();
    w.core
        .save_redaction_pattern(
            "local",
            None,
            &RedactionPatternInput {
                name: "Token marker".into(),
                pattern: "secret-token-marker".into(),
                kind: PatternKind::Text,
                applies_to: PatternScope::Anywhere,
                accept_broad: None,
            },
        )
        .unwrap();

    let detail = w.core.crew_flow_task(&subject).unwrap();
    let task_flow_route = detail.route.as_ref().expect("task route");
    assert_eq!(task_flow_route.rejected.len(), 1);
    assert_eq!(task_flow_route.rejected[0].engine, "gamma");
    assert_eq!(task_flow_route.rejected[0].why, RejectionWhy::Disabled);
    assert!(
        !task_flow_route.rejected[0].reason.contains(&check_cmd),
        "task route rejection reason must withhold check text: {}",
        task_flow_route.rejected[0].reason
    );
    assert!(
        task_flow_route.rejected[0].reason.contains("[check]"),
        "task route rejection reason should mark withheld text: {}",
        task_flow_route.rejected[0].reason
    );

    let sec_finding_view = detail
        .findings
        .iter()
        .find(|f| f.id == security_finding.finding.id.as_str())
        .expect("security finding in task detail");
    assert_eq!(
        sec_finding_view.commit.as_deref(),
        Some(security_finding.finding.commit.as_str())
    );
    assert!(!sec_finding_view.blocks);
    assert_eq!(sec_finding_view.check, "unchecked");
    assert_eq!(sec_finding_view.status, "dismissed");
    let dismissed = sec_finding_view
        .dismissed
        .as_ref()
        .expect("dismissed ruling on finding");
    let dismissed_reason = dismissed.reason.as_deref().expect("dismissal reason");
    assert!(!dismissed_reason.contains("secret-token-marker"));
    assert!(dismissed_reason.contains("Token marker"));
    assert!(dismissed.at > 0);

    let security_lane = w.core.crew_flow_lane(&subject, "security").await.unwrap();
    assert_eq!(
        security_lane.worker_branch.as_deref(),
        Some("crew/work-branch")
    );
    let work_run = w.core.store.crew_run(&subject).unwrap().unwrap();
    let worker_tid = work_run.worker_thread_id.as_deref().unwrap();
    let expected_worker_title = w.core.store.thread(worker_tid).unwrap().title;
    let lane_run = w
        .core
        .store
        .crew_run(&security_lane.lane.task)
        .unwrap()
        .unwrap();
    let lane_tid = lane_run.worker_thread_id.as_deref().unwrap();
    let expected_lane_title = w.core.store.thread(lane_tid).unwrap().title;
    assert_eq!(security_lane.worker_thread_id.as_deref(), Some(worker_tid));
    assert_eq!(
        security_lane.worker_thread_title.as_deref(),
        Some(expected_worker_title.as_str())
    );
    assert_eq!(security_lane.lane_thread_id.as_deref(), Some(lane_tid));
    assert_eq!(
        security_lane.lane_thread_title.as_deref(),
        Some(expected_lane_title.as_str())
    );
    let lane_route = security_lane.route.as_ref().expect("lane route");
    assert_eq!(lane_route.engine, "beta");
    assert!(
        lane_route
            .rejected
            .iter()
            .any(|r| r.engine == "alpha" && r.why == RejectionWhy::SameEngineRefused),
        "lane route must expose rejected author engine: {:?}",
        lane_route.rejected
    );
    let lane_finding = security_lane
        .findings
        .iter()
        .find(|f| f.id == security_finding.finding.id.as_str())
        .expect("dismissed finding in lane detail");
    assert_eq!(
        lane_finding.commit.as_deref(),
        Some(security_finding.finding.commit.as_str())
    );
    assert_eq!(lane_finding.status, "dismissed");
    assert!(lane_finding.dismissed.is_some());

    // H1 invariant: list/task/crew reads never carry thread/worktree/protected/repro/answer_key or thread ids;
    // lane detail never carries worktree/protected/repro/answer_key.
    let (non_lane_text, lane_text) = everything_parts(&w, &crew_id, &subject).await;
    for field in ["worktree", "thread", "protected", "repro", "answer_key"] {
        assert!(!non_lane_text.contains(field), "a read names {field}");
    }
    for field in ["worktree", "protected", "repro", "answer_key"] {
        assert!(!lane_text.contains(field), "a lane read names {field}");
    }
    assert!(
        !non_lane_text.contains(worker_tid),
        "worker thread id leaked outside lane detail"
    );
    assert!(
        !non_lane_text.contains(lane_tid),
        "lane thread id leaked outside lane detail"
    );
}
