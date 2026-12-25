//! Scheduled-task clock rules: next aligned slots, anchors, missed ticks and clock changes.

use orbyn_contracts::TaskSchedule;
use time::{OffsetDateTime, UtcOffset};

use crate::error::{CoreError, Result};

const MIN_INTERVAL_MINUTES: u32 = 1;

fn interval_seconds(schedule: &TaskSchedule) -> Result<i64> {
    let minutes = schedule
        .every_minutes
        .filter(|minutes| *minutes >= MIN_INTERVAL_MINUTES)
        .ok_or_else(|| CoreError::Invalid("Choose how many minutes apart.".into()))?;
    Ok(i64::from(minutes) * 60)
}

/// When a schedule next fires after `from`. A webhook has no clock.
pub fn next_run(schedule: &TaskSchedule, from: i64) -> Result<Option<i64>> {
    match schedule.kind.as_str() {
        "webhook" | "after_thread" => Ok(None),
        "interval" => Ok(Some(from + interval_seconds(schedule)?)),
        "fixed_time" => next_fixed(schedule, from).map(Some),
        _ => Err(CoreError::Invalid("Unknown schedule.".into())),
    }
}

/// When a clock-fired task next runs after the slot that was due at `previous_due`.
/// An interval keeps the grid its first `next_run_at` started, so missed ticks land on the
/// next aligned slot instead of walking the schedule later; a manual run before the upcoming
/// slot leaves that slot alone. `now` is passed explicitly so tests can use a fake clock and a
/// clock that moves back or forward is handled by the same arithmetic.
pub fn next_after_fire(
    schedule: &TaskSchedule,
    previous_due: i64,
    now: i64,
) -> Result<Option<i64>> {
    match schedule.kind.as_str() {
        "interval" => {
            let step = interval_seconds(schedule)?;
            let next = if previous_due > now {
                previous_due
            } else {
                let elapsed = now.saturating_sub(previous_due);
                let steps = (elapsed / step).saturating_add(1);
                previous_due.saturating_add(steps.saturating_mul(step))
            };
            Ok(Some(next))
        }
        "fixed_time" => {
            if previous_due > now {
                Ok(Some(previous_due))
            } else {
                next_fixed_after(schedule, now, Some(previous_due)).map(Some)
            }
        }
        _ => next_run(schedule, now),
    }
}

fn next_fixed(schedule: &TaskSchedule, from: i64) -> Result<i64> {
    next_fixed_after(schedule, from, None)
}

/// Computes the next wall-clock occurrence strictly after `from`. When `previous_due` is
/// supplied (post-fire advancement), candidates on the same local calendar date in
/// `schedule.utc_offset_minutes` are skipped so a DST fall-back offset shift cannot
/// double-fire the same day's wall-clock slot.
fn next_fixed_after(schedule: &TaskSchedule, from: i64, previous_due: Option<i64>) -> Result<i64> {
    let invalid = || CoreError::Invalid("Use a time like 09:30.".into());
    let (hour, minute) = schedule
        .time
        .as_deref()
        .and_then(|time| time.split_once(':'))
        .ok_or_else(invalid)?;
    let hour: u8 = hour.parse().map_err(|_| invalid())?;
    let minute: u8 = minute.parse().map_err(|_| invalid())?;
    let offset_secs = schedule
        .utc_offset_minutes
        .checked_mul(60)
        .ok_or_else(|| CoreError::Invalid("That time zone offset is not valid.".into()))?;
    let offset = UtcOffset::from_whole_seconds(offset_secs)
        .map_err(|_| CoreError::Invalid("That time zone offset is not valid.".into()))?;
    let start = OffsetDateTime::from_unix_timestamp(from)
        .map_err(|_| invalid())?
        .to_offset(offset);
    let previous_date = previous_due
        .and_then(|ts| OffsetDateTime::from_unix_timestamp(ts).ok())
        .map(|dt| dt.to_offset(offset).date());
    for ahead in 0..9 {
        let day = start + time::Duration::days(ahead);
        let at = day
            .replace_hour(hour)
            .and_then(|at| at.replace_minute(minute))
            .and_then(|at| at.replace_second(0))
            .and_then(|at| at.replace_nanosecond(0))
            .map_err(|_| invalid())?;
        let weekday = at.weekday().number_days_from_sunday();
        if at.unix_timestamp() > from
            && previous_date.is_none_or(|prev| at.date() > prev)
            && (schedule.weekdays.is_empty() || schedule.weekdays.contains(&weekday))
        {
            return Ok(at.unix_timestamp());
        }
    }
    Err(CoreError::Invalid("Choose at least one valid day.".into()))
}

pub(crate) fn rfc3339(unix: i64) -> Option<String> {
    OffsetDateTime::from_unix_timestamp(unix)
        .ok()?
        .format(&time::format_description::well_known::Rfc3339)
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::{format_unix, parse_time};

    fn rfc3339(unix: i64) -> Option<String> {
        Some(format_unix(unix))
    }

    #[test]
    fn a_fixed_time_lands_on_the_next_allowed_day_in_its_zone() {
        // 2026-11-02 is a Monday; this is 12:00 UTC on it.
        let monday = 1_793_620_800;
        let schedule = |weekdays: Vec<u8>, offset: i32| TaskSchedule {
            kind: "fixed_time".into(),
            every_minutes: None,
            time: Some("09:30".into()),
            weekdays,
            utc_offset_minutes: offset,
            after_thread: None,
            only_on_success: false,
        };
        let tomorrow = next_run(&schedule(vec![], 0), monday).unwrap().unwrap();
        assert_eq!(rfc3339(tomorrow).unwrap(), "2026-11-03T09:30:00Z");
        let friday = next_run(&schedule(vec![5], 0), monday).unwrap().unwrap();
        assert_eq!(rfc3339(friday).unwrap(), "2026-11-06T09:30:00Z");
        let later_today = next_run(&schedule(vec![], -300), monday).unwrap().unwrap();
        assert_eq!(rfc3339(later_today).unwrap(), "2026-11-02T14:30:00Z");
        assert!(next_run(&schedule(vec![9], 0), monday).is_err());
        let interval = TaskSchedule {
            kind: "interval".into(),
            every_minutes: Some(0),
            time: None,
            weekdays: vec![],
            utc_offset_minutes: 0,
            after_thread: None,
            only_on_success: false,
        };
        assert!(next_run(&interval, monday).is_err());
    }

    #[test]
    fn interval_anchor_survives_missed_ticks_manual_runs_and_clock_moves() {
        let schedule = TaskSchedule {
            kind: "interval".into(),
            every_minutes: Some(15),
            time: None,
            weekdays: vec![],
            utc_offset_minutes: 0,
            after_thread: None,
            only_on_success: false,
        };
        let anchor = 1_800_000_000i64;
        let step = 15 * 60;
        // On time: the next slot is one interval after the anchor.
        assert_eq!(
            next_after_fire(&schedule, anchor, anchor).unwrap(),
            Some(anchor + step)
        );
        // Fired a little late: still the same aligned slot, not late + interval.
        assert_eq!(
            next_after_fire(&schedule, anchor, anchor + 20).unwrap(),
            Some(anchor + step)
        );
        // Three missed ticks: catch up once and land on the next grid slot, not now + interval.
        assert_eq!(
            next_after_fire(&schedule, anchor, anchor + 3 * step + 30).unwrap(),
            Some(anchor + 4 * step)
        );
        // A long forward jump stays on the anchor's grid (no catch-up storm).
        assert_eq!(
            next_after_fire(&schedule, anchor, anchor + 7 * step + 5).unwrap(),
            Some(anchor + 8 * step)
        );
        // A manual run before the upcoming slot leaves that slot alone.
        assert_eq!(
            next_after_fire(&schedule, anchor + 4 * step, anchor + 4 * step - 300).unwrap(),
            Some(anchor + 4 * step)
        );
        // A clock that moved back before the upcoming slot still keeps that slot (no earlier refire).
        assert_eq!(
            next_after_fire(&schedule, anchor + step, anchor + 30).unwrap(),
            Some(anchor + step)
        );
        // The original creation rule is unchanged: first run after one interval.
        assert_eq!(next_run(&schedule, anchor).unwrap(), Some(anchor + step));
        let bad = TaskSchedule {
            every_minutes: Some(0),
            ..schedule
        };
        assert!(next_after_fire(&bad, anchor, anchor).is_err());
    }

    #[test]
    fn fixed_time_skips_missed_days_and_keeps_its_wall_clock_across_an_offset_change() {
        let fixed = |offset: i32| TaskSchedule {
            kind: "fixed_time".into(),
            every_minutes: None,
            time: Some("09:00".into()),
            weekdays: vec![],
            utc_offset_minutes: offset,
            after_thread: None,
            only_on_success: false,
        };
        // Monday 09:00 +11:00 = 2026-12-13T22:00:00Z; Tuesday 10:00 +11:00 = 2026-12-14T23:00:00Z.
        let monday = parse_time("2026-12-14T09:00:00+11:00").unwrap();
        let tuesday = parse_time("2026-12-15T10:00:00+11:00").unwrap();
        let next = next_after_fire(&fixed(660), monday, tuesday)
            .unwrap()
            .unwrap();
        assert_eq!(rfc3339(next).unwrap(), "2026-12-15T22:00:00Z"); // Wednesday 09:00 +11:00

        // DST-style offset edit: the clock now reads 08:00 +10:00 (Tuesday local); 09:00 local is
        // still ahead, so the wall-clock anchor lands at 09:00 +10:00 = 2026-12-14T23:00:00Z rather
        // than Wednesday 09:00 +11:00 (2026-12-15T22:00:00Z).
        assert_eq!(
            rfc3339(next_run(&fixed(600), tuesday - 3600).unwrap().unwrap()).unwrap(),
            "2026-12-14T23:00:00Z"
        );
    }

    #[test]
    fn dst_spring_forward_and_fall_back_never_double_fire_or_loop() {
        let fixed = |time: &str, offset: i32, weekdays: Vec<u8>| TaskSchedule {
            kind: "fixed_time".into(),
            every_minutes: None,
            time: Some(time.into()),
            weekdays,
            utc_offset_minutes: offset,
            after_thread: None,
            only_on_success: false,
        };

        // Fall-back repeated hour (US 2026-11-01): task fires at 01:30 EDT (-04:00 = 05:30Z).
        // Thirty minutes later (06:00Z) clocks fall back to 01:00 EST (-05:00).
        // next_after_fire must advance to 2026-11-02T01:30:00-05:00 (06:30Z next day)
        // instead of double-firing at 2026-11-01T01:30:00-05:00 (06:30Z same day).
        let fired_edt = parse_time("2026-11-01T01:30:00-04:00").unwrap();
        let after_fallback = parse_time("2026-11-01T01:00:00-05:00").unwrap();
        let next = next_after_fire(&fixed("01:30", -300, vec![]), fired_edt, after_fallback)
            .unwrap()
            .unwrap();
        assert_eq!(rfc3339(next).unwrap(), "2026-11-02T06:30:00Z");

        // Sunday-only weekly schedule across fall-back advances cleanly to next Sunday (7 days).
        let next_sunday =
            next_after_fire(&fixed("01:30", -300, vec![0]), fired_edt, after_fallback)
                .unwrap()
                .unwrap();
        assert_eq!(rfc3339(next_sunday).unwrap(), "2026-11-08T06:30:00Z");

        // Spring-forward skipped hour (US 2026-03-08): task fired at 02:30 EST (-05:00 = 07:30Z);
        // offset shifts to EDT (-04:00). 02:30 EDT (06:30Z) is already past, so next slot lands
        // cleanly on 2026-03-09T02:30:00-04:00 (06:30Z) without looping.
        let fired_est = parse_time("2026-03-08T02:30:00-05:00").unwrap();
        let next_spring = next_after_fire(&fixed("02:30", -240, vec![]), fired_est, fired_est)
            .unwrap()
            .unwrap();
        assert_eq!(rfc3339(next_spring).unwrap(), "2026-03-09T06:30:00Z");
    }
}
