//! The breaker's rule. Pure: counts and a clock in, a change out; no store, no git.

use orbyn_contracts::EscapeState;

/// The window the breaker reads, in days. Proposed.
pub const WINDOW_DAYS: i64 = 30;
/// Rolling window for earning Full from On, in days. Proposed.
pub const PROMOTE_WINDOW_DAYS: i64 = 30;
/// Consecutive clean merges in the promote window needed to earn Full. Proposed.
pub const PROMOTE_MERGES: u32 = 10;
/// Merges the window needs before the breaker decides anything. Proposed.
pub const MIN_MERGES: u32 = 10;
/// Reverted merges in the window that lower an area. Proposed.
pub const TRIP_REVERTS: u32 = 1;
/// Days in the recovery window for a lowered area to return. Proposed.
pub const RECOVERY_DAYS: i64 = 30;
/// Consecutive clean merges since `recovery_since` (within 30 days) before a lowered area can return. Proposed.
pub const RECOVERY_MERGES: u32 = 10;
use crate::autopilot::Mode;
use orbyn_store::{EscapeRecord, MergeRecord};

/// Merges that touched an area, and incidents (reverts, confirmed escapes, requested changes).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub merges: u32,
    pub reverts: u32,
    pub escapes: u32,
    pub requested_changes: u32,
}

/// What the rule reads: the 30-day window, the recovery span, and consecutive clean streaks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Facts {
    pub window: Counts,
    pub since_recovery: Counts,
    pub promote_clean: u32,
    pub recovery_clean: u32,
}

/// Where an area is stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stored {
    Earning,
    Follows,
    Demoted { recovery_since: i64 },
}

/// What the rule asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Nothing,
    /// Promote the area from `On` to `Full`.
    Promote,
    /// Lower the area from `Full` to `On`.
    Demote,
    /// The area follows its ceiling again.
    Restore,
}

/// Merges of `area` made at or after `since`, reverts, requested changes, and confirmed escapes in that span.
pub fn count_with_escapes(
    merges: &[MergeRecord],
    escapes: &[EscapeRecord],
    area: &str,
    since: i64,
) -> Counts {
    let mine = merges
        .iter()
        .filter(|m| m.merged_unix >= since && m.areas.iter().any(|a| a == area));
    let (mut total, mut reverts, mut requested_changes) = (0u32, 0u32, 0u32);
    for m in mine {
        total = total.saturating_add(1);
        if m.review_state == "reverted" {
            reverts = reverts.saturating_add(1);
        } else if m.review_state == "commented" {
            requested_changes = requested_changes.saturating_add(1);
        }
    }
    let confirmed_escapes = escapes
        .iter()
        .filter(|e| {
            e.state == EscapeState::Confirmed
                && e.decided_unix.unwrap_or(e.found_unix) >= since
                && e.areas.iter().any(|a| a == area)
        })
        .count();
    Counts {
        merges: total,
        reverts,
        escapes: u32::try_from(confirmed_escapes).unwrap_or(u32::MAX),
        requested_changes,
    }
}

/// Convenience count without escapes.
#[cfg(test)]
pub fn count(merges: &[MergeRecord], area: &str, since: i64) -> Counts {
    count_with_escapes(merges, &[], area, since)
}

/// Consecutive clean merges touching `area` with `merged_unix >= since`, sorted by `(merged_unix, id)` ascending.
/// Any merge with `review_state == "reverted"`, `review_state == "commented"`, or a matching `Confirmed` escape resets
/// the streak to `0`; any confirmed escape timestamped between merges (or after the latest merge) resets the streak to `0`.
pub fn consecutive_clean(
    merges: &[MergeRecord],
    escapes: &[EscapeRecord],
    area: &str,
    since: i64,
) -> u32 {
    let mut mine: Vec<&MergeRecord> = merges
        .iter()
        .filter(|m| m.merged_unix >= since && m.areas.iter().any(|a| a == area))
        .collect();
    mine.sort_by_key(|m| (m.merged_unix, m.id));

    let area_escapes: Vec<&EscapeRecord> = escapes
        .iter()
        .filter(|e| e.state == EscapeState::Confirmed && e.areas.iter().any(|a| a == area))
        .collect();

    let mut streak = 0u32;
    let mut prev_unix: Option<i64> = None;

    for m in &mine {
        let escape_between = area_escapes.iter().any(|e| {
            let at = e.decided_unix.unwrap_or(e.found_unix);
            at >= since && at < m.merged_unix && prev_unix.is_none_or(|prev| at >= prev)
        });
        if escape_between {
            streak = 0;
        }
        let merge_escaped = area_escapes.iter().any(|e| e.merge_task_id == m.task_id);
        if m.review_state == "reverted" || m.review_state == "commented" || merge_escaped {
            streak = 0;
        } else {
            streak = streak.saturating_add(1);
        }
        prev_unix = Some(m.merged_unix);
    }

    if let Some(last) = mine.last() {
        let escape_after = area_escapes.iter().any(|e| {
            let at = e.decided_unix.unwrap_or(e.found_unix);
            at >= since && at >= last.merged_unix
        });
        if escape_after {
            streak = 0;
        }
    }

    streak
}

/// The start of the 30-day window that ends at `now`.
pub fn window_start(now: i64) -> i64 {
    now - WINDOW_DAYS * 86_400
}

/// The start of the 30-day promotion window that ends at `now`.
pub fn promote_window_start(now: i64) -> i64 {
    now - PROMOTE_WINDOW_DAYS * 86_400
}

/// The start of the recovery span: `max(recovery_since, now - 30 days)`.
pub fn recovery_window_start(recovery_since: i64, now: i64) -> i64 {
    recovery_since.max(now - RECOVERY_DAYS * 86_400)
}

/// Any revert, confirmed escape, or requested change in the window lowers a promoted area.
pub fn trips(window: Counts) -> bool {
    window.reverts >= TRIP_REVERTS || window.escapes > 0 || window.requested_changes > 0
}

/// A lowered area has reached 10 consecutive clean merges in `max(recovery_since, now - 30 days)`
/// with zero reverts, confirmed escapes, or requested changes in that span.
pub fn recovered(facts: &Facts) -> bool {
    facts.recovery_clean >= RECOVERY_MERGES
        && facts.since_recovery.reverts == 0
        && facts.since_recovery.escapes == 0
        && facts.since_recovery.requested_changes == 0
}

/// What to do with an area. A ceiling that is not `Full` is never changed: the record is shown only.
pub fn decide(facts: &Facts, stored: Stored, ceiling: Mode, _now: i64) -> Change {
    if ceiling != Mode::Full {
        return Change::Nothing;
    }
    match stored {
        Stored::Earning if facts.promote_clean >= PROMOTE_MERGES => Change::Promote,
        Stored::Earning => Change::Nothing,
        Stored::Follows if trips(facts.window) => Change::Demote,
        Stored::Follows => Change::Nothing,
        Stored::Demoted { .. } if recovered(facts) => Change::Restore,
        Stored::Demoted { .. } => Change::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbyn_contracts::{EscapeActor, EscapeSource};

    const NOW: i64 = 1_800_000_000;
    const DAY: i64 = 86_400;

    fn merge(id: i64, task: &str, at: i64, state: &str) -> MergeRecord {
        MergeRecord {
            id,
            task_id: task.into(),
            crew_id: String::new(),
            repo: String::new(),
            branch: String::new(),
            before_commit: String::new(),
            merge_commit: String::new(),
            candidate: String::new(),
            risk: "low".into(),
            reasons: serde_json::json!([]),
            areas: vec!["src/a".into()],
            engine: String::new(),
            mode: "full".into(),
            files: 0,
            lines: 0,
            proof: serde_json::json!({}),
            not_verified: serde_json::json!([]),
            merged_unix: at,
            due_unix: None,
            review_state: state.into(),
            comment: None,
            watch: "unknown".into(),
            reverted_commit: None,
            reverted_reason: None,
            needs_person: None,
        }
    }

    fn escape(id: &str, task: &str, state: EscapeState, decided_unix: Option<i64>) -> EscapeRecord {
        EscapeRecord {
            id: id.into(),
            project_id: "p1".into(),
            merge_task_id: task.into(),
            merged_unix: decided_unix.unwrap_or(NOW),
            source: EscapeSource::PersonMarked,
            state,
            gap: None,
            gap_by: None,
            engine: "claude".into(),
            model: None,
            areas: vec!["src/a".into()],
            lane: None,
            reason: None,
            found_unix: decided_unix.unwrap_or(NOW),
            decided_unix,
            decided_by: decided_unix.map(|_| EscapeActor::Person),
        }
    }

    #[test]
    fn earning_promotes_at_10_consecutive_clean_merges_only_under_full() {
        let mut facts = Facts {
            promote_clean: 9,
            ..Facts::default()
        };
        assert_eq!(
            decide(&facts, Stored::Earning, Mode::Full, NOW),
            Change::Nothing
        );
        facts.promote_clean = 10;
        assert_eq!(
            decide(&facts, Stored::Earning, Mode::Full, NOW),
            Change::Promote
        );
        for ceiling in [Mode::On, Mode::Off] {
            assert_eq!(
                decide(&facts, Stored::Earning, ceiling, NOW),
                Change::Nothing
            );
        }
    }

    #[test]
    fn follows_demotes_on_any_revert_escape_or_requested_change() {
        for window in [
            Counts {
                merges: 1,
                reverts: 1,
                escapes: 0,
                requested_changes: 0,
            },
            Counts {
                merges: 1,
                reverts: 0,
                escapes: 1,
                requested_changes: 0,
            },
            Counts {
                merges: 1,
                reverts: 0,
                escapes: 0,
                requested_changes: 1,
            },
        ] {
            let facts = Facts {
                window,
                ..Facts::default()
            };
            assert_eq!(
                decide(&facts, Stored::Follows, Mode::Full, NOW),
                Change::Demote
            );
            assert_eq!(
                decide(&facts, Stored::Follows, Mode::On, NOW),
                Change::Nothing
            );
            assert_eq!(
                decide(&facts, Stored::Follows, Mode::Off, NOW),
                Change::Nothing
            );
        }
        let clean = Facts {
            window: Counts {
                merges: 10,
                reverts: 0,
                escapes: 0,
                requested_changes: 0,
            },
            ..Facts::default()
        };
        assert_eq!(
            decide(&clean, Stored::Follows, Mode::Full, NOW),
            Change::Nothing
        );
    }

    #[test]
    fn demoted_restores_at_10_clean_merges_with_zero_incidents_under_full() {
        let ok = Facts {
            recovery_clean: 10,
            since_recovery: Counts {
                merges: 10,
                reverts: 0,
                escapes: 0,
                requested_changes: 0,
            },
            ..Facts::default()
        };
        assert_eq!(
            decide(
                &ok,
                Stored::Demoted {
                    recovery_since: NOW - 5 * DAY
                },
                Mode::Full,
                NOW
            ),
            Change::Restore
        );
        assert_eq!(
            decide(
                &ok,
                Stored::Demoted {
                    recovery_since: NOW - 5 * DAY
                },
                Mode::On,
                NOW
            ),
            Change::Nothing
        );
        let short = Facts {
            recovery_clean: 9,
            ..ok
        };
        assert_eq!(
            decide(
                &short,
                Stored::Demoted {
                    recovery_since: NOW - 5 * DAY
                },
                Mode::Full,
                NOW
            ),
            Change::Nothing
        );
        let dirty = Facts {
            recovery_clean: 10,
            since_recovery: Counts {
                merges: 11,
                reverts: 0,
                escapes: 1,
                requested_changes: 0,
            },
            ..Facts::default()
        };
        assert_eq!(
            decide(
                &dirty,
                Stored::Demoted {
                    recovery_since: NOW - 5 * DAY
                },
                Mode::Full,
                NOW
            ),
            Change::Nothing
        );
    }

    #[test]
    fn consecutive_clean_resets_on_revert_comment_or_confirmed_escape_and_ignores_possible() {
        let since = promote_window_start(NOW);
        assert_eq!(since, NOW - 30 * DAY);

        // 10 clean merges inside 30 days, plus 1 older than 30 days.
        let mut merges: Vec<MergeRecord> = (1..=10)
            .map(|i| merge(i, &format!("t{i}"), NOW - (11 - i) * DAY, "waiting"))
            .collect();
        merges.push(merge(0, "t0", NOW - 31 * DAY, "reverted"));
        assert_eq!(consecutive_clean(&merges, &[], "src/a", since), 10);

        // Possible/dismissed escape does not reset streak.
        let possible = [escape(
            "e1",
            "t5",
            EscapeState::Possible,
            Some(NOW - 5 * DAY),
        )];
        assert_eq!(consecutive_clean(&merges, &possible, "src/a", since), 10);

        // Confirmed escape on t5 resets streak so t6..t10 => 5.
        let confirmed = [escape(
            "e1",
            "t5",
            EscapeState::Confirmed,
            Some(NOW - 6 * DAY),
        )];
        assert_eq!(consecutive_clean(&merges, &confirmed, "src/a", since), 5);

        // Confirmed escape timestamped after latest merge resets streak to 0.
        let confirmed_after = [escape("e2", "t0", EscapeState::Confirmed, Some(NOW))];
        assert_eq!(
            consecutive_clean(&merges, &confirmed_after, "src/a", since),
            0
        );

        // Requested change ("commented") on t8 resets streak so t9..t10 => 2.
        merges[7].review_state = "commented".into();
        assert_eq!(consecutive_clean(&merges, &[], "src/a", since), 2);
    }

    #[test]
    fn window_includes_boundary_second_and_counts_escapes_and_comments() {
        let start = window_start(NOW);
        assert_eq!(start, NOW - 30 * DAY);
        let merges = [
            merge(1, "t1", NOW - 29 * DAY, "reverted"),
            merge(2, "t2", NOW - 30 * DAY, "commented"),
            merge(3, "t3", NOW - 31 * DAY, "reverted"),
            merge(4, "t4", NOW - DAY, "waiting"),
        ];
        let escapes = [
            escape("e1", "t4", EscapeState::Confirmed, Some(NOW - DAY)),
            escape("e2", "t1", EscapeState::Possible, None),
        ];
        assert_eq!(
            count_with_escapes(&merges, &escapes, "src/a", start),
            Counts {
                merges: 3,
                reverts: 1,
                escapes: 1,
                requested_changes: 1,
            }
        );
        assert_eq!(count(&merges, "src/b", start), Counts::default());
    }
}
