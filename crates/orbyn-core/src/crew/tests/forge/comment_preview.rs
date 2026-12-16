//! The comment preview and the comment answer build the fix task's brief with one function: what the person reads before
//! sending is what the crew is given. Real `Core`, fake engines, real git in a temporary repository.

use orbyn_contracts::{self as wire, CrewObject};
use serde_json::Value;

use crate::crew::tests::forge::merge_queue::{merging, passed};
use crate::crew::{Answering, MergeOutcome, Mode};
use crate::testing::run_git;

const NOW: i64 = 1_800_000_000;

/// A stored brief as the draft the preview returns: the fields the core stamps are not part of a draft.
fn as_draft(brief: &wire::Brief) -> Value {
    let mut value = CrewObject::Brief(brief.clone()).to_value();
    let fields = value.as_object_mut().expect("a brief is an object");
    for field in [
        "type",
        "v",
        "id",
        "crew_id",
        "author",
        "created_at",
        "run_id",
    ] {
        fields.remove(field);
    }
    value
}

#[tokio::test]
async fn the_preview_brief_is_the_brief_of_the_task_the_comment_creates() {
    let m = merging(Mode::On, |_| vec![("src/feature.txt", "feature\n")]).await;
    let id = passed(&m.w, &["src/**"], "Add a feature.").await;
    m.w.core
        .crew_queue_merge(&id, &m.target, NOW)
        .await
        .unwrap();
    let outcomes = m.process(NOW + 1).await;
    let [MergeOutcome::Merged { merge_commit, .. }] = &outcomes[..] else {
        panic!("the merge did not happen: {outcomes:?}")
    };
    run_git(&m.w.repo, &["checkout", "--detach", "-q", merge_commit]);
    let tasks = || -> Vec<String> {
        m.w.core
            .store
            .crew_work_tasks(&m.w.lead, 100)
            .unwrap()
            .into_iter()
            .map(|task| task.id)
            .collect()
    };
    let before = tasks();
    let text = "  Tidy the feature.  ";

    let preview =
        m.w.core
            .autopilot_comment_preview(
                &id,
                &wire::AutopilotCommentPreviewBody {
                    merge_commit: merge_commit.clone(),
                    text: Some(text.to_owned()),
                },
            )
            .unwrap();
    assert_eq!(tasks(), before, "the preview started nothing");
    let stored = m.w.core.store.crew_merge(&id).unwrap().unwrap();
    assert_eq!(
        (stored.review_state.as_str(), stored.comment),
        ("waiting", None),
        "the preview stored nothing"
    );
    assert!(
        preview.brief["outcome"]
            .as_str()
            .unwrap()
            .contains("Tidy the feature."),
        "{}",
        preview.brief
    );

    m.w.core
        .autopilot_answer(
            &id,
            &wire::AutopilotAnswerBody {
                merge_commit: merge_commit.clone(),
                text: Some(text.to_owned()),
                reason: None,
                scope: None,
            },
            Answering::Comment,
            NOW + 2,
        )
        .await
        .unwrap();
    let after = tasks();
    let created: Vec<_> = after.iter().filter(|task| !before.contains(task)).collect();
    let [created] = &created[..] else {
        panic!("the comment started one fix task: {before:?} then {after:?}")
    };
    let brief = m.w.core.store.crew_brief(created).unwrap().unwrap();
    assert_eq!(
        preview.brief,
        as_draft(&brief),
        "the preview is the brief of the task the comment created"
    );
}
