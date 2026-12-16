use super::figures::{cycle_row, week_rows};
use super::*;
use crate::redaction::{Custom, Redactor, compile};
use orbyn_contracts::{PatternKind, PatternScope};

/// 2025-11-23T00:00:00Z, a Sunday.
const SUNDAY: i64 = 1_763_856_000;

/// The weekday of a Unix instant, Sunday is 0 and Monday is 1, from the known anchor that
/// 1970-01-01 was a Thursday. The read counts Monday as 0; this test counts from the anchor
/// so a wrong fixture cannot agree with a wrong formula.
fn weekday(unix: i64) -> i64 {
    (unix.div_euclid(DAY_SECS) + 4).rem_euclid(7)
}

#[test]
fn a_local_week_starts_on_the_monday_the_person_sees() {
    assert_eq!(weekday(SUNDAY), 0, "the fixture is a Sunday");
    let monday = SUNDAY - 6 * DAY_SECS;
    assert_eq!(weekday(monday), 1, "six days back is the Monday");
    assert_eq!(local_week_start(SUNDAY, 0), monday);
    // The person's Monday 00:00 in a +10:00 zone falls ten hours before UTC's Monday.
    assert_eq!(local_week_start(SUNDAY, 600), monday - 10 * 3_600);
    // Behind UTC it falls after UTC's Monday.
    assert_eq!(local_week_start(SUNDAY, -660), monday + 11 * 3_600);
}

#[test]
fn every_instant_of_a_local_week_names_the_same_monday() {
    let start = local_week_start(SUNDAY, 600);
    // 2025-11-17T00:00:00+10:00 is 2025-11-16T14:00:00Z.
    assert_eq!(start, SUNDAY - 6 * DAY_SECS - 10 * 3_600);
    for hour in [0i64, 1, 23, 24, 6 * 24] {
        assert_eq!(
            local_week_start(SUNDAY - 6 * DAY_SECS + hour * 3_600, 600),
            start
        );
    }
    assert_eq!(local_week_start(start + WEEK_SECS, 600), start + WEEK_SECS);
}

#[test]
fn the_percentiles_are_the_nearest_rank_ones() {
    assert_eq!(p90(&[1]), 1);
    assert_eq!(p90(&(1..=10).collect::<Vec<_>>()), 9);
    assert_eq!(p90(&(1..=20).collect::<Vec<_>>()), 18);
    assert_eq!(median(&[1, 2, 3]), 2);
    assert_eq!(median(&[1, 2, 3, 4]), 2);
}

#[test]
fn a_week_with_no_merge_is_a_zero_bar_between_its_neighbours() {
    let now = SUNDAY;
    let mut weeks = BTreeMap::new();
    let first = local_week_start(SUNDAY - 14 * DAY_SECS, 0);
    weeks.insert(
        first,
        wire::CrewDashboardWeek {
            start: first,
            merges: 2,
            unaided: 1,
            reverted: 0,
        },
    );
    let rows = week_rows(weeks, now, 0);
    assert_eq!(rows.len(), 3, "the first week, the quiet one and this one");
    assert_eq!(rows[0].merges, 2);
    assert_eq!(rows[1].merges, 0);
    assert_eq!(rows[2].start, local_week_start(now, 0));
}

#[test]
fn the_weeks_stop_at_the_newest_fourteen() {
    let mut weeks = BTreeMap::new();
    let first = local_week_start(SUNDAY - 140 * DAY_SECS, 0);
    for week in 0..21 {
        let start = first + week * WEEK_SECS;
        weeks.insert(
            start,
            wire::CrewDashboardWeek {
                start,
                merges: 1,
                unaided: 1,
                reverted: 0,
            },
        );
    }
    let rows = week_rows(weeks, SUNDAY, 0);
    assert_eq!(rows.len(), WEEKS_MAX);
    assert_eq!(rows[rows.len() - 1].start, local_week_start(SUNDAY, 0));
}

#[test]
fn a_long_or_hostile_title_is_capped_and_scrubbed() {
    let person = Redactor::default();
    let long = "x".repeat(TEXT_MAX + 50);
    assert_eq!(shown(&long, &[], &person).chars().count(), TEXT_MAX);
    assert!(
        !shown(
            "token ghp_1234567890123456789012345678901234567890",
            &[],
            &person
        )
        .contains("ghp_1")
    );
}

#[test]
fn a_title_withholds_the_answer_key_and_masks_the_persons_patterns() {
    let person = Redactor::only(vec![Custom {
        name: "Corp id",
        regex: compile(PatternKind::Regex, "corp_[a-z]{6}").unwrap(),
        applies_to: PatternScope::Anywhere,
    }]);
    let needles = vec!["echo orbyn-key-marker-77".to_owned()];
    let title = shown(
        "Ran echo orbyn-key-marker-77 for corp_abcdef and finished.",
        &needles,
        &person,
    );
    assert!(!title.contains("orbyn-key-marker-77"), "{title}");
    assert!(!title.contains("corp_abcdef"), "{title}");
    assert!(title.contains("[check]"), "{title}");
    assert!(title.contains("[hidden: Corp id]"), "{title}");
}

#[test]
fn no_cycle_measured_leaves_the_cycle_out() {
    assert!(cycle_row(Vec::new()).is_none());
    let row = cycle_row(vec![10, 20, 30, 40, 50]).unwrap();
    assert_eq!((row.fastest_s, row.slowest_s), (Some(10), Some(50)));
    assert_eq!(row.median_s, Some(30));
}

#[test]
fn a_tripwire_stop_counts_as_something_the_merge_needed() {
    // A task merged by hand after a trip wire stopped it carries a `tripwire` ledger row. Before this was in
    // `DASHBOARD_KINDS` the row was never read, so the merge read as one that needed nothing from the person.
    let record = crate::crew::fixtures::merge_record("sha256:trip", "/repo", "main", "a trip");
    let merge = Merge {
        record,
        title: String::new(),
        model: None,
        engine: "claude".to_owned(),
        areas: Vec::new(),
        created_unix: None,
        events: vec![AutopilotEvent {
            id: 1,
            crew_id: "crew-1".to_owned(),
            task_id: "sha256:trip".to_owned(),
            kind: "tripwire".to_owned(),
            body: serde_json::json!({ "in_a_row": 3 }),
            at: "2026-01-01T00:00:00Z".to_owned(),
        }],
        answered: false,
    };
    assert_eq!(
        merge.needed(),
        wire::CrewNeeded::Other,
        "a stop the person had to deal with is not unaided"
    );
    assert!(!merge.unaided());
    assert!(DASHBOARD_KINDS.contains(&"tripwire"));
    assert!(OTHER_NEEDED_KINDS.contains(&"tripwire"));
}

#[test]
fn a_list_keeps_its_bound_and_says_when_it_was_cut() {
    let (kept, more) = capped(vec![1, 2, 3], 3);
    assert_eq!((kept, more), (vec![1, 2, 3], false));
    let (kept, more) = capped(vec![1, 2, 3, 4], 3);
    assert_eq!((kept, more), (vec![1, 2, 3], true));
    assert_eq!(capped(Vec::<u8>::new(), 2), (Vec::<u8>::new(), false));
}
