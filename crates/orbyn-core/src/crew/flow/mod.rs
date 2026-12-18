//! Crew Flow (Preview): the read side of the Flow screens. It lists a crew's work tasks with the ten cells of each
//! task's line, and zooms into one task's lanes, findings, gates and rounds. Nothing here writes: every function reads
//! through the store's read connection, starts no process and takes no lock beyond it, but for the two reads that need the
//! task's own checkout read-only through git (`artifacts`, and a lane's change). It approves, merges and reverts
//! nothing; the person's answers are `autopilot`'s.
//!
//! One reviewer lane can also be read on its own: the row the zoom shows, what it was given (the work's purpose, the
//! commit it read, the checks its brief named and the change it read), the repository rule that asked for it, and the
//! findings it filed, with the reviewer's own evidence. The rule and the change are not stored: they are read from the
//! checkout at the commit the work started from and the commit the lane read, read-only, and never as a patch.
//! What every view but the Run page never returns: the answer key, or any part of a check (command, output, what it
//! proves), a repro, a thread id (except `FlowLaneDetail`'s `worker_thread_id`, `worker_thread_title`, `lane_thread_id`, and
//! `lane_thread_title` for linking to `#/threads/{thread_id}` per #2893), a path on this machine, a bus message. A text is redacted, the key's text withheld and
//! the length cut ([`scrub`]). A gate's reason is read only once the task is final, so a running task shows no check text at
//! all (H1). One read here parts from that rule and says why: the Run page (`run_page`), which names a check's command and
//! what it proves only once the task is final, never a repro or a finding's comparison, and never a key of another task of
//! the crew that is still running; a command may carry a path (`docs/crew-run-page.md`).
//! A finding's evidence is the reviewer's own text and keeps a claim's boundaries, no more: it is redacted and capped, and
//! a key the crew holds is withheld from it, but a command shorter than the eight characters `withhold` matches and an
//! absolute path are not stripped from it (neither are they from a claim or a gate's reason).

mod artifacts;
mod board;
mod cells;
pub(super) mod facts;
mod gates;
pub(in crate::crew) use orbyn_crew::flow::helpers;
pub(crate) mod kernel;
#[cfg(test)]
mod kernel_tests;
pub(super) mod map;
mod messages;
mod review_controls;
mod run_page;
mod run_verify;
pub(in crate::crew) use orbyn_crew::flow::scrub;

use std::collections::BTreeMap;

use orbyn_contracts as wire;
use serde_json::Value;

use self::cells::{active_latest_rounds, cells, in_filter, is_security, round};
use self::facts::Facts;
use self::scrub::{Scrub, TEXT_MAX};
use super::lifecycle::is_final;
use super::needs_you::Scope;
use super::{Page, WORKER_STOPPED_TWICE, valid_id, wire_name};
use crate::app::Core;
use crate::error::{CoreError, Result};

/// The most work tasks one list call reads; the newest are kept.
pub const SCAN_MAX: u32 = 500;
/// The most lanes, findings and gates one task shows.
pub const LANES_MAX: usize = 64;
pub const FINDINGS_MAX: usize = 200;
pub const GATES_MAX: usize = 200;
const FILES_MAX: usize = 50;
const QUERY_MAX: usize = 80;
fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}

fn short(id: &str) -> String {
    id.chars().take(12).collect()
}

fn flow_route(r: &wire::RouteDecision, scrub: &Scrub) -> wire::FlowRoute {
    wire::FlowRoute {
        engine: r.engine.as_str().to_owned(),
        model: scrub.text(r.model.as_str(), 80),
        tier: wire_name(&r.tier),
        rejected: r
            .rejected
            .iter()
            .take(32)
            .map(|rej| wire::FlowRouteRejection {
                engine: rej.engine.as_str().to_owned(),
                why: rej.why,
                reason: scrub.text(rej.text.as_str(), TEXT_MAX),
            })
            .collect(),
    }
}

/// The typed word a stored stop detail names, for the Flow row and the board card. A word this code does not
/// know (which the column's CHECK refuses) shows no detail rather than guessing one.
fn stop_detail(word: Option<&str>) -> Option<wire::StopDetail> {
    match word {
        Some(WORKER_STOPPED_TWICE) => Some(wire::StopDetail::WorkerStoppedTwice),
        _ => None,
    }
}

fn flow_row(facts: &Facts, line: Vec<wire::FlowCell>, scrub: &Scrub) -> wire::FlowTaskRow {
    wire::FlowTaskRow {
        id: facts.task.id.clone(),
        name: facts
            .brief
            .as_ref()
            .map_or_else(String::new, |b| scrub.text(&b.outcome, 160)),
        kind: facts
            .brief
            .as_ref()
            .map_or_else(String::new, |b| wire_name(&b.kind)),
        engine: facts.route.as_ref().map(|r| r.engine.as_str().to_owned()),
        owner: facts
            .run
            .as_ref()
            .map_or_else(String::new, |r| scrub.text(&r.member, 60)),
        state: facts.task.state.clone(),
        stop_detail: stop_detail(facts.task.stop_detail.as_deref()),
        could_not_start: facts.could_not_start(),
        round: round(facts),
        resumed: facts.run.as_ref().is_some_and(|run| run.resume_count > 0),
        cells: line,
        created_at: facts.task.created_at.clone(),
        updated_at: facts.task.updated_at.clone(),
    }
}

impl Core {
    /// Crews that have work tasks, the most recently moved first.
    pub fn crew_flow_crews(&self, page: Page) -> Result<wire::FlowCrewList> {
        self.crew_preview_only()?;
        let (rows, total) = self.store.crew_totals_page(page.limit, page.offset)?;
        let seen = u64::from(page.offset) + rows.len() as u64;
        Ok(wire::FlowCrewList {
            crews: rows
                .into_iter()
                .map(|r| wire::FlowCrewRow {
                    label: short(&r.crew_id),
                    id: r.crew_id,
                    tasks: r.tasks,
                    finished: r.finished,
                    updated_at: r.updated_at,
                })
                .collect(),
            total,
            next_offset: (seen < u64::from(total)).then(|| u32::try_from(seen).unwrap_or(u32::MAX)),
        })
    }

    /// One crew's work tasks with their cells, needs-you first, then newest first. `filter` is `all`, `needs_you`,
    /// `reviewing`, `failed` or `passed`; `engine` and `q` narrow further.
    pub fn crew_flow_tasks(
        &self,
        crew: &str,
        filter: Option<&str>,
        engine: Option<&str>,
        q: Option<&str>,
        page: Page,
    ) -> Result<wire::FlowTaskList> {
        self.crew_preview_only()?;
        valid_id(crew)?;
        let filter = match filter {
            None => wire::FlowFilter::All,
            Some(text) => serde_json::from_value(Value::String(text.to_owned()))
                .map_err(|_| CoreError::Invalid("that filter is not one of the list".into()))?,
        };
        if let Some(engine) = engine {
            valid_id(engine)?;
        }
        let needle = q.map(|q| q.trim().to_lowercase()).filter(|q| !q.is_empty());
        if needle
            .as_ref()
            .is_some_and(|q| q.chars().count() > QUERY_MAX)
        {
            return Err(CoreError::Invalid(format!(
                "the search is at most {QUERY_MAX} characters"
            )));
        }
        let person = self.display_redactor()?;
        let scrub = Scrub::of_crew(self, &person, crew)?;
        let mut tasks = self.store.crew_work_tasks(crew, SCAN_MAX + 1)?;
        let truncated = tasks.len() > SCAN_MAX as usize;
        tasks.truncate(SCAN_MAX as usize);

        // KC3: the one needs-you field, narrowed to this crew, so the You cell asks it whether a merge waits on a person
        // instead of deriving its own NeedsYou/ReviewWaiting answer. The Inbox reads the same field, not a second rule.
        let waits: BTreeMap<String, wire::NeedsYouKind> = self
            .needs_you_all(Scope::Crew(crew))?
            .into_iter()
            .map(|item| (item.id.clone(), item.kind))
            .collect();
        let mut counts = wire::FlowCounts {
            all: 0,
            needs_you: 0,
            reviewing: 0,
            failed: 0,
            passed: 0,
        };
        let mut matched: Vec<(bool, wire::FlowTaskRow)> = Vec::new();
        for task in tasks {
            let state = task.state.clone();
            let facts = self.flow_facts(task)?;
            let line = cells(&facts, waits.get(&facts.task.id).copied());
            counts.all += 1;
            let needs = in_filter(&line, &state, wire::FlowFilter::NeedsYou);
            counts.needs_you += u32::from(needs);
            counts.reviewing += u32::from(in_filter(&line, &state, wire::FlowFilter::Reviewing));
            counts.failed += u32::from(in_filter(&line, &state, wire::FlowFilter::Failed));
            counts.passed += u32::from(in_filter(&line, &state, wire::FlowFilter::Passed));
            if !in_filter(&line, &state, filter) {
                continue;
            }
            let row = flow_row(&facts, line, &scrub);
            if engine.is_some_and(|e| row.engine.as_deref() != Some(e)) {
                continue;
            }
            if let Some(needle) = &needle {
                let hay = format!(
                    "{} {} {}",
                    row.name,
                    row.kind,
                    row.engine.as_deref().unwrap_or("")
                )
                .to_lowercase();
                if !hay.contains(needle.as_str()) {
                    continue;
                }
            }
            matched.push((needs, row));
        }
        // A row that needs the person rises to the top; the order inside each group stays newest first.
        matched.sort_by_key(|(needs, _)| !*needs);
        let total = u32::try_from(matched.len()).unwrap_or(u32::MAX);
        let start = (page.offset as usize).min(matched.len());
        let end = (start + page.limit as usize).min(matched.len());
        Ok(wire::FlowTaskList {
            crew: crew.to_owned(),
            counts,
            tasks: matched.drain(start..end).map(|(_, row)| row).collect(),
            total,
            next_offset: (end < total as usize).then(|| u32::try_from(end).unwrap_or(u32::MAX)),
            truncated,
        })
    }

    /// One work task zoomed: its lanes, findings, gates and rounds.
    pub fn crew_flow_task(&self, id: &str) -> Result<wire::FlowTaskDetail> {
        Ok(self.task_and_commits(id)?.0)
    }

    /// The zoom, and each lane's stored commit keyed by the review task that ran it.
    ///
    /// The lane row shows the scrubbed commit, while a lane read's Git read needs the stored revision: redaction
    /// may have changed the shown one, and a repository ref that is not a revision cannot be read, which would
    /// report a readable change as unreadable. Both come out of one read, so the review is not derived twice.
    fn task_and_commits(
        &self,
        id: &str,
    ) -> Result<(wire::FlowTaskDetail, BTreeMap<String, String>)> {
        self.crew_preview_only()?;
        valid_id(id)?;
        let Some(task) = self.store.crew_task(id)? else {
            return Err(CoreError::NotFound("task".into()));
        };
        if !self.store.crew_task_is_work(id)? {
            return Err(CoreError::NotFound("task".into()));
        }
        let finished = is_final(&task.state);
        let person = self.display_redactor()?;
        let facts = self.flow_facts(task)?;
        let scrub = Scrub::of_crew(self, &person, &facts.task.crew_id)?;
        // KC3: the same one needs-you field and the same rule as the list read: the You cell asks the field.
        let wait = match &facts.record {
            None => None,
            Some(_) => self
                .needs_you_all(Scope::Crew(&facts.task.crew_id))?
                .into_iter()
                .find(|item| item.id == facts.task.id)
                .map(|item| item.kind),
        };
        let line = cells(&facts, wait);
        let row = flow_row(&facts, line, &scrub);
        let mut truncated = false;

        let findings_all = facts.review["findings"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let added_lanes = self.store.crew_added_lanes(&facts.task.id)?;
        let mut lanes = Vec::new();
        let mut commits = BTreeMap::new();
        for (lane, round, state, task) in active_latest_rounds(&facts.review) {
            let mine = |f: &&Value| f["lane"] == lane.as_str() && f["round"] == round;
            let of = |check: &str| {
                findings_all
                    .iter()
                    .filter(mine)
                    .filter(|f| f["check"] == check)
                    .count()
            };
            let route = self.store.crew_route_decisions(&task)?.pop();
            let launched = self
                .store
                .crew_run(&task)?
                .is_some_and(|r| r.worker_thread_id.is_some());
            let same_engine = route.as_ref().map(|r| {
                launched
                    && r.reasons
                        .iter()
                        .any(|why| why.code.as_str() == "same_engine_as_author")
            });
            let shown = scrub.text(&lane, 60);
            // The commit the lane's run read, from the review's own row: the row carries the scrubbed one below,
            // and the stored one is what a lane read's Git read needs.
            let commit = lane_commit(&facts.review, &task);
            if let Some(commit) = commit {
                commits.insert(task.clone(), commit.to_owned());
            }
            let added_row = added_lanes
                .iter()
                .find(|a| a.lane_task_id.as_deref() == Some(task.as_str()));
            lanes.push(wire::FlowLane {
                group: if is_security(&lane) {
                    "security"
                } else {
                    "code"
                }
                .to_owned(),
                findings: u32::try_from(findings_all.iter().filter(mine).count()).unwrap_or(0),
                confirmed: u32::try_from(of("confirmed")).unwrap_or(0),
                unconfirmed: u32::try_from(of("unconfirmed")).unwrap_or(0),
                engine: route.as_ref().map(|r| r.engine.as_str().to_owned()),
                model: route.as_ref().map(|r| scrub.text(r.model.as_str(), 80)),
                tier: route.as_ref().map(|r| wire_name(&r.tier)),
                // The commit the lane's run read, scrubbed for the response; the stored one is in `commits`.
                commit: commit.map(|c| scrub.text(c, 64)),
                same_engine,
                same_engine_allowed_by: route
                    .as_ref()
                    .filter(|_| same_engine == Some(true))
                    .and_then(|r| {
                        if r.reasons
                            .iter()
                            .any(|why| why.code.as_str() == "same_engine_full_security")
                        {
                            Some(wire::CrewSameEngineAllowedBy::AutopilotFull)
                        } else if r
                            .reasons
                            .iter()
                            .any(|why| why.code.as_str() == "same_engine_person_once")
                        {
                            Some(wire::CrewSameEngineAllowedBy::PersonOnce)
                        } else {
                            None
                        }
                    }),
                added_by_person: added_row.is_some(),
                added_after_pass: added_row.is_some_and(|a| a.after_pass),
                lane: shown,
                task,
                round,
                state,
                level: route
                    .as_ref()
                    .filter(|r| r.role == orbyn_contracts::RouteRole::Review)
                    .map(|_| "reviewer".to_owned()),
            });
        }
        let same_engine_security_high = lanes
            .iter()
            .any(|l| l.lane == crate::crew::SECURITY_LANE && l.same_engine == Some(true));
        if lanes.len() > LANES_MAX {
            lanes.truncate(LANES_MAX);
            truncated = true;
        }
        let mut queued_lanes: Vec<wire::FlowQueuedLane> = added_lanes
            .iter()
            .filter(|a| a.state == "queued" && a.when_mode == "next_round")
            .map(|a| wire::FlowQueuedLane {
                id: a.id.clone(),
                lane: scrub.text(&a.lane, 60),
                group: if is_security(&a.lane) {
                    "security"
                } else {
                    "code"
                }
                .to_owned(),
                requested_engine: a.requested_engine.as_deref().map(|e| scrub.text(e, 80)),
                requested_tier: a.requested_tier.clone(),
                created_at: a.created_unix,
            })
            .collect();
        if queued_lanes.len() > LANES_MAX {
            queued_lanes.truncate(LANES_MAX);
            truncated = true;
        }
        let mut review_consents = review_controls::consents(&facts, &scrub);
        truncated |= review_consents.len() > LANES_MAX;
        review_consents.truncate(LANES_MAX);

        let text =
            |f: &Value, key: &str, max: usize| scrub.text(f[key].as_str().unwrap_or(""), max);
        // The review's derived JSON keeps each finding's standing, not the reviewer's own evidence: read that once.
        let written = self.store.crew_findings_of(&facts.task.id)?;
        let stored_finding = |f: &Value| {
            let id = f["id"].as_str().unwrap_or("");
            written.iter().find(|s| s.finding.id.as_str() == id)
        };
        let mut findings: Vec<wire::FlowFinding> = findings_all
            .iter()
            .map(|f| {
                let saved = stored_finding(f);
                wire::FlowFinding {
                    id: f["id"].as_str().unwrap_or("").to_owned(),
                    lane: text(f, "lane", 60),
                    round: u32::try_from(f["round"].as_u64().unwrap_or(1)).unwrap_or(1),
                    severity: text(f, "severity", 20),
                    path: text(f, "path", TEXT_MAX),
                    line: u32::try_from(f["line"].as_u64().unwrap_or(0)).unwrap_or(0),
                    claim: text(f, "claim", TEXT_MAX),
                    evidence: saved.map_or_else(String::new, |s| {
                        scrub.text(s.finding.evidence.as_str(), TEXT_MAX)
                    }),
                    check: text(f, "check", 20),
                    status: text(f, "status", 20),
                    blocks: f["blocks"] == true,
                    fix_task: f["fix_task"].as_str().map(str::to_owned),
                    commit: saved.map(|s| scrub.text(s.finding.commit.as_str(), 64)),
                    dismissed: f.get("dismissed").filter(|d| !d.is_null()).map(|d| {
                        wire::FlowFindingDismissal {
                            reason: d["reason"].as_str().map(|r| scrub.text(r, TEXT_MAX)),
                            at: d["at"].as_i64().unwrap_or(0),
                        }
                    }),
                }
            })
            .collect();
        if findings.len() > FINDINGS_MAX {
            findings.truncate(FINDINGS_MAX);
            truncated = true;
        }

        let skip = facts.gates.len().saturating_sub(GATES_MAX);
        truncated |= skip > 0;
        let gates = facts
            .gates
            .iter()
            .skip(skip)
            .map(|g| wire::FlowGate {
                stage: wire_name(&g.stage),
                decision: wire_name(&g.decision),
                decided_by: wire_name(&g.decided_by),
                lane: g.lane.as_ref().map(|l| l.as_str().to_owned()),
                // A reason can quote what a check ran; it is read only once the task is final.
                reason: finished.then(|| scrub.text(g.reason.as_str(), TEXT_MAX)),
                at: g.created_at.as_str().to_owned(),
            })
            .collect();

        let mut rounds = vec![wire::FlowRound {
            n: 1,
            task: facts.task.id.clone(),
            state: facts.task.state.clone(),
        }];
        for (n, (fix, state)) in (2u32..).zip(&facts.fixes) {
            rounds.push(wire::FlowRound {
                n,
                task: fix.fix_task_id.clone(),
                state: state.clone(),
            });
        }

        let merge = match (&facts.entry, &facts.record) {
            (Some(e), _) => Some((
                e.state.clone(),
                e.risk.clone(),
                strings(&e.reasons),
                e.mode.clone(),
            )),
            (None, Some(r)) => Some((
                "merged".to_owned(),
                r.risk.clone(),
                strings(&r.reasons),
                r.mode.clone(),
            )),
            (None, None) => None,
        };
        let detail = wire::FlowTaskDetail {
            crew: facts.task.crew_id.clone(),
            brief: wire::FlowBrief {
                purpose: facts
                    .brief
                    .as_ref()
                    .map_or_else(String::new, |b| scrub.text(&b.outcome, 600)),
                files: facts.brief.as_ref().map_or_else(Vec::new, |b| {
                    b.files
                        .iter()
                        .take(FILES_MAX)
                        .map(|g| scrub.text(g.path.as_str(), 200))
                        .collect()
                }),
                budget_turns: facts.brief.as_ref().map_or(0, |b| b.budget.turns),
                budget_minutes: facts.brief.as_ref().map_or(0, |b| b.budget.minutes),
            },
            route: facts.route.as_ref().map(|r| flow_route(r, &scrub)),
            lanes,
            queued_lanes,
            review_consents,
            same_engine_security_high,
            findings,
            gates,
            rounds,
            merge: merge.map(|(state, risk, reasons, mode)| wire::FlowMerge {
                state,
                risk: if same_engine_security_high {
                    "high".to_owned()
                } else {
                    risk
                },
                reasons: scrub.texts(&reasons, TEXT_MAX),
                mode,
            }),
            watch: facts.record.as_ref().map(|r| r.watch.clone()),
            you: facts.record.as_ref().map(|r| wire::FlowYou {
                review_state: r.review_state.clone(),
                due_unix: r.due_unix,
                needs_person: r.needs_person.as_deref().map(|n| scrub.text(n, TEXT_MAX)),
            }),
            row,
            truncated,
        };
        Ok((detail, commits))
    }

    /// One reviewer lane of a work task: the row the task zoom shows, what the lane was given (the work's purpose, the
    /// commit it read, the checks its brief named and the change it read), the repository rule that asked for it and the
    /// findings it filed in every round, with the reviewer's own evidence. `lane` is the lane's own name, as the zoom shows
    /// it. A lane that did not run on this work is not found.
    pub async fn crew_flow_lane(&self, id: &str, lane: &str) -> Result<wire::FlowLaneDetail> {
        self.crew_preview_only()?;
        valid_id(id)?;
        if wire::CrewToken::new(lane).is_err() {
            return Err(CoreError::Invalid("that is not a lane name".into()));
        }
        // The zoom already builds the row, the checks cell and every finding, so a lane reads the same values it shows.
        let (detail, commits) = self.task_and_commits(id)?;
        let crew = detail.crew.clone();
        let row = detail
            .lanes
            .into_iter()
            .find(|row| row.lane == lane)
            .ok_or_else(|| CoreError::NotFound("lane".into()))?;
        let (checks_passed, checks_of) = detail
            .row
            .cells
            .iter()
            .find(|cell| cell.stage == wire::FlowStage::Checks)
            .map_or((None, None), |cell| (cell.passed, cell.of));
        let findings = detail
            .findings
            .into_iter()
            .filter(|finding| finding.lane == lane)
            .collect();
        // The rule that asked for the lane and the change it read are not stored: both are read from the task's own
        // checkout, read-only, at the commits that decide them (the one the work started from, and the one the lane read).
        let run = self.store.crew_run(id)?;
        let (checkout, base) = run.as_ref().map_or((None, None), |run| {
            (run.worktree.as_deref(), run.base_commit.as_deref())
        });
        let person = self.display_redactor()?;
        let scrub = Scrub::of_crew(self, &person, &crew)?;
        let (rule, rule_absent) = lane_rule(checkout, base, lane, &scrub).await;
        // The response shows the lane's scrubbed commit (`row.commit`); Git needs the stored revision, which redaction
        // may have changed, so the change is read from the commit the lane's own round recorded.
        let stored = commits.get(&row.task).map(String::as_str);
        let (diff, diff_absent) = lane_diff(checkout, base, stored, &scrub).await;
        let worker_branch = artifacts::published_branch(&self.store, &[id], &scrub)?;
        let worker_thread_id = run.as_ref().and_then(|r| r.worker_thread_id.clone());
        let worker_thread_title = self.thread_title(worker_thread_id.as_deref(), &scrub)?;
        let lane_run = self.store.crew_run(&row.task)?;
        let lane_thread_id = lane_run.as_ref().and_then(|r| r.worker_thread_id.clone());
        let lane_thread_title = self.thread_title(lane_thread_id.as_deref(), &scrub)?;
        let route = self
            .store
            .crew_route_decisions(&row.task)?
            .pop()
            .map(|r| flow_route(&r, &scrub));
        Ok(wire::FlowLaneDetail {
            crew,
            task: detail.row.id,
            given: wire::FlowLaneGiven {
                purpose: detail.brief.purpose,
                commit: row.commit.clone(),
                checks_passed,
                checks_of,
                diff,
                diff_absent,
                read_only_checkout: true,
                author_transcript_shared: false,
            },
            lane: row,
            rule,
            rule_absent,
            findings,
            worker_branch,
            worker_thread_id,
            worker_thread_title,
            lane_thread_id,
            lane_thread_title,
            route,
            truncated: detail.truncated,
        })
    }

    fn thread_title(&self, thread_id: Option<&str>, scrub: &Scrub) -> Result<Option<String>> {
        let Some(tid) = thread_id else {
            return Ok(None);
        };
        match self.store.thread(tid) {
            Ok(thread) => Ok(Some(scrub.text(&thread.title, 120))),
            Err(CoreError::NotFound(_)) => Ok(None),
            Err(err) => Err(err),
        }
    }
}

/// The longest path a rule's condition shows, in characters.
const RULE_PATH_MAX: usize = 400;

/// The commit one lane's round read, as stored: the review's own row for the task that ran the lane.
///
/// The lane row a response shows carries the scrubbed commit, while a Git read needs this stored revision.
pub(super) fn lane_commit<'a>(review: &'a Value, task: &str) -> Option<&'a str> {
    review["lanes"]
        .as_array()?
        .iter()
        .flat_map(|lane| lane["rounds"].as_array().into_iter().flatten())
        .find(|round| round["task"] == task)
        .and_then(|round| round["commit"].as_str())
}

/// The repository rule that asked for `lane`, read at `base`, the commit the work started from: `.orbyn/crew.json`'s
/// `lanes`, the same file the review that started the lane read. A rule that names no paths always asks for the lane; one
/// that names them asks for it only when the change touches one. `None` with the reason when there is no answer: no
/// checkout, no base commit, or a file that cannot be read as rules.
async fn lane_rule(
    checkout: Option<&str>,
    base: Option<&str>,
    lane: &str,
    scrub: &Scrub,
) -> (Option<wire::FlowLaneRule>, Option<String>) {
    let Some(checkout) = checkout else {
        return (None, Some("no_checkout".to_owned()));
    };
    let Some(base) = base else {
        return (None, Some("no_base".to_owned()));
    };
    let root = std::path::Path::new(checkout);
    if !root.is_dir() {
        return (None, Some("no_checkout".to_owned()));
    }
    let Ok(rules) = super::review::read_rules_at(root, base).await else {
        return (None, Some("unreadable".to_owned()));
    };
    let named: Vec<&super::review::RuleLane> = rules
        .iter()
        .filter(|rule| rule.lane.as_str() == lane)
        .collect();
    let mut paths: Vec<String> = Vec::new();
    let mut always = false;
    // A rule that names paths is a conditional rule: it may name none, and that is not the same as naming no paths.
    let mut conditional = false;
    let mut rule_entries: Vec<wire::FlowLaneRuleEntry> = Vec::with_capacity(named.len());
    for rule in &named {
        let condition_paths = rule.condition_paths().map(|condition| {
            condition
                .iter()
                .map(|path| scrub.text(path.as_str(), RULE_PATH_MAX))
                .collect::<Vec<_>>()
        });
        match &condition_paths {
            Some(condition) => {
                conditional = true;
                paths.extend(condition.iter().cloned());
            }
            None => always = true,
        }
        rule_entries.push(wire::FlowLaneRuleEntry {
            title: scrub.text(rule.lane.as_str(), 60),
            source_path: super::review::RULES_FILE.to_owned(),
            locked: rule.locked,
            when_paths: condition_paths,
        });
    }
    (
        Some(wire::FlowLaneRule {
            by_rule: !named.is_empty(),
            locked: named.iter().any(|rule| rule.locked),
            // A rule that always asks for the lane answers no paths, and so does a lane no rule names; a rule that names
            // paths answers them, even when its condition names none.
            when_paths: (!always && conditional).then_some(paths),
            rules: rule_entries,
        }),
        None,
    )
}

/// The change the lane read: from `base`, the commit the work started from, to `commit`, the commit the lane read. Absent
/// with the reason when the lane recorded no commit, or when git cannot read the range.
async fn lane_diff(
    checkout: Option<&str>,
    base: Option<&str>,
    commit: Option<&str>,
    scrub: &Scrub,
) -> (Option<wire::FlowTaskDiff>, Option<String>) {
    let Some(commit) = commit else {
        return (None, Some("no_commit".to_owned()));
    };
    artifacts::diff_between(checkout, base, Some(commit), scrub).await
}
