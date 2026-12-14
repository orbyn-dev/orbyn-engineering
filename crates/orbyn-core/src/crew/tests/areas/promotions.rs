//! Autonomy by area (slice 4j): API reads, watch/person reverts, area promotion/demotion, and review queue scrubbing.

use std::sync::Arc;

use serde_json::json;

use super::support::{
    DAY, a_merge, merged_at, not_found, record_of, rig, stored_merge, waiting_merge,
};
use crate::crew::tests::autopilot::support::events;
use crate::crew::tests::autopilot::watch::{NOW, history};
use crate::crew::tests::support::harness::{Turn, brief, key, world};
use crate::crew::{Mode, ModeScope, Page, ReviewAnswer, WatchOutcome};
use orbyn_contracts as wire;

#[tokio::test]
async fn the_reads_answer_not_found_with_the_flag_off() {
    let w = world(false, Arc::new(|_, _| Turn::Hang)).await;
    let page = Page::new(None, None).unwrap();
    not_found(w.core.autopilot_areas("p", page, NOW));
    not_found(w.core.autopilot_area_history("p", "src/a"));
    not_found(w.core.autopilot_thresholds());
}

#[tokio::test]
async fn the_thresholds_are_served_as_proposed() {
    let r = rig().await;
    let t = r.w.core.autopilot_thresholds().unwrap();
    assert_eq!(
        (
            t.window_days,
            t.min_merges,
            t.trip_reverts,
            t.recovery_days,
            t.recovery_merges,
            t.promote_window_days,
            t.promote_merges,
            t.proposed
        ),
        (30, 10, 1, 30, 10, 30, 10, true)
    );
    let hist = |p, a| r.w.core.autopilot_area_history(p, a);
    let history = hist(&r.project, "src/a").unwrap();
    assert!(history.events.is_empty() && !history.truncated);
    assert!(hist(&r.project, "").unwrap_err().code() == "invalid_input");
    assert!(hist("../x", "src/a").unwrap_err().code() == "invalid_input");
}

/// Two more merges in the project's area `src/x` on another branch, so the window holds 6: one already reverted.
async fn crowd(h: &crate::crew::tests::autopilot::watch::Watched) {
    for (n, reverted) in [(5, false), (6, true)] {
        let (answer, error) = h
            .w
            .start(
                brief(json!({ "files": [{ "path": format!("src/t{n}/**"), "mode": "write" }], "outcome": format!("Task {n}.") })),
                key(),
            )
            .await;
        assert!(!error, "{answer}");
        let task = answer["task"].as_str().unwrap().to_owned();
        let mut record = record_of(
            &h.w,
            &task,
            &["src/x"],
            NOW - 10 - n,
            200 + usize::try_from(n).unwrap(),
        );
        record.branch = "other".into();
        h.w.core.store.add_crew_merge(&record).unwrap();
        if reverted {
            h.w.core
                .store
                .set_merge_reverted(&task, &format!("{:040x}", 0xaaaa_u64))
                .unwrap();
        }
    }
}

#[tokio::test]
async fn a_revert_found_by_the_watch_reaches_the_breaker() {
    let h = history([
        &[("src/a.txt", "a\n")],
        &[("src/b.txt", "b\n")],
        &[("src/state.txt", "BAD\n")],
        &[("src/c.txt", "c\n")],
    ])
    .await;
    crowd(&h).await;
    let project = h.w.core.store.thread(&h.w.lead).unwrap().project_id;
    crate::crew::fixtures::promote_area(&h.w.core, &project, "src/x", NOW - 10 * DAY);
    let outcome =
        h.w.core
            .crew_watch_main(&h.target, NOW + 100)
            .await
            .unwrap();
    let WatchOutcome::Reverted {
        task_id,
        revert_commit,
    } = outcome
    else {
        panic!("{outcome:?}")
    };
    // The third merge, the one that wrote BAD, is the merge the watch reverted.
    let broken = merged_at(&h.w, &h.tasks, NOW + 2);
    assert_eq!(task_id, broken);
    assert_eq!(
        stored_merge(&h.w, &task_id).reverted_commit.as_deref(),
        Some(revert_commit.as_str()),
        "the row records the watch's revert"
    );
    let mode =
        h.w.core
            .store
            .area_mode(&project, "src/x")
            .unwrap()
            .expect("the bisect revert tripped the area");
    assert_eq!(
        (mode.state.as_str(), mode.tripped_at),
        ("demoted", Some(NOW + 100))
    );
    let trail = h.w.core.store.area_events(&project, "src/x", 5).unwrap();
    let event = trail
        .iter()
        .find(|e| e.kind == "demoted")
        .expect("the demoted event");
    assert_eq!(event.cause, revert_commit);
    assert_eq!(events(&h.w, &task_id, "area_demoted").len(), 1);
}

#[tokio::test]
async fn a_revert_the_person_asks_for_reaches_the_breaker() {
    let h = history([
        &[("src/a.txt", "a\n")],
        &[("src/b.txt", "b\n")],
        &[("src/c.txt", "c\n")],
        &[("src/d.txt", "d\n")],
    ])
    .await;
    crowd(&h).await;
    let project = h.w.core.store.thread(&h.w.lead).unwrap().project_id;
    crate::crew::fixtures::promote_area(&h.w.core, &project, "src/x", NOW - 10 * DAY);
    // The branch is not checked out anywhere, as the queue leaves it.
    // The person's answer names a merge waiting for review, not its place in the fixture.
    let commit =
        h.w.core
            .crew_answer_review(
                &waiting_merge(&h),
                ReviewAnswer::Revert(None),
                &h.target,
                NOW + 100,
            )
            .await
            .unwrap()
            .expect("the revert commit");
    let mode =
        h.w.core
            .store
            .area_mode(&project, "src/x")
            .unwrap()
            .expect("the person's revert tripped the area");
    assert_eq!(mode.state, "demoted");
    let trail = h.w.core.store.area_events(&project, "src/x", 5).unwrap();
    let event = trail
        .iter()
        .find(|e| e.kind == "demoted")
        .expect("the demoted event");
    assert_eq!(
        (event.cause.as_str(), event.decided_by.as_str()),
        (commit.as_str(), "breaker")
    );
    assert_eq!(
        h.w.core
            .store
            .area_mode(&project, "src/x")
            .unwrap()
            .unwrap()
            .state,
        "demoted"
    );
}

#[tokio::test]
async fn a_trip_is_evaluated_when_a_merge_is_recorded() {
    let mut r = rig().await;
    crate::crew::fixtures::promote_area(&r.w.core, &r.project, "src/a", NOW - 10 * DAY);
    let task = r.merge(&["src/a"], NOW - 6 * DAY).await;
    r.w.core
        .store
        .set_merge_reverted(&task, &format!("{:040x}", 0xaaaa_u64))
        .unwrap();
    let next = r.merge_recorded(&["src/a"], NOW - 2 * DAY).await;
    let mode = r.mode("src/a").expect("the merge evaluates the revert");
    assert_eq!(mode.state, "demoted");
    let trail = r.w.core.store.area_events(&r.project, "src/a", 5).unwrap();
    let event = trail
        .iter()
        .find(|e| e.kind == "demoted")
        .expect("the demoted event");
    assert!(event.cause.starts_with("merge:"), "{}", event.cause);
    assert_eq!(event.from_mode.as_deref(), Some("full"));
    assert_eq!(events(&r.w, &next, "area_demoted").len(), 1);
    // Looking again records nothing more.
    let stored = r.w.core.store.crew_merge(&next).unwrap().unwrap();
    r.w.core
        .area_breaker_after_merge(&stored, NOW - DAY)
        .unwrap();
    assert_eq!(r.kinds("src/a"), ["promoted", "demoted"]);
    // A ceiling of On is never lowered this way either.
    let mut on = rig().await;
    on.w.core
        .set_crew_autopilot_mode(&ModeScope::Repo(on.project.clone()), Mode::On)
        .unwrap();
    let older = on.merge(&["src/a"], NOW - 6 * DAY).await;
    on.revert(&older, NOW - 4 * DAY);
    for d in [3, 2, 1] {
        on.merge_recorded(&["src/a"], NOW - d * DAY).await;
    }
    assert!(on.mode("src/a").is_none());
}

#[tokio::test]
async fn the_way_back_is_shown_in_progress_then_met_and_queuing_never_waits_for_the_lock() {
    let mut r = rig().await;
    let (tasks, _) = r.tripped().await;
    let any = a_merge(&tasks);
    assert_eq!(r.row("src/a", NOW).state, wire::AutopilotAreaState::Demoted);
    r.merge(&["src/a"], NOW + DAY).await;
    r.merge(&["src/a"], NOW + 2 * DAY).await;
    let row = r.row("src/a", NOW + 3 * DAY);
    assert_eq!(row.state, wire::AutopilotAreaState::Recovering);
    let progress = row.recovery.unwrap();
    assert_eq!(
        (
            progress.clean_days,
            progress.days_needed,
            progress.merges,
            progress.merges_needed
        ),
        (3, 30, 2, 10)
    );
    for d in 3..=10 {
        r.merge(&["src/a"], NOW + d * DAY).await;
    }
    // The lock is held (a long check or a bisect): queuing skips the check instead of waiting.
    let guard = r.w.core.crew_merges.lock().await;
    assert!(!r.w.core.area_restore_if_free(&any, NOW + 10 * DAY).unwrap());
    assert_eq!(r.mode("src/a").unwrap().state, "demoted");
    drop(guard);
    assert!(r.w.core.area_restore_if_free(&any, NOW + 10 * DAY).unwrap());
    assert_eq!(r.mode("src/a").unwrap().state, "follows");
}

#[tokio::test]
async fn the_listed_key_finds_the_history() {
    let mut r = rig().await;
    r.tripped().await;
    let row = r.row("src/a", NOW);
    let history =
        r.w.core
            .autopilot_area_history(&r.project, &row.area_key)
            .unwrap();
    let kinds: Vec<&str> = history.events.iter().map(|e| e.kind.as_str()).collect();
    assert_eq!(kinds, ["demoted", "promoted"]);
    assert_eq!(
        history.events[0].reason.as_deref(),
        Some("Revert in 30 days")
    );
    assert_eq!(
        history.events[1].reason.as_deref(),
        Some("10 clean merges in 30 days")
    );
}

#[tokio::test]
async fn earning_full_promotes_on_tenth_clean_merge_and_demotes_on_escape_revert_or_comment() {
    let mut r = rig().await;
    // 0 merges: no row yet, shown as Earning with 0 clean merges if stored, or once merges start.
    for n in 1..=9 {
        let task = r.merge_recorded(&["src/earn"], NOW - (20 - n) * DAY).await;
        assert!(r.mode("src/earn").is_none(), "merge {n} keeps Earning");
        let row = r.row("src/earn", NOW);
        assert_eq!(row.state, wire::AutopilotAreaState::Earning);
        assert_eq!(row.now, wire::AutopilotMode::On);
        assert_eq!(
            row.promotion,
            Some(wire::AutopilotAreaPromotion {
                clean_merges: u32::try_from(n).unwrap(),
                merges_needed: 10,
                window_days: 30,
                total_merges: u32::try_from(n).unwrap(),
            })
        );
        assert!(events(&r.w, &task, "area_promoted").is_empty());
    }
    // 10th clean merge auto-promotes On -> Full.
    let tenth = r.merge_recorded(&["src/earn"], NOW - 10 * DAY).await;
    let mode = r.mode("src/earn").expect("promoted at 10th clean merge");
    assert_eq!(mode.state, "follows");
    assert_eq!(r.kinds("src/earn"), ["promoted"]);
    assert_eq!(events(&r.w, &tenth, "area_promoted").len(), 1);
    let row = r.row("src/earn", NOW);
    assert_eq!(row.state, wire::AutopilotAreaState::Follows);
    assert_eq!(row.now, wire::AutopilotMode::Full);
    assert_eq!(row.promotion, None);

    // Confirmed escape demotes Full -> On.
    let esc_row =
        r.w.core
            .crew_escape_mark(&wire::EscapeMark {
                project: r.project.clone(),
                merge_task_id: tenth.clone(),
                seen: None,
                note: Some("missed bug".into()),
            })
            .unwrap();
    assert_eq!(esc_row.state, wire::EscapeState::Confirmed);
    let mode = r.mode("src/earn").unwrap();
    assert_eq!(mode.state, "demoted");
    assert_eq!(r.kinds("src/earn"), ["promoted", "demoted"]);
    let hist =
        r.w.core
            .autopilot_area_history(&r.project, "src/earn")
            .unwrap();
    assert_eq!(
        hist.events[0].reason.as_deref(),
        Some("Confirmed escape in 30 days")
    );
    assert_eq!(hist.events[0].record.escapes, Some(1));

    // Re-earning Full after demotion takes 10 clean merges after recovery_since.
    for d in 1..=9 {
        r.merge_recorded(&["src/earn"], NOW + d * DAY).await;
        assert_eq!(r.mode("src/earn").unwrap().state, "demoted");
    }
    r.merge_recorded(&["src/earn"], NOW + 10 * DAY).await;
    assert_eq!(r.mode("src/earn").unwrap().state, "follows");
    assert_eq!(r.kinds("src/earn"), ["promoted", "demoted", "restored"]);

    // Requested change ("commented") also demotes Full -> On via area_breaker_after_comment.
    let commented = r.merge_recorded(&["src/earn"], NOW + 11 * DAY).await;
    r.w.core
        .store
        .set_merge_review(&commented, "commented", Some("please fix"))
        .unwrap();
    let rec = r.w.core.store.crew_merge(&commented).unwrap().unwrap();
    r.w.core
        .area_breaker_after_comment(&rec, NOW + 11 * DAY)
        .unwrap();
    assert_eq!(r.mode("src/earn").unwrap().state, "demoted");
    let hist =
        r.w.core
            .autopilot_area_history(&r.project, "src/earn")
            .unwrap();
    assert_eq!(
        hist.events[0].reason.as_deref(),
        Some("Requested changes in 30 days")
    );
}

#[tokio::test]
async fn window_expiry_and_streak_resets_keep_earning_area_on_on() {
    let mut r = rig().await;
    // 1 merge older than 30 days (strictly > 30d before NOW - 1*DAY) + 9 merges within 30 days -> stays Earning.
    r.merge_recorded(&["src/win"], NOW - 32 * DAY).await;
    for d in 1..=9 {
        r.merge_recorded(&["src/win"], NOW - (10 - d) * DAY).await;
    }
    assert!(r.mode("src/win").is_none());
    let row = r.row("src/win", NOW);
    assert_eq!(row.state, wire::AutopilotAreaState::Earning);
    assert_eq!(row.promotion.unwrap().clean_merges, 9);

    // A revert on the latest merge in an Earning area resets its clean streak to 0.
    for d in 1..=8 {
        r.merge_recorded(&["src/streak"], NOW - (15 - d) * DAY)
            .await;
    }
    let ninth = r.merge_recorded(&["src/streak"], NOW - 6 * DAY).await;
    r.revert(&ninth, NOW - 5 * DAY);
    // 9th and 10th total merges do NOT promote because the revert broke the streak.
    r.merge_recorded(&["src/streak"], NOW - 4 * DAY).await;
    r.merge_recorded(&["src/streak"], NOW - 3 * DAY).await;
    assert!(r.mode("src/streak").is_none());
    let row = r.row("src/streak", NOW);
    assert_eq!(row.state, wire::AutopilotAreaState::Earning);
    assert_eq!(row.promotion.unwrap().clean_merges, 2);
}

#[tokio::test]
async fn review_queue_lists_promoted_areas_and_clears_on_demotion_override_or_lower_ceiling() {
    let mut r = rig().await;
    let mut earn_tasks = Vec::new();
    for n in 1..=10 {
        earn_tasks.push(r.merge_recorded(&["src/earn"], NOW - (20 - n) * DAY).await);
    }
    let tenth = earn_tasks.last().unwrap().clone();
    let other_task = r.merge_recorded(&["src/other"], NOW - 5 * DAY).await;

    let queue =
        r.w.core
            .autopilot_review_queue(NOW, Page::new(None, None).unwrap())
            .unwrap();
    assert_eq!(queue.promoted_areas.len(), 1);
    let promoted = &queue.promoted_areas[0];
    assert_eq!(promoted.project_id, r.project);
    assert_eq!(promoted.area, "src/earn");
    assert_eq!(promoted.area_key, "src/earn");
    assert_eq!(promoted.promoted_at, NOW - 10 * DAY);
    assert_eq!(
        promoted.record,
        wire::AutopilotAreaRecord {
            merges: 10,
            reverts: 0,
            escapes: Some(0),
            window_days: 30,
        }
    );
    let tenth_item = queue
        .items
        .iter()
        .find(|item| item.task_id == tenth)
        .expect("promoted merge in review queue");
    assert_eq!(tenth_item.promoted_areas, vec!["src/earn".to_owned()]);
    assert!(
        tenth_item.area_modes.is_empty(),
        "promoted areas must not populate lowered area_modes"
    );
    let other_item = queue
        .items
        .iter()
        .find(|item| item.task_id == other_task)
        .expect("non-promoted merge in review queue");
    assert!(other_item.promoted_areas.is_empty());

    // Lowering the repo ceiling below Full suppresses both banner and card marker.
    r.w.core
        .set_crew_autopilot_mode(&ModeScope::Repo(r.project.clone()), Mode::On)
        .unwrap();
    let under_on =
        r.w.core
            .autopilot_review_queue(NOW, Page::new(None, None).unwrap())
            .unwrap();
    assert!(under_on.promoted_areas.is_empty());
    assert!(
        under_on
            .items
            .iter()
            .all(|item| item.promoted_areas.is_empty())
    );
    r.w.core
        .set_crew_autopilot_mode(&ModeScope::Repo(r.project.clone()), Mode::Full)
        .unwrap();
    let restored_ceiling =
        r.w.core
            .autopilot_review_queue(NOW, Page::new(None, None).unwrap())
            .unwrap();
    assert_eq!(restored_ceiling.promoted_areas.len(), 1);

    // Subsequent demotion clears both banner and card marker, and a later `restored` keeps it suppressed.
    r.revert(&tenth, NOW - 2 * DAY);
    let after_demote =
        r.w.core
            .autopilot_review_queue(NOW, Page::new(None, None).unwrap())
            .unwrap();
    assert!(after_demote.promoted_areas.is_empty());
    assert!(
        after_demote
            .items
            .iter()
            .all(|item| item.promoted_areas.is_empty())
    );
    for d in 1..=10 {
        r.merge_recorded(&["src/earn"], NOW - DAY + d).await;
    }
    assert_eq!(r.mode("src/earn").unwrap().state, "follows");
    assert_eq!(r.kinds("src/earn"), ["promoted", "demoted", "restored"]);
    let after_restored =
        r.w.core
            .autopilot_review_queue(NOW, Page::new(None, None).unwrap())
            .unwrap();
    assert!(after_restored.promoted_areas.is_empty());
    assert!(
        after_restored
            .items
            .iter()
            .all(|item| item.promoted_areas.is_empty())
    );

    // Manual `off` override suppresses both banner and card marker; clearing it back to follow restores them.
    let mut manual = rig().await;
    let mut manual_tasks = Vec::new();
    for n in 1..=10 {
        manual_tasks.push(
            manual
                .merge_recorded(&["src/manual"], NOW - (20 - n) * DAY)
                .await,
        );
    }
    let manual_tenth = manual_tasks.last().unwrap().clone();
    let before_off = manual
        .w
        .core
        .autopilot_review_queue(NOW, Page::new(None, None).unwrap())
        .unwrap();
    assert_eq!(before_off.promoted_areas.len(), 1);
    manual
        .w
        .core
        .autopilot_area_override(
            &wire::AutopilotAreaOverrideBody {
                project: manual.project.clone(),
                area: "src/manual".into(),
                choice: "off".into(),
                acknowledged: true,
                seen: wire::AutopilotAreaSeen {
                    merges: 10,
                    reverts: 0,
                    tripped_at: None,
                },
                reason: Some("hold manually".into()),
            },
            NOW - DAY,
        )
        .await
        .unwrap();
    let after_off = manual
        .w
        .core
        .autopilot_review_queue(NOW, Page::new(None, None).unwrap())
        .unwrap();
    assert!(after_off.promoted_areas.is_empty());
    let manual_item = after_off
        .items
        .iter()
        .find(|item| item.task_id == manual_tenth)
        .expect("manual area merge in review queue");
    assert!(manual_item.promoted_areas.is_empty());

    manual
        .w
        .core
        .autopilot_area_follow(
            &wire::AutopilotAreaFollowBody {
                project: manual.project.clone(),
                area: "src/manual".into(),
                seen: None,
            },
            NOW - DAY / 2,
        )
        .await
        .unwrap();
    let after_follow = manual
        .w
        .core
        .autopilot_review_queue(NOW, Page::new(None, None).unwrap())
        .unwrap();
    assert_eq!(after_follow.promoted_areas.len(), 1);
    assert_eq!(after_follow.promoted_areas[0].area_key, "src/manual");
    let manual_item_after = after_follow
        .items
        .iter()
        .find(|item| item.task_id == manual_tenth)
        .expect("manual area merge in review queue after follow");
    assert_eq!(
        manual_item_after.promoted_areas,
        vec!["src/manual".to_owned()]
    );
}

#[tokio::test]
async fn review_queue_scrubs_promoted_areas_and_degrades_on_store_error() {
    use orbyn_contracts::{PatternKind, PatternScope, RedactionPatternInput};
    let mut r = rig().await;
    let canary = format!("{}-{}", "zebra", "keys");
    let area = format!("src/{canary}");
    r.w.core
        .save_redaction_pattern(
            "local",
            None,
            &RedactionPatternInput {
                name: "Canary key".into(),
                pattern: canary.clone(),
                kind: PatternKind::Text,
                applies_to: PatternScope::Anywhere,
                accept_broad: None,
            },
        )
        .unwrap();
    let mut tasks = Vec::new();
    for n in 1..=10 {
        tasks.push(r.merge_recorded(&[&area], NOW - (20 - n) * DAY).await);
    }
    let last = tasks.last().unwrap();

    let queue =
        r.w.core
            .autopilot_review_queue(NOW, Page::new(None, None).unwrap())
            .unwrap();
    assert_eq!(queue.promoted_areas.len(), 1);
    assert_eq!(queue.promoted_areas[0].area_key, area);
    assert!(
        !queue.promoted_areas[0].area.contains(&canary)
            && queue.promoted_areas[0]
                .area
                .contains("[hidden: Canary key]"),
        "{}",
        queue.promoted_areas[0].area
    );
    let item = queue
        .items
        .iter()
        .find(|item| item.task_id == *last)
        .expect("scrubbed merge in review queue");
    assert_eq!(item.promoted_areas.len(), 1);
    assert!(
        !item.promoted_areas[0].contains(&canary)
            && item.promoted_areas[0].contains("[hidden: Canary key]"),
        "{}",
        item.promoted_areas[0]
    );

    // Store read error degrades gracefully to empty promoted_areas without failing the Review queue.
    r.w.core.store.break_area_modes_for_test();
    let degraded =
        r.w.core
            .autopilot_review_queue(NOW, Page::new(None, None).unwrap())
            .unwrap();
    assert!(degraded.promoted_areas.is_empty());
    assert!(!degraded.items.is_empty());
    r.w.core.store.fix_area_modes_for_test();
}
