//! The escape report (docs/crew/escapes.md, "Report"): a project's merges, escapes, gaps, checks and a per-week series over 30, 60 or 90
//! days, grouped by engine, area and lane. **Display only:** nothing here feeds the circuit breaker, the Router or any gate. Possible,
//! confirmed and dismissed are separate numbers; a rate is confirmed escapes over merges, and absent under the stored `min_merges`.
//! Merges record an engine and areas but no model or lane, so a model or lane row has no merge count and no rate.

use std::collections::BTreeMap;

use orbyn_contracts as wire;

use super::thresholds::escape_thresholds;
use crate::app::Core;
use crate::crew::autopilot::valid_id;
use crate::crew::redact;
use crate::error::{CoreError, Result};
use crate::store::{EscapeReportData, EscapeReportMerge};
use crate::util::unix_now;
use orbyn_contracts::{EscapeGap, EscapeSource, EscapeState};

/// The window a report asks for when it names none.
pub const ESCAPE_REPORT_DAYS_DEFAULT: u32 = 60;

/// The most rows one grouped list holds; `truncated` says when more groups existed.
pub const ESCAPE_REPORT_ROWS_MAX: usize = 16;

/// The key an escape with no lane recorded is grouped under.
const UNKNOWN: &str = "unknown";

const DAY: i64 = 86_400;
const WEEK: i64 = 7 * DAY;

/// The Unix second of the UTC Monday 00:00 of the week holding `at`. Day 0 (1 Jan 1970) was a Thursday.
fn week_start(at: i64) -> i64 {
    let day = at.div_euclid(DAY);
    (day - (day + 3).rem_euclid(7)) * DAY
}

#[derive(Default, Clone, Copy)]
struct Group {
    merges: u32,
    possible: u32,
    confirmed: u32,
    dismissed: u32,
}

impl Group {
    fn add(&mut self, state: EscapeState) {
        match state {
            EscapeState::Possible => self.possible += 1,
            EscapeState::Confirmed => self.confirmed += 1,
            EscapeState::Dismissed => self.dismissed += 1,
        }
    }
}

/// Rows busiest first (merges, then escapes, then key), cut at the cap with `truncated` saying so.
fn list(mut rows: Vec<wire::EscapeReportRow>, cap: usize) -> wire::EscapeReportList {
    rows.sort_by(|a, b| {
        let a_escapes = a.possible + a.confirmed + a.dismissed;
        let b_escapes = b.possible + b.confirmed + b.dismissed;
        (
            std::cmp::Reverse(a.merges.unwrap_or(0)),
            std::cmp::Reverse(a_escapes),
            &a.key,
            &a.model,
        )
            .cmp(&(
                std::cmp::Reverse(b.merges.unwrap_or(0)),
                std::cmp::Reverse(b_escapes),
                &b.key,
                &b.model,
            ))
    });
    let truncated = rows.len() > cap;
    rows.truncate(cap);
    wire::EscapeReportList { rows, truncated }
}

/// A row with merges recorded: a rate from the sample threshold up, confirmed escapes only.
fn counted_row(key: &str, group: Group, min_merges: u32) -> wire::EscapeReportRow {
    let low_sample = group.merges < min_merges;
    wire::EscapeReportRow {
        key: redact(key),
        model: None,
        merges: Some(group.merges),
        possible: group.possible,
        confirmed: group.confirmed,
        dismissed: group.dismissed,
        rate: (!low_sample && group.merges > 0)
            .then(|| f64::from(group.confirmed) / f64::from(group.merges)),
        low_sample,
    }
}

/// A row whose merges are not recorded for its grouping: escape counts alone, never a rate.
fn escapes_only_row(key: &str, model: Option<&str>, group: Group) -> wire::EscapeReportRow {
    wire::EscapeReportRow {
        key: redact(key),
        model: model.map(redact),
        merges: None,
        possible: group.possible,
        confirmed: group.confirmed,
        dismissed: group.dismissed,
        rate: None,
        low_sample: true,
    }
}

/// The report's figures over rows already read. Pure, so a test can seed rows without a store.
pub(crate) fn build_report(
    project: &str,
    days: u32,
    now: i64,
    min_merges: u32,
    data: &EscapeReportData,
    cap: usize,
) -> wire::EscapeReport {
    let since = now - i64::from(days) * DAY;
    let mut weeks: BTreeMap<i64, wire::EscapeReportWeek> = BTreeMap::new();
    let mut at = week_start(since);
    while at <= now {
        weeks.insert(
            at,
            wire::EscapeReportWeek {
                week_start: at,
                merges: 0,
                possible: 0,
                confirmed: 0,
            },
        );
        at += WEEK;
    }
    let mut engines: BTreeMap<&str, Group> = BTreeMap::new();
    let mut areas: BTreeMap<&str, Group> = BTreeMap::new();
    for EscapeReportMerge {
        engine,
        areas: merge_areas,
        merged_unix,
    } in &data.merges
    {
        engines.entry(engine).or_default().merges += 1;
        for area in merge_areas {
            areas.entry(area).or_default().merges += 1;
        }
        if let Some(week) = weeks.get_mut(&week_start(*merged_unix)) {
            week.merges += 1;
        }
    }
    let mut models: BTreeMap<(&str, &str), Group> = BTreeMap::new();
    let mut lanes: BTreeMap<&str, Group> = BTreeMap::new();
    let mut gaps = wire::EscapeReportGaps {
        test_gap: 0,
        tooling_gap: 0,
        unset: 0,
    };
    let (mut possible, mut confirmed, mut dismissed, mut reverted) = (0, 0, 0, 0);
    for escape in &data.escapes {
        let state = escape.state;
        engines.entry(&escape.engine).or_default().add(state);
        if let Some(model) = &escape.model {
            models
                .entry((&escape.engine, model))
                .or_default()
                .add(state);
        }
        for area in &escape.areas {
            areas.entry(area).or_default().add(state);
        }
        lanes
            .entry(escape.lane.as_deref().unwrap_or(UNKNOWN))
            .or_default()
            .add(state);
        if let Some(week) = weeks.get_mut(&week_start(escape.merged_unix)) {
            match state {
                EscapeState::Possible => week.possible += 1,
                EscapeState::Confirmed => week.confirmed += 1,
                EscapeState::Dismissed => {}
            }
        }
        match state {
            EscapeState::Possible => possible += 1,
            EscapeState::Confirmed => {
                confirmed += 1;
                match escape.gap {
                    Some(EscapeGap::TestGap) => gaps.test_gap += 1,
                    Some(EscapeGap::ToolingGap) => gaps.tooling_gap += 1,
                    None => gaps.unset += 1,
                }
            }
            EscapeState::Dismissed => dismissed += 1,
        }
        if escape.source == EscapeSource::Revert {
            reverted += 1;
        }
    }
    let state_count = |names: &[&str]| -> u32 {
        names
            .iter()
            .map(|name| data.check_states.get(*name).copied().unwrap_or(0))
            .sum()
    };
    let mut engine_rows: Vec<wire::EscapeReportRow> = engines
        .iter()
        .map(|(key, group)| counted_row(key, *group, min_merges))
        .collect();
    engine_rows.extend(
        models
            .iter()
            .map(|((engine, model), group)| escapes_only_row(engine, Some(model), *group)),
    );
    wire::EscapeReport {
        project: project.to_owned(),
        days,
        as_of: now,
        min_merges,
        merges: u32::try_from(data.merges.len()).unwrap_or(u32::MAX),
        possible,
        confirmed,
        dismissed,
        reverted,
        gaps,
        checks: wire::EscapeReportChecks {
            added: state_count(&["merged"]),
            being_written: state_count(&["proposed", "writing", "proven"]),
            failed: state_count(&["failed"]),
        },
        weeks: weeks.into_values().collect(),
        by_engine: list(engine_rows, cap),
        by_area: list(
            areas
                .iter()
                .map(|(key, group)| counted_row(key, *group, min_merges))
                .collect(),
            cap,
        ),
        by_lane: list(
            lanes
                .iter()
                .map(|(key, group)| escapes_only_row(key, None, *group))
                .collect(),
            cap,
        ),
    }
}

impl Core {
    /// The report for `days` (30, 60 or 90; anything else is refused). A read: no GET writes, and an unknown project is refused rather
    /// than served as nothing.
    pub fn crew_escape_report(&self, project: &str, days: u32) -> Result<wire::EscapeReport> {
        self.crew_escape_report_at(project, days, unix_now())
    }

    /// The report as of `now`: the clock is a parameter so a test pins it instead of racing the wall clock.
    pub(crate) fn crew_escape_report_at(
        &self,
        project: &str,
        days: u32,
        now: i64,
    ) -> Result<wire::EscapeReport> {
        self.crew_escape_report_capped(project, days, ESCAPE_REPORT_ROWS_MAX, now)
    }

    /// The same read with the row cap a test can reach.
    pub(crate) fn crew_escape_report_capped(
        &self,
        project: &str,
        days: u32,
        cap: usize,
        now: i64,
    ) -> Result<wire::EscapeReport> {
        self.crew_preview_only()?;
        valid_id(project)?;
        if !matches!(days, 30 | 60 | 90) {
            return Err(CoreError::Invalid("days must be 30, 60 or 90".into()));
        }
        self.store.project(project)?;
        let thresholds = escape_thresholds(&self.store)?;
        let data = self
            .store
            .crew_escape_report_data(project, now - i64::from(days) * DAY, now)?;
        Ok(build_report(
            project,
            days,
            now,
            thresholds.min_merges,
            &data,
            cap,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::EscapeRecord;
    use orbyn_contracts::EscapeActor;

    /// A Friday, 08:00 UTC.
    const NOW: i64 = 1_800_000_000;

    fn merge(engine: &str, areas: &[&str], at: i64) -> EscapeReportMerge {
        EscapeReportMerge {
            engine: engine.to_owned(),
            areas: areas.iter().map(|a| (*a).to_owned()).collect(),
            merged_unix: at,
        }
    }

    fn escape(engine: &str, state: EscapeState, at: i64) -> EscapeRecord {
        EscapeRecord {
            id: format!("esc_{engine}_{at}_{state:?}"),
            project_id: "p".into(),
            merge_task_id: format!("t_{at}"),
            merged_unix: at,
            source: EscapeSource::PersonMarked,
            state,
            gap: None,
            gap_by: None::<EscapeActor>,
            engine: engine.to_owned(),
            model: None,
            areas: vec!["web/auth".into()],
            lane: None,
            reason: None,
            found_unix: at,
            decided_unix: None,
            decided_by: None,
        }
    }

    fn data(merges: Vec<EscapeReportMerge>, escapes: Vec<EscapeRecord>) -> EscapeReportData {
        EscapeReportData {
            merges,
            escapes,
            check_states: BTreeMap::new(),
        }
    }

    fn row<'a>(list: &'a wire::EscapeReportList, key: &str) -> &'a wire::EscapeReportRow {
        list.rows
            .iter()
            .find(|r| r.key == key && r.model.is_none())
            .unwrap_or_else(|| panic!("no {key} row: {:?}", list.rows))
    }

    #[test]
    fn weeks_start_on_a_utc_monday_and_every_week_of_the_window_is_present() {
        assert_eq!(week_start(NOW) % WEEK, 4 * DAY, "epoch day 0 is a Thursday");
        assert_eq!(
            week_start(NOW),
            1_799_625_600,
            "Monday 11 Jan 2027, 00:00 UTC"
        );
        let in_this_week = NOW - 3_600;
        let two_weeks_ago = NOW - 14 * DAY;
        let report = build_report(
            "p",
            30,
            NOW,
            10,
            &data(
                vec![
                    merge("alpha", &[], in_this_week),
                    merge("alpha", &[], two_weeks_ago),
                ],
                vec![
                    escape("alpha", EscapeState::Confirmed, in_this_week),
                    escape("alpha", EscapeState::Possible, in_this_week),
                    escape("alpha", EscapeState::Dismissed, two_weeks_ago),
                ],
            ),
            16,
        );
        let starts: Vec<i64> = report.weeks.iter().map(|w| w.week_start).collect();
        assert!(starts.windows(2).all(|p| p[1] - p[0] == WEEK), "{starts:?}");
        assert!(starts.iter().all(|s| s % WEEK == 4 * DAY));
        assert_eq!(*starts.last().unwrap(), week_start(NOW));
        assert_eq!(starts[0], week_start(NOW - 30 * DAY));
        assert_eq!(starts.len(), 5, "a 30 day window touches five Mondays");
        let last = report.weeks.last().unwrap();
        assert_eq!(
            (last.merges, last.possible, last.confirmed),
            (1, 1, 1),
            "a dismissed escape is in no weekly column"
        );
        let mid = report
            .weeks
            .iter()
            .find(|w| w.week_start == week_start(two_weeks_ago))
            .unwrap();
        assert_eq!((mid.merges, mid.possible, mid.confirmed), (1, 0, 0));
        assert_eq!(
            report.weeks[0].merges + report.weeks[1].merges,
            0,
            "empty weeks are zeros"
        );
    }

    #[test]
    fn a_rate_needs_the_sample_and_counts_confirmed_only() {
        let merges = |n: usize| {
            (0..n)
                .map(|_| merge("alpha", &["web/auth"], NOW - DAY))
                .collect()
        };
        let escapes = vec![
            escape("alpha", EscapeState::Confirmed, NOW - DAY),
            escape("alpha", EscapeState::Possible, NOW - DAY),
            escape("alpha", EscapeState::Dismissed, NOW - DAY),
        ];
        let nine = build_report("p", 60, NOW, 10, &data(merges(9), escapes.clone()), 16);
        let engine = row(&nine.by_engine, "alpha");
        assert_eq!(
            (engine.merges, engine.rate, engine.low_sample),
            (Some(9), None, true)
        );
        assert_eq!(
            (engine.possible, engine.confirmed, engine.dismissed),
            (1, 1, 1)
        );
        let ten = build_report("p", 60, NOW, 10, &data(merges(10), escapes), 16);
        let engine = row(&ten.by_engine, "alpha");
        assert_eq!(
            (engine.merges, engine.rate, engine.low_sample),
            (Some(10), Some(0.1), false),
            "one confirmed in ten; possible and dismissed are not in the rate"
        );
        let area = row(&ten.by_area, "web/auth");
        assert_eq!((area.merges, area.rate), (Some(10), Some(0.1)));
    }

    #[test]
    fn models_and_lanes_have_escape_counts_only_and_a_missing_lane_is_unknown() {
        let mut modelled = escape("alpha", EscapeState::Confirmed, NOW - DAY);
        modelled.model = Some("m1".into());
        modelled.lane = Some("security".into());
        let plain = escape("alpha", EscapeState::Possible, NOW - 2 * DAY);
        let report = build_report(
            "p",
            60,
            NOW,
            1,
            &data(
                (0..4)
                    .map(|_| merge("alpha", &["web/auth"], NOW - DAY))
                    .collect(),
                vec![modelled, plain],
            ),
            16,
        );
        let rows = &report.by_engine.rows;
        assert_eq!(
            rows.len(),
            2,
            "the engine row and one (engine, model) row: {rows:?}"
        );
        assert_eq!(
            (
                rows[0].key.as_str(),
                rows[0].model.as_deref(),
                rows[0].merges
            ),
            ("alpha", None, Some(4))
        );
        let by_model = &rows[1];
        assert_eq!(
            (
                by_model.key.as_str(),
                by_model.model.as_deref(),
                by_model.merges,
                by_model.rate,
                by_model.low_sample
            ),
            ("alpha", Some("m1"), None, None, true)
        );
        assert_eq!((by_model.confirmed, by_model.possible), (1, 0));
        let lanes = &report.by_lane.rows;
        assert_eq!(lanes.len(), 2);
        assert!(
            lanes
                .iter()
                .all(|l| l.merges.is_none() && l.rate.is_none() && l.low_sample)
        );
        assert_eq!(row(&report.by_lane, "security").confirmed, 1);
        assert_eq!(row(&report.by_lane, "unknown").possible, 1);
    }

    #[test]
    fn lists_are_busiest_first_and_a_cut_list_says_so() {
        let merges = [("a", 1), ("b", 3), ("c", 3), ("d", 2)]
            .iter()
            .flat_map(|(engine, n)| (0..*n).map(move |_| merge(engine, &[], NOW - DAY)))
            .collect();
        let report = build_report(
            "p",
            60,
            NOW,
            1,
            &data(merges, vec![escape("c", EscapeState::Possible, NOW - DAY)]),
            3,
        );
        let keys: Vec<&str> = report
            .by_engine
            .rows
            .iter()
            .map(|r| r.key.as_str())
            .collect();
        assert_eq!(
            keys,
            ["c", "b", "d"],
            "merges, then escapes, then key; the least busy is cut"
        );
        assert!(report.by_engine.truncated);
        assert!(!report.by_lane.truncated);
        assert_eq!(
            report.merges, 9,
            "the total counts every engine, cut or not"
        );
    }

    #[test]
    fn gaps_reverts_and_checks_are_counted_apart() {
        let mut reverted = escape("alpha", EscapeState::Possible, NOW - DAY);
        reverted.source = EscapeSource::Revert;
        let mut test_gap = escape("alpha", EscapeState::Confirmed, NOW - 2 * DAY);
        test_gap.gap = Some(EscapeGap::TestGap);
        let mut tooling = escape("alpha", EscapeState::Confirmed, NOW - 3 * DAY);
        tooling.gap = Some(EscapeGap::ToolingGap);
        let unset = escape("alpha", EscapeState::Confirmed, NOW - 4 * DAY);
        let mut dismissed = escape("alpha", EscapeState::Dismissed, NOW - 5 * DAY);
        dismissed.gap = Some(EscapeGap::TestGap);
        let mut input = data(vec![], vec![reverted, test_gap, tooling, unset, dismissed]);
        input.check_states = [
            ("merged", 2),
            ("proposed", 1),
            ("writing", 1),
            ("proven", 1),
            ("failed", 3),
            ("withdrawn", 4),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect();
        let report = build_report("p", 60, NOW, 10, &input, 16);
        assert_eq!(
            (
                report.possible,
                report.confirmed,
                report.dismissed,
                report.reverted
            ),
            (1, 3, 1, 1)
        );
        assert_eq!(
            (
                report.gaps.test_gap,
                report.gaps.tooling_gap,
                report.gaps.unset
            ),
            (1, 1, 1),
            "gaps count confirmed escapes only"
        );
        assert_eq!(
            (
                report.checks.added,
                report.checks.being_written,
                report.checks.failed
            ),
            (2, 3, 3),
            "a withdrawn check is in none of them"
        );
    }
}
