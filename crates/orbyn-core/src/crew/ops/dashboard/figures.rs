use std::collections::BTreeMap;

use orbyn_contracts as wire;

use super::{
    Caps, EngineTotal, MIN_MEDIAN_SAMPLE, MIN_RATE_SAMPLE, Merge, WEEK_SECS, WEEKS_MAX,
    WindowFacts, capped, local_week_start, median, p90, shown,
};
use crate::crew::key_needles;
use crate::redaction::Redactor;
use crate::store::MergeRecord;
use crate::util::parse_time;

/// One merge with the window's records beside it. Free text is scrubbed with the task's own key
/// needles and the person's Settings › Secrets patterns, so no title, model, engine or area can
/// show either.
pub(super) fn merge_facts(record: MergeRecord, facts: &WindowFacts, person: &Redactor) -> Merge {
    let task_id = record.task_id.as_str();
    let needles = facts.keys.get(task_id).map(key_needles).unwrap_or_default();
    let brief = facts.briefs.get(task_id);
    let title = brief.map_or_else(String::new, |brief| shown(&brief.outcome, &needles, person));
    let model = brief
        .and_then(|brief| brief.engine.as_ref())
        .and_then(|engine| engine.model.as_ref())
        .map(|model| shown(model.as_str(), &needles, person));
    let created_unix = facts.created.get(task_id).and_then(|at| parse_time(at));
    let events = facts.events.get(task_id).cloned().unwrap_or_default();
    let answered = facts.answered.contains(task_id);
    let engine = shown(&record.engine, &needles, person);
    let areas = record
        .areas
        .iter()
        .map(|area| shown(area, &needles, person))
        .collect();
    Merge {
        record,
        title,
        model,
        engine,
        areas,
        created_unix,
        events,
        answered,
    }
}

/// Sums a window into the answer. Kept apart from the store so the arithmetic is the same for
/// every caller and can be read on its own.
pub(super) fn figures(
    project: &str,
    days: u32,
    now: i64,
    offset_minutes: i32,
    merges: Vec<Merge>,
    caps: Caps,
) -> wire::CrewDashboard {
    let mut unaided = 0u32;
    let mut reverted = 0u32;
    let mut reverted_auto = 0u32;
    let mut cycles: Vec<i64> = Vec::new();
    let mut weeks: BTreeMap<i64, wire::CrewDashboardWeek> = BTreeMap::new();
    let mut engines: BTreeMap<String, EngineTotal> = BTreeMap::new();
    let mut areas: BTreeMap<String, wire::CrewDashboardArea> = BTreeMap::new();
    let mut reverts: Vec<wire::CrewDashboardRevert> = Vec::new();
    let mut recent: Vec<wire::CrewDashboardRecent> = Vec::new();

    for merge in &merges {
        let was_unaided = merge.unaided();
        let was_reverted = merge.record.review_state == "reverted";
        let by_auto = was_reverted && merge.reverted_by_auto();
        unaided += u32::from(was_unaided);
        reverted += u32::from(was_reverted);
        reverted_auto += u32::from(by_auto);
        cycles.extend(merge.cycle_secs());

        let start = local_week_start(merge.record.merged_unix, offset_minutes);
        let week = weeks.entry(start).or_insert(wire::CrewDashboardWeek {
            start,
            merges: 0,
            unaided: 0,
            reverted: 0,
        });
        week.merges += 1;
        week.unaided += u32::from(was_unaided);
        week.reverted += u32::from(was_reverted);

        let engine = engines
            .entry(merge.engine.clone())
            .or_insert_with(|| EngineTotal {
                model: None,
                row: wire::CrewDashboardEngine {
                    name: merge.engine.clone(),
                    model: None,
                    merges: 0,
                    unaided: 0,
                    reverted: 0,
                    cost: None,
                },
                amount: 0,
                unit: None,
                mixed: false,
            });
        engine.row.merges += 1;
        engine.row.unaided += u32::from(was_unaided);
        engine.row.reverted += u32::from(was_reverted);
        // The model of the engine's newest merge in the window names the row.
        if merge.model.is_some() {
            engine.model = merge.model.clone();
        }
        if let Some((unit, amount)) = merge.cost() {
            if engine.unit.as_ref().is_some_and(|seen| seen != &unit) {
                engine.mixed = true;
            } else {
                engine.amount = engine.amount.saturating_add(amount);
                engine.unit = Some(unit);
            }
        }

        for area in &merge.areas {
            let row = areas
                .entry(area.clone())
                .or_insert_with(|| wire::CrewDashboardArea {
                    name: area.clone(),
                    merges: 0,
                    unaided: 0,
                    reverted: 0,
                });
            row.merges += 1;
            row.unaided += u32::from(was_unaided);
            row.reverted += u32::from(was_reverted);
        }

        if was_reverted {
            reverts.push(wire::CrewDashboardRevert {
                title: merge.title.clone(),
                at: merge.reverted_at(),
                by: if by_auto {
                    wire::CrewRevertBy::Auto
                } else {
                    wire::CrewRevertBy::Person
                },
                certain: merge.revert_certain(),
            });
        }
        recent.push(wire::CrewDashboardRecent {
            title: merge.title.clone(),
            engine: merge.engine.clone(),
            at: merge.record.merged_unix,
            needed: merge.needed(),
            checks: merge.checks(),
        });
    }

    reverts.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| b.title.cmp(&a.title)));
    recent.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| b.title.cmp(&a.title)));
    let mut engine_rows: Vec<wire::CrewDashboardEngine> = engines
        .into_values()
        .map(|total| {
            let mut row = total.row;
            row.model = total.model;
            row.cost = if total.mixed {
                None
            } else {
                total.unit.map(|unit| wire::CrewDashboardCost {
                    unit,
                    amount: total.amount,
                })
            };
            row
        })
        .collect();
    engine_rows.sort_by(|a, b| b.merges.cmp(&a.merges).then_with(|| a.name.cmp(&b.name)));
    let mut area_rows: Vec<wire::CrewDashboardArea> = areas.into_values().collect();
    area_rows.sort_by(|a, b| b.merges.cmp(&a.merges).then_with(|| a.name.cmp(&b.name)));

    let (engine_rows, more_engines) = capped(engine_rows, caps.engines);
    let (area_rows, more_areas) = capped(area_rows, caps.areas);
    let (reverts, more_reverts) = capped(reverts, caps.reverts);
    let (recent, more_recent) = capped(recent, caps.recent);

    wire::CrewDashboard {
        project: project.to_owned(),
        days,
        as_of: now,
        min_rate_sample: MIN_RATE_SAMPLE,
        min_median_sample: MIN_MEDIAN_SAMPLE,
        merges: u32::try_from(merges.len()).unwrap_or(u32::MAX),
        unaided,
        reverted,
        reverted_auto,
        reverted_by_person: reverted.saturating_sub(reverted_auto),
        cycle: cycle_row(cycles),
        weeks: week_rows(weeks, now, offset_minutes),
        engines: engine_rows,
        areas: area_rows,
        reverts,
        recent,
        // Filled by `crew_dashboard_with` from the live reads; a window never fills it.
        live: wire::CrewDashboardLive {
            needs_you: Vec::new(),
            working: Vec::new(),
            idle: false,
            truncated: false,
        },
        truncated: more_engines || more_areas || more_reverts || more_recent,
    }
}

/// The window's weeks, oldest first: one row for every week from the first week with a merge to
/// the week of `now`, so a quiet week is a zero bar and never a missing one. At most
/// [`WEEKS_MAX`], newest kept.
///
/// No merges at all means no weeks: an empty window is empty, not one zero bar.
pub(super) fn week_rows(
    mut weeks: BTreeMap<i64, wire::CrewDashboardWeek>,
    now: i64,
    offset_minutes: i32,
) -> Vec<wire::CrewDashboardWeek> {
    let Some(first) = weeks.keys().next().copied() else {
        return Vec::new();
    };
    // A merge stamped after `now` is still counted in `merges`, so its week is the last bar: the
    // weeks always add up to the merges figure, even when the record's clock ran ahead.
    let last_merge = weeks.keys().next_back().copied().unwrap_or(first);
    let last = local_week_start(now, offset_minutes).max(last_merge);
    let mut rows = Vec::new();
    let mut start = first;
    while start <= last {
        rows.push(weeks.remove(&start).unwrap_or(wire::CrewDashboardWeek {
            start,
            merges: 0,
            unaided: 0,
            reverted: 0,
        }));
        start += WEEK_SECS;
    }
    if rows.len() > WEEKS_MAX {
        rows.drain(..rows.len() - WEEKS_MAX);
    }
    rows
}

/// How long the merges took, or nothing at all when no merge measured it.
pub(super) fn cycle_row(mut cycles: Vec<i64>) -> Option<wire::CrewDashboardCycle> {
    if cycles.is_empty() {
        return None;
    }
    cycles.sort_unstable();
    Some(wire::CrewDashboardCycle {
        median_s: Some(median(&cycles)),
        p90_s: Some(p90(&cycles)),
        fastest_s: cycles.first().copied(),
        slowest_s: cycles.last().copied(),
    })
}
