use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts as wire;
use orbyn_contracts::{GateDecision, GateStage};
use serde_json::Value;

use super::{ROWS_MAX, cap, permille, rate_wire, to_u32, valid_id};
use crate::app::Core;
use crate::crew::autopilot::merge::risk::{HIGH_REVERT_PERMILLE, MIN_SAMPLE, Rate, WINDOW_DAYS};
use crate::crew::redact;
use crate::error::Result;
use crate::store::MergeRecord;

#[derive(Clone, Copy, Default)]
struct RateAcc {
    merges: u32,
    reverts: u32,
    reworked: u32,
}

impl RateAcc {
    fn bump(&mut self, reverted: u32, reworked: u32) {
        self.merges += 1;
        self.reverts += reverted;
        self.reworked += reworked;
    }

    fn row(self, name: &str) -> wire::AutopilotRateRow {
        wire::AutopilotRateRow {
            name: redact(name),
            rate: rate_wire(Rate {
                merges: self.merges,
                reverts: self.reverts,
            }),
            reworked: self.reworked,
            rework_permille: permille(self.reworked, self.merges),
        }
    }
}

#[derive(Clone, Default)]
struct ReviewerPrecisionAcc {
    lane: String,
    engine: String,
    confirmed: u32,
    unconfirmed: u32,
}

#[derive(Clone, Default)]
struct SideAcc {
    merges: u32,
    reverts: u32,
    reworked: u32,
    cycles: Vec<i64>,
    tokens: Vec<u64>,
}

impl SideAcc {
    fn push(&mut self, reverted: bool, reworked: bool, cycle: Option<i64>, tokens: Option<u64>) {
        self.merges += 1;
        self.reverts += u32::from(reverted);
        self.reworked += u32::from(reworked);
        if let Some(c) = cycle.filter(|c| *c >= 0) {
            self.cycles.push(c);
        }
        if let Some(t) = tokens {
            self.tokens.push(t);
        }
    }

    fn summary(&self) -> wire::AutopilotSideSummary {
        let median_cycle_secs = if self.cycles.is_empty() {
            None
        } else {
            let mut sorted = self.cycles.clone();
            sorted.sort_unstable();
            let mid = sorted.len() / 2;
            Some(if sorted.len().is_multiple_of(2) {
                let (a, b) = (sorted[mid - 1], sorted[mid]);
                a + (b - a) / 2
            } else {
                sorted[mid]
            })
        };
        let median_tokens = if self.tokens.is_empty() {
            None
        } else {
            let mut sorted = self.tokens.clone();
            sorted.sort_unstable();
            let mid = sorted.len() / 2;
            Some(if sorted.len().is_multiple_of(2) {
                let (a, b) = (sorted[mid - 1], sorted[mid]);
                a + (b - a) / 2
            } else {
                sorted[mid]
            })
        };
        wire::AutopilotSideSummary {
            merges: self.merges,
            reverts: self.reverts,
            reworked: self.reworked,
            median_cycle_secs,
            median_tokens,
            counts: self.merges >= MIN_SAMPLE,
        }
    }
}

fn merge_tokens(proof: &Value) -> Option<u64> {
    let cost = proof.get("cost")?.as_object()?;
    let tokens_in = cost.get("tokens_in").and_then(Value::as_u64);
    let tokens_out = cost.get("tokens_out").and_then(Value::as_u64);
    if tokens_in.is_some() || tokens_out.is_some() {
        Some(
            tokens_in
                .unwrap_or(0)
                .saturating_add(tokens_out.unwrap_or(0)),
        )
    } else {
        None
    }
}

fn compact_tokens(tokens: u64) -> String {
    if tokens >= 1_000_000 {
        let tenths = tokens / 100_000;
        format!("{}.{}M tokens", tenths / 10, tenths % 10)
    } else if tokens >= 1_000 {
        format!("{}k tokens", tokens / 1_000)
    } else {
        format!("{tokens} tokens")
    }
}

fn comparison_summary(
    crew: &wire::AutopilotSideSummary,
    solo: &wire::AutopilotSideSummary,
) -> String {
    if solo.merges < MIN_SAMPLE {
        return "Not enough solo runs to say".to_owned();
    }
    if crew.merges < MIN_SAMPLE {
        return "Not enough crew merges to say".to_owned();
    }
    let crew_rev = permille(crew.reverts, crew.merges);
    let solo_rev = permille(solo.reverts, solo.merges);
    let mut parts = vec![if crew_rev < solo_rev {
        "fewer reverts".to_owned()
    } else if crew_rev > solo_rev {
        "more reverts".to_owned()
    } else {
        "same revert rate".to_owned()
    }];
    let crew_rew = permille(crew.reworked, crew.merges);
    let solo_rew = permille(solo.reworked, solo.merges);
    if crew_rew < solo_rew {
        parts.push("less rework".to_owned());
    } else if crew_rew > solo_rew {
        parts.push("more rework".to_owned());
    }
    if let (Some(c), Some(s)) = (crew.median_cycle_secs, solo.median_cycle_secs) {
        let diff_min = (s - c) / 60;
        if diff_min > 0 {
            parts.push(format!("{diff_min} min faster"));
        } else if diff_min < 0 {
            parts.push(format!("{} min slower", -diff_min));
        }
    }
    if let (Some(c), Some(s)) = (crew.median_tokens, solo.median_tokens) {
        if c > s {
            parts.push(format!("{} more", compact_tokens(c - s)));
        } else if s > c {
            parts.push(format!("{} less", compact_tokens(s - c)));
        }
    }
    format!("Crew: {}", parts.join(", "))
}

impl Core {
    /// Revert and rework rates by area and engine over the window the risk score reads, the reviewer numbers (slice 4g)
    /// and per-finding precision, and the crew-versus-solo baseline from recorded local non-crew merges (issue #2744).
    /// With `project` only that repository's merges are counted; with none, every repository on this device is.
    /// With `project` only that repository's merges are counted; with none, every repository on this device is.
    pub fn autopilot_trust(&self, now: i64, project: Option<&str>) -> Result<wire::AutopilotTrust> {
        self.crew_preview_only()?;
        let merges = match project {
            Some(id) => {
                valid_id(id)?;
                self.store.project(id)?;
                self.store.crew_merges_of_project(id)?
            }
            None => self.store.crew_all_merges()?,
        };
        let since = now - WINDOW_DAYS * 86_400;
        let window_merges: Vec<&MergeRecord> =
            merges.iter().filter(|m| m.merged_unix >= since).collect();
        let reworked_escapes = self
            .store
            .crew_reworked_escape_tasks_since(project, since)?;
        let task_ids: Vec<String> = window_merges.iter().map(|m| m.task_id.clone()).collect();
        let created_at = self.store.crew_task_created_at(&task_ids)?;

        let mut total = RateAcc::default();
        let mut areas: BTreeMap<String, RateAcc> = BTreeMap::new();
        let mut engines: BTreeMap<String, RateAcc> = BTreeMap::new();
        let mut reviewers: BTreeMap<String, RateAcc> = BTreeMap::new();
        let mut precision: BTreeMap<(String, String), ReviewerPrecisionAcc> = BTreeMap::new();
        let mut crew_all = SideAcc::default();
        let mut crew_by_area: BTreeMap<String, SideAcc> = BTreeMap::new();
        let mut any_empty_area = false;

        for merge in window_merges {
            let is_reverted = merge.review_state == "reverted";
            let is_reworked = merge.review_state == "commented"
                || merge
                    .comment
                    .as_deref()
                    .is_some_and(|c| !c.trim().is_empty())
                || reworked_escapes.contains(&merge.task_id);
            let reverted = u32::from(is_reverted);
            let reworked = u32::from(is_reworked);

            total.bump(reverted, reworked);
            for area in &merge.areas {
                areas
                    .entry(area.clone())
                    .or_default()
                    .bump(reverted, reworked);
            }
            engines
                .entry(merge.engine.clone())
                .or_default()
                .bump(reverted, reworked);

            let cycle = created_at
                .get(&merge.task_id)
                .and_then(|at| crate::util::parse_time(at))
                .map(|c| merge.merged_unix - c)
                .filter(|s| *s >= 0);
            let tokens = merge_tokens(&merge.proof);
            crew_all.push(is_reverted, is_reworked, cycle, tokens);
            if merge.areas.is_empty() {
                any_empty_area = true;
            }
            for area in &merge.areas {
                crew_by_area.entry(area.clone()).or_default().push(
                    is_reverted,
                    is_reworked,
                    cycle,
                    tokens,
                );
            }

            // A reviewer is the engine of a review lane, as `record_merge` wrote the proof. A lane that checks one finding is not
            // review work, and an engine on two lanes of one merge is one reviewer of that merge, counted once.
            let mut read: Vec<&str> = Vec::new();
            let mut proof_engines: BTreeMap<String, String> = BTreeMap::new();
            for lane in merge.proof["reviewers"].as_array().into_iter().flatten() {
                if lane["role"].as_str() != Some("review") {
                    continue;
                }
                let Some(engine) = lane["engine"].as_str().filter(|e| !e.is_empty()) else {
                    continue;
                };
                if let Some(lane_name) = lane["lane"].as_str().filter(|l| !l.is_empty()) {
                    proof_engines
                        .entry(lane_name.to_owned())
                        .or_insert_with(|| engine.to_owned());
                }
                if read.contains(&engine) {
                    continue;
                }
                read.push(engine);
                reviewers
                    .entry(engine.to_owned())
                    .or_default()
                    .bump(reverted, reworked);
            }

            let findings = self.store.crew_findings_of(&merge.task_id)?;
            if findings.is_empty() {
                continue;
            }
            let gates = self.store.crew_gates(&merge.task_id)?;
            let mut finding_decisions: BTreeMap<String, GateDecision> = BTreeMap::new();
            for gate in gates {
                if gate.stage == GateStage::FindingCheck {
                    finding_decisions.insert(gate.subject.as_str().to_owned(), gate.decision);
                }
            }
            if finding_decisions.is_empty() {
                continue;
            }
            let reviews = self.store.crew_reviews_of(&merge.task_id)?;
            let mut second_runs: BTreeSet<String> = BTreeSet::new();
            let mut review_run_meta: BTreeMap<String, (String, String)> = BTreeMap::new();
            for review in reviews {
                if review.role == "finding_check" {
                    second_runs.insert(review.task_id);
                    continue;
                }
                let engine = self
                    .store
                    .crew_route_decisions(&review.task_id)
                    .ok()
                    .and_then(|d| d.last().map(|r| r.engine.as_str().to_owned()))
                    .or_else(|| proof_engines.get(&review.lane).cloned())
                    .unwrap_or_else(|| "unknown".to_owned());
                review_run_meta.insert(review.task_id, (review.lane, engine));
            }
            for stored in findings {
                if second_runs.contains(&stored.task_id) {
                    continue;
                }
                let Some(decision) = finding_decisions.get(stored.finding.id.as_str()) else {
                    continue;
                };
                let confirmed = match *decision {
                    GateDecision::Confirmed => true,
                    GateDecision::Unconfirmed => false,
                    GateDecision::Pass | GateDecision::Fail => continue,
                };
                let (lane, engine) = review_run_meta
                    .get(&stored.task_id)
                    .cloned()
                    .unwrap_or_else(|| {
                        let eng = proof_engines
                            .get(&stored.lane)
                            .cloned()
                            .unwrap_or_else(|| "unknown".to_owned());
                        (stored.lane.clone(), eng)
                    });
                let acc = precision
                    .entry((lane.clone(), engine.clone()))
                    .or_insert_with(|| ReviewerPrecisionAcc {
                        lane,
                        engine,
                        confirmed: 0,
                        unconfirmed: 0,
                    });
                if confirmed {
                    acc.confirmed += 1;
                } else {
                    acc.unconfirmed += 1;
                }
            }
        }

        let rows = |map: BTreeMap<String, RateAcc>| {
            let mut rows: Vec<wire::AutopilotRateRow> =
                map.into_iter().map(|(name, acc)| acc.row(&name)).collect();
            rows.sort_by(|a, b| b.rate.merges.cmp(&a.rate.merges).then(a.name.cmp(&b.name)));
            cap(rows, ROWS_MAX)
        };
        let (areas, more_areas) = rows(areas);
        let (engines, more_engines) = rows(engines);
        let (reviewers, more_reviewers) = rows(reviewers);

        let mut precision_rows: Vec<wire::AutopilotReviewerPrecision> = precision
            .into_values()
            .map(|acc| {
                let findings = acc.confirmed + acc.unconfirmed;
                let lane = redact(&acc.lane);
                let engine = redact(&acc.engine);
                wire::AutopilotReviewerPrecision {
                    name: format!("{lane} · {engine}"),
                    lane,
                    engine,
                    findings,
                    confirmed: acc.confirmed,
                    unconfirmed: acc.unconfirmed,
                    precision_permille: permille(acc.confirmed, findings),
                    counts: findings >= MIN_SAMPLE,
                }
            })
            .collect();
        precision_rows.sort_by(|a, b| b.findings.cmp(&a.findings).then(a.name.cmp(&b.name)));
        let (reviewer_precision, more_precision) = cap(precision_rows, ROWS_MAX);

        let solo_merges = match project {
            Some(id) => self.store.solo_merges_of_project_since(id, since)?,
            None => self.store.solo_merges_since(since)?,
        };
        let mut solo_all = SideAcc::default();
        let mut solo_by_area: BTreeMap<String, SideAcc> = BTreeMap::new();
        for solo in &solo_merges {
            solo_all.push(
                solo.reverted,
                solo.reworked,
                solo.duration_secs,
                solo.tokens,
            );
            if solo.areas.is_empty() {
                any_empty_area = true;
            }
            for area in &solo.areas {
                solo_by_area.entry(area.clone()).or_default().push(
                    solo.reverted,
                    solo.reworked,
                    solo.duration_secs,
                    solo.tokens,
                );
            }
        }
        let recorded_merges = to_u32(solo_merges.len());
        let solo_ready = recorded_merges >= MIN_SAMPLE;
        let mut more_solo = false;
        let solo_rows = if solo_ready {
            let all_areas: BTreeSet<String> = crew_by_area
                .keys()
                .chain(solo_by_area.keys())
                .cloned()
                .collect();
            let mut area_rows: Vec<wire::AutopilotCrewVsSoloRow> = all_areas
                .into_iter()
                .map(|area| {
                    let crew_summary = crew_by_area
                        .get(&area)
                        .map(SideAcc::summary)
                        .unwrap_or_else(|| SideAcc::default().summary());
                    let solo_summary = solo_by_area
                        .get(&area)
                        .map(SideAcc::summary)
                        .unwrap_or_else(|| SideAcc::default().summary());
                    let summary = comparison_summary(&crew_summary, &solo_summary);
                    wire::AutopilotCrewVsSoloRow {
                        task_class: redact(&area),
                        crew: crew_summary,
                        solo: solo_summary,
                        summary,
                    }
                })
                .collect();
            area_rows.sort_by(|a, b| {
                b.crew
                    .merges
                    .saturating_add(b.solo.merges)
                    .cmp(&a.crew.merges.saturating_add(a.solo.merges))
                    .then(a.task_class.cmp(&b.task_class))
            });
            if area_rows.is_empty() || area_rows.len() > 1 || any_empty_area {
                let crew_summary = crew_all.summary();
                let solo_summary = solo_all.summary();
                let summary = comparison_summary(&crew_summary, &solo_summary);
                let mut combined = Vec::with_capacity(area_rows.len() + 1);
                combined.push(wire::AutopilotCrewVsSoloRow {
                    task_class: "All changes".to_owned(),
                    crew: crew_summary,
                    solo: solo_summary,
                    summary,
                });
                combined.extend(area_rows);
                area_rows = combined;
            }
            let (capped, over) = cap(area_rows, ROWS_MAX);
            more_solo = over;
            capped
        } else {
            Vec::new()
        };

        let solo_baseline = Some(wire::AutopilotSoloBaseline {
            recorded_merges,
            min_sample: MIN_SAMPLE,
            ready: solo_ready,
            solo_total: solo_all.summary(),
            rows: solo_rows,
        });

        Ok(wire::AutopilotTrust {
            window_days: u32::try_from(WINDOW_DAYS).unwrap_or(60),
            min_sample: MIN_SAMPLE,
            high_revert_permille: HIGH_REVERT_PERMILLE,
            total: rate_wire(Rate {
                merges: total.merges,
                reverts: total.reverts,
            }),
            areas,
            engines,
            reviewers,
            reviewer_precision,
            solo_baseline,
            autonomy_by_area: true,
            truncated: more_areas || more_engines || more_reviewers || more_precision || more_solo,
        })
    }
}
