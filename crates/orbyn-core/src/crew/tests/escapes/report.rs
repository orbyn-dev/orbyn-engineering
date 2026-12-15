//! The escape report (docs/crew/escapes.md, "Report") on a real `Core` with fake engines: the window is one of 30, 60 or 90 days, an
//! unknown project and any other window are refused, a revert is counted possible and reverted, and a read writes nothing.

use crate::crew::tests::areas::support::{DAY, rig};
use crate::crew::tests::autopilot::watch::NOW;
use crate::error::CoreError;

#[tokio::test]
async fn a_revert_is_possible_and_reverted_and_the_merge_is_counted_by_engine_and_area() {
    let mut rig = rig().await;
    let a = rig.merge(&["web/auth"], NOW - 3 * DAY).await;
    let _b = rig.merge(&["web/auth", "docs/guides"], NOW - 2 * DAY).await;
    rig.revert(&a, NOW);
    let report = rig
        .w
        .core
        .crew_escape_report_at(&rig.project, 60, NOW)
        .unwrap();
    assert_eq!(
        (
            report.project.as_str(),
            report.days,
            report.min_merges,
            report.merges
        ),
        (rig.project.as_str(), 60, 10, 2)
    );
    assert_eq!(
        (
            report.possible,
            report.confirmed,
            report.dismissed,
            report.reverted
        ),
        (1, 0, 0, 1)
    );
    let engine = &report.by_engine.rows[0];
    assert_eq!(
        (
            engine.key.as_str(),
            engine.merges,
            engine.possible,
            engine.rate
        ),
        ("alpha", Some(2), 1, None)
    );
    assert!(engine.low_sample);
    let keys: Vec<&str> = report.by_area.rows.iter().map(|r| r.key.as_str()).collect();
    assert_eq!(
        keys,
        ["web/auth", "docs/guides"],
        "a merge counts in each area it touched; busiest first"
    );
    assert_eq!(report.by_area.rows[0].possible, 1);
    assert_eq!(report.by_lane.rows[0].key, "unknown");
    assert!(report.weeks.iter().map(|w| w.merges).sum::<u32>() <= 2);
    // A narrower window leaves out what is older than it: nothing here is older than 30 days.
    assert_eq!(
        rig.w
            .core
            .crew_escape_report_at(&rig.project, 30, NOW)
            .unwrap()
            .merges,
        2
    );
}

#[tokio::test]
async fn an_unknown_project_or_any_other_window_is_refused() {
    let rig = rig().await;
    let core = &rig.w.core;
    assert!(matches!(
        core.crew_escape_report("no-such-project", 60),
        Err(CoreError::NotFound(_))
    ));
    assert!(matches!(
        core.crew_escape_report("not a project", 60),
        Err(CoreError::Invalid(_))
    ));
    for days in [0, 1, 45, 61, 120] {
        assert!(
            matches!(
                core.crew_escape_report(&rig.project, days),
                Err(CoreError::Invalid(_))
            ),
            "{days} days is not a window"
        );
    }
}

#[tokio::test]
async fn a_merge_stamped_after_the_report_clock_is_left_out_of_every_count() {
    // The clock moved back: a merge and its revert carry a time later than the report's `as_of`. No total may count what the weekly
    // series cannot place.
    let mut rig = rig().await;
    let _kept = rig.merge(&["web/auth"], NOW - DAY).await;
    let later = rig.merge(&["web/auth"], NOW + 2 * DAY).await;
    rig.revert(&later, NOW + 3 * DAY);
    let report = rig
        .w
        .core
        .crew_escape_report_at(&rig.project, 30, NOW)
        .unwrap();
    assert_eq!((report.merges, report.possible, report.reverted), (1, 0, 0));
    assert_eq!(report.weeks.iter().map(|w| w.merges).sum::<u32>(), 1);
}
