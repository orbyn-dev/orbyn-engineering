//! The Crew Map read (Crew Preview): the lead and the workers of a crew as nodes, who has written to whom as edges, and what the
//! engine registry says of each engine. It reads the store's read connection and the registry's cached statuses; it starts no
//! process, reads no model list and writes nothing. A node shows the brief's outcome in place of a live step, and a worker's parent is
//! the lead (depth one). It reports per-worker cumulative tokens when recorded, and never returns a message's text, a thread id, a worktree path, a check or raw usage objects.

use std::collections::{BTreeMap, BTreeSet};

use orbyn_contracts as wire;
use orbyn_contracts::{FlowDeliveryMode, FlowEngineStatus, FlowQuiet, FlowRole, FlowSubagents};

use super::helpers::{
    HELPERS_MAX, NativeSubagentTracker, flow_node_tokens, project_crew_outcomes,
    project_linked_subagents, strip_private_paths,
};
use super::scrub::Scrub;
use crate::agents::provider_facts::{ProviderFacts, Unavailable};
use crate::app::Core;
use crate::crew::needs_you::Scope;
use crate::crew::working::{flow_working, working};
use crate::crew::{valid_id, wire_name};
use crate::error::{CoreError, Result};

/// The most nodes and edges a map shows.
pub const NODES_MAX: usize = 64;
pub const EDGES_MAX: usize = 200;
const LEASE_MAX: usize = 3;
/// A running worker with no event for this long is quiet, and for this long may be stuck.
const QUIET_SECS: i64 = 5 * 60;
const STUCK_SECS: i64 = 15 * 60;

/// How long a running task has been silent. Only a task being worked on can be quiet: a task that is verifying has a check running.
pub(super) fn quiet_of(state: &str, idle_secs: Option<i64>) -> FlowQuiet {
    match (state, idle_secs) {
        ("running" | "changed_approach", Some(idle)) if idle >= STUCK_SECS => FlowQuiet::MayBeStuck,
        ("running" | "changed_approach", Some(idle)) if idle >= QUIET_SECS => FlowQuiet::Quiet,
        _ => FlowQuiet::Active,
    }
}

/// Engines whose driver turns the engine's own subagents into `subagent.activity` events (`agents/driver/claude/events.rs`,
/// `agents/driver/codex/events.rs`). The driver has no capability flag for it, so this keys on the driver's family; any other engine,
/// whatever its tier, says "not reported".
const SUBAGENT_FAMILIES: [&str; 2] = ["claude", "codex"];

/// Native drivers whose `RunHandle::input` supports mid-turn `steer_live` (`codex`, `claude`).
/// ACP, AG-UI, terminal, and other engines wait for the next turn.
const STEERABLE_NATIVE_FAMILIES: [&str; 2] = ["claude", "codex"];

pub(in crate::crew) fn reports_subagents(tier: orbyn_contracts::EngineTier, family: &str) -> bool {
    tier == orbyn_contracts::EngineTier::Native && SUBAGENT_FAMILIES.contains(&family)
}

pub(in crate::crew) fn expected_message_delivery(
    tier: orbyn_contracts::EngineTier,
    family: &str,
) -> FlowDeliveryMode {
    if tier == orbyn_contracts::EngineTier::Native && STEERABLE_NATIVE_FAMILIES.contains(&family) {
        FlowDeliveryMode::Live
    } else {
        FlowDeliveryMode::NextTurn
    }
}

pub(in crate::crew) fn delivery_of(mode: Option<&str>) -> Option<FlowDeliveryMode> {
    match mode? {
        "live" => Some(FlowDeliveryMode::Live),
        "next_turn" => Some(FlowDeliveryMode::NextTurn),
        "tool_result" => Some(FlowDeliveryMode::ToolResult),
        "held" => Some(FlowDeliveryMode::Held),
        "failed" => Some(FlowDeliveryMode::Failed),
        _ => None,
    }
}

/// What the core calls a message of a kind. Never a word of the message.
pub(super) fn label_of(kind: &str) -> &'static str {
    match kind {
        "fact" => "a fact",
        "question" => "a question",
        "handoff" => "a handoff",
        "blocker" => "a blocker",
        "answer" => "an answer",
        _ => "a message",
    }
}

fn status_of(facts: &ProviderFacts) -> FlowEngineStatus {
    match facts.unavailable() {
        None => FlowEngineStatus::Ready,
        Some(Unavailable::NotInstalled) => FlowEngineStatus::NotInstalled,
        Some(Unavailable::SignedOut) => FlowEngineStatus::SignedOut,
        Some(Unavailable::SignInUnconfirmed) => FlowEngineStatus::SignInUnconfirmed,
        Some(Unavailable::Broken(_) | Unavailable::StartFailed(_) | Unavailable::Problem(_)) => {
            FlowEngineStatus::Broken
        }
    }
}

impl Core {
    /// Expected delivery mode for a worker running on `engine`, from the engine registry's cached statuses.
    pub(in crate::crew) async fn engine_message_delivery(
        &self,
        engine: &str,
    ) -> Result<FlowDeliveryMode> {
        let statuses = self
            .engines
            .statuses(false)
            .await
            .map_err(|_| CoreError::Internal("the engines could not be read".into()))?;
        Ok(statuses
            .iter()
            .find(|s| s.id == engine)
            .map_or(FlowDeliveryMode::NextTurn, |s| {
                expected_message_delivery(s.tier, s.instance_of.as_deref().unwrap_or(&s.id))
            }))
    }

    /// One crew's map. Up to 64 nodes (the lead first, then the newest workers) and 200 edges.
    pub async fn crew_flow_map(&self, crew: &str) -> Result<wire::FlowMap> {
        self.flow_map_with(
            crew,
            crate::store::MESSAGE_WINDOW,
            crate::store::DELIVERY_WINDOW,
        )
        .await
    }

    /// [`Self::crew_flow_map`] with its own windows over the crew's newest messages and deliveries, so a test can cut them.
    pub(in crate::crew) async fn flow_map_with(
        &self,
        crew: &str,
        message_window: u32,
        delivery_window: u32,
    ) -> Result<wire::FlowMap> {
        self.crew_preview_only()?;
        valid_id(crew)?;
        let person = self.display_redactor()?;
        let scrub = Scrub::of_crew(self, &person, crew)?;
        let mut tasks = self.store.crew_map_tasks(crew, (NODES_MAX + 1) as u32)?;
        let mut truncated = tasks.len() > NODES_MAX;
        tasks.truncate(NODES_MAX);

        // The registry's statuses, by engine id. Never `refresh = true` from a route: the first call may probe the engines once under the
        // statuses lock and every later call is the cached list, as the Providers list reads it. No model list is read.
        let statuses: BTreeMap<String, (FlowEngineStatus, bool, FlowDeliveryMode)> = self
            .engines
            .statuses(false)
            .await
            .map_err(|_| CoreError::Internal("the engines could not be read".into()))?
            .iter()
            .map(|s| {
                let family = s.instance_of.as_deref().unwrap_or(&s.id);
                (
                    s.id.clone(),
                    (
                        status_of(&ProviderFacts::of(s)),
                        reports_subagents(s.tier, family),
                        expected_message_delivery(s.tier, family),
                    ),
                )
            })
            .collect();
        let engine_status = |engine: &str| {
            statuses
                .get(engine)
                .map_or(FlowEngineStatus::SignInUnconfirmed, |(status, _, _)| {
                    *status
                })
        };

        // Who was told what and is still waiting, and how long each worker has been silent: one bounded query each.
        let (held, delivery_cut) = self.store.crew_held_counts(crew, delivery_window)?;
        let held: BTreeMap<String, u32> = held.into_iter().collect();
        let mut threads = Vec::new();
        let mut rows = Vec::new();
        let had_tasks = !tasks.is_empty();
        let task_ids: Vec<String> = tasks.iter().map(|t| t.id.clone()).collect();
        let mut runs_map = self.store.crew_runs_by_tasks(&task_ids)?;
        let mut briefs_map = self.store.crew_briefs_by_tasks(&task_ids)?;
        let mut routes_map = self.store.crew_route_decisions_by_tasks(&task_ids)?;
        for task in tasks {
            let Some(run) = runs_map.remove(&task.id) else {
                continue;
            };
            if let Some(thread) = &run.worker_thread_id {
                threads.push(thread.clone());
            }
            let brief = briefs_map.remove(&task.id);
            let route = routes_map.get_mut(&task.id).and_then(Vec::pop);
            rows.push((task, run, brief, route));
        }
        let row_ids: Vec<String> = rows.iter().map(|(t, ..)| t.id.clone()).collect();
        let fixes_map = self.store.crew_fixes_by_tasks(&row_ids)?;
        let fix_ids: Vec<String> = fixes_map
            .values()
            .filter_map(|v| v.last().map(|f| f.fix_task_id.clone()))
            .collect();
        let fix_tasks = self.store.crew_tasks_by_ids(&fix_ids)?;
        let results_map = self.store.crew_results_by_tasks(&row_ids)?;
        let last: BTreeMap<String, String> = self
            .store
            .thread_last_events(&threads)?
            .into_iter()
            .collect();
        let subagents_by_parent = self.store.thread_subagents(&threads)?;
        let mut token_threads = threads.clone();
        for sub_rows in subagents_by_parent.values() {
            for sub in sub_rows {
                token_threads.push(sub.thread_id.clone());
            }
        }
        let tokens = self.store.threads_cumulative_tokens(&token_threads)?;
        let latest_runs = self.store.threads_latest_runs(&threads)?;
        let reported_thread_runs: Vec<(String, String)> = rows
            .iter()
            .filter_map(|(_, run, _, route)| {
                let engine = route.as_ref().map_or("none", |r| r.engine.as_str());
                if !statuses.get(engine).is_some_and(|(_, native, _)| *native) {
                    return None;
                }
                let wid = run.worker_thread_id.as_ref()?;
                let run_id = latest_runs.get(wid)?;
                Some((wid.clone(), run_id.clone()))
            })
            .collect();
        let native_events = self
            .store
            .run_subagent_activity_events(&reported_thread_runs)?;
        let crew_outcomes = self.store.thread_crew_helper_outcomes(&threads)?;
        let now = crate::util::unix_now();

        let lead = rows.iter().find_map(|(_, _, brief, _)| {
            brief
                .as_ref()
                .map(|b| (b.author.engine.as_str().to_owned(), b.author.member.clone()))
        });
        let mut nodes = Vec::new();
        let mut lead_name = None;
        if let Some((engine, member)) = lead {
            let member = member.map_or_else(|| "lead".to_owned(), |m| m.as_str().to_owned());
            lead_name = Some(scrub.text(&member, 60));
            nodes.push(wire::FlowNode {
                member: scrub.text(&member, 60),
                role: FlowRole::Lead,
                task: None,
                engine: scrub.text(&engine, 60),
                model: None,
                effort: None,
                state: None,
                quiet: FlowQuiet::Active,
                branch: None,
                working: None,
                engine_status: engine_status(&engine),
                subagents: if statuses.get(&engine).is_some_and(|(_, native, _)| *native) {
                    FlowSubagents::Reported
                } else {
                    FlowSubagents::NotReported
                },
                outcome: String::new(),
                lease: Vec::new(),
                read_only: false,
                unread: held.get(&member).copied().unwrap_or(0),
                started_by: None,
                created_at: None,
                updated_at: None,
                tokens: None,
                subagent_rows: Vec::new(),
                message_delivery: None,
            });
        }
        for (task, run, brief, route) in rows {
            let engine = route
                .as_ref()
                .map_or_else(|| "none".to_owned(), |r| r.engine.as_str().to_owned());
            let idle = run
                .worker_thread_id
                .as_ref()
                .and_then(|t| last.get(t))
                .and_then(|ts| crate::util::parse_time(ts))
                .map(|at| now.saturating_sub(at).max(0));
            let grants = brief.as_ref().map(|b| &b.files);
            // KC3: the one working function, with the latest fix as the only work that outlives the task's state.
            let latest_fix = fixes_map
                .get(&task.id)
                .and_then(|v| v.last())
                .and_then(|f| fix_tasks.get(&f.fix_task_id))
                .map(|t| t.state.as_str());
            let node_tokens = run
                .worker_thread_id
                .as_deref()
                .and_then(|t| tokens.get(t).copied())
                .unwrap_or_default();
            let subagents = if statuses.get(&engine).is_some_and(|(_, native, _)| *native) {
                FlowSubagents::Reported
            } else {
                FlowSubagents::NotReported
            };
            let message_delivery = Some(
                statuses
                    .get(&engine)
                    .map_or(FlowDeliveryMode::NextTurn, |(_, _, delivery)| *delivery),
            );
            let subagent_rows = if subagents == FlowSubagents::Reported {
                run.worker_thread_id
                    .as_deref()
                    .map(|wid| {
                        let latest_run_id = latest_runs.get(wid).map(String::as_str);
                        let mut tracker = NativeSubagentTracker::default();
                        if let Some(raw_events) = native_events.get(wid) {
                            for raw in raw_events {
                                tracker.observe_json(raw);
                            }
                        }
                        let mut seen_ids: BTreeSet<String> =
                            tracker.agent_thread_ids().map(str::to_owned).collect();
                        let scrub_title = |raw: &str| scrub.text(&strip_private_paths(raw), 160);
                        let scrub_engine = |raw: &str| scrub.text(&strip_private_paths(raw), 60);
                        let mut combined = tracker.to_rows(&engine, &scrub_title, &scrub_engine);
                        if let Some(outcomes) = crew_outcomes.get(wid) {
                            combined.extend(project_crew_outcomes(
                                outcomes,
                                &[],
                                latest_run_id,
                                &mut seen_ids,
                                &scrub_title,
                                &scrub_engine,
                                &engine,
                            ));
                        }
                        if let Some(sub_rows) = subagents_by_parent.get(wid) {
                            combined.extend(project_linked_subagents(
                                sub_rows,
                                latest_run_id,
                                &tokens,
                                &mut seen_ids,
                                &scrub_title,
                                &scrub_engine,
                                &|title| {
                                    crate::crew::channel_api::parse_crew_subagent_bot_id(title)
                                        .is_some()
                                },
                            ));
                        }
                        combined.truncate(HELPERS_MAX);
                        combined
                    })
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            nodes.push(wire::FlowNode {
                member: scrub.text(&run.member, 60),
                role: FlowRole::Worker,
                task: Some(task.id.clone()),
                model: route.as_ref().map(|r| scrub.text(r.model.as_str(), 80)),
                effort: route.as_ref().map(|r| wire_name(&r.effort)),
                state: Some(task.state.clone()),
                quiet: quiet_of(&task.state, idle),
                branch: results_map
                    .get(&task.id)
                    .and_then(|rs| rs.iter().rev().find_map(|r| r.branch.as_ref()))
                    .map(|b| scrub.text(b.as_str(), 200)),
                working: flow_working(working(&task.state, latest_fix)),
                engine_status: engine_status(&engine),
                subagents,
                outcome: brief
                    .as_ref()
                    .map_or_else(String::new, |b| scrub.text(&b.outcome, 160)),
                lease: grants.map_or_else(Vec::new, |g| {
                    g.iter()
                        .filter(|g| g.mode == orbyn_contracts::LeaseMode::Write)
                        .take(LEASE_MAX)
                        .map(|g| scrub.text(g.path.as_str(), 120))
                        .collect()
                }),
                read_only: grants.is_some_and(|g| {
                    !g.iter()
                        .any(|g| g.mode == orbyn_contracts::LeaseMode::Write)
                }),
                unread: held.get(&run.member).copied().unwrap_or(0),
                started_by: lead_name.clone(),
                created_at: Some(task.created_at.clone()),
                updated_at: Some(task.updated_at.clone()),
                tokens: flow_node_tokens(node_tokens),
                subagent_rows,
                message_delivery,
                engine: scrub.text(&engine, 60),
            });
        }

        let (raw_edges, message_cut) =
            self.store
                .crew_message_edges(crew, (EDGES_MAX + 1) as u32, message_window)?;
        truncated |= delivery_cut || message_cut;
        let members = self.broadcast_members(
            crew,
            raw_edges.iter().any(|e| e.recipient == "all"),
            super::messages::MEMBERS_MAX,
        )?;
        let mut edges: Vec<wire::FlowEdge> = raw_edges
            .into_iter()
            .map(|e| {
                let expected = super::messages::expected_recipients(
                    members.as_deref(),
                    &e.sender,
                    e.newest_at.as_deref(),
                );
                wire::FlowEdge {
                    from: scrub.text(&e.sender, 60),
                    to: scrub.text(&e.recipient, 60),
                    label: label_of(&e.kind).to_owned(),
                    kind: scrub.text(&e.kind, 20),
                    count: e.count,
                    delivery: super::messages::settled(
                        delivery_of(e.mode.as_deref()),
                        &e.recipient,
                        e.recipients,
                        expected,
                    ),
                }
            })
            .collect();
        if edges.len() > EDGES_MAX {
            edges.truncate(EDGES_MAX);
            truncated = true;
        }
        let seen: BTreeSet<String> = nodes.iter().map(|n| n.engine.clone()).collect();
        let engines = seen
            .into_iter()
            .map(|engine| wire::FlowEngineRow {
                status: engine_status(&engine),
                engine,
            })
            .collect();
        // Idle (M23) is a state of the whole crew: it has run work, none of it owns live work now, and the one needs-you
        // field names nothing for it. A crew that never ran a task is not idle, it has no workers yet.
        let idle = had_tasks
            && !truncated
            && nodes.iter().all(|node| node.working.is_none())
            && self.needs_you_all(Scope::Crew(crew))?.is_empty();
        Ok(wire::FlowMap {
            crew: crew.to_owned(),
            idle,
            nodes,
            edges,
            engines,
            truncated,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Quiet and Working answer different questions, and the Map shows both. This pins the disagreement the
    /// one working function exists to avoid: a finished worker reads Active and does not work, and a silent
    /// one reads Quiet or MayBeStuck and still owns its work.
    #[test]
    fn quiet_is_not_working() {
        use crate::crew::working::{Working, working};
        assert_eq!(quiet_of("passed", Some(0)), FlowQuiet::Active);
        assert_eq!(working("passed", None), None);
        assert_eq!(quiet_of("idle", Some(0)), FlowQuiet::Active);
        assert_eq!(working("idle", None), None);
        assert_eq!(quiet_of("running", Some(6 * 60)), FlowQuiet::Quiet);
        assert_eq!(
            quiet_of("changed_approach", Some(16 * 60)),
            FlowQuiet::MayBeStuck
        );
        assert_eq!(working("running", None), Some(Working::Running));
        assert_eq!(working("changed_approach", None), Some(Working::Retry));
    }

    #[test]
    fn only_a_running_worker_can_be_quiet_and_the_thresholds_are_five_and_fifteen_minutes() {
        assert_eq!(quiet_of("running", Some(299)), FlowQuiet::Active);
        assert_eq!(quiet_of("running", Some(300)), FlowQuiet::Quiet);
        assert_eq!(quiet_of("changed_approach", Some(899)), FlowQuiet::Quiet);
        assert_eq!(quiet_of("running", Some(900)), FlowQuiet::MayBeStuck);
        assert_eq!(quiet_of("running", None), FlowQuiet::Active);
        for state in [
            "briefed",
            "routed",
            "verifying",
            "needs_person",
            "passed",
            "stopped",
            "cancelled",
        ] {
            assert_eq!(quiet_of(state, Some(10_000)), FlowQuiet::Active, "{state}");
        }
    }

    /// A GET never forces a probe of every engine: the map reads the registry's statuses without a refresh.
    #[test]
    fn the_map_never_asks_the_registry_to_refresh() {
        let forced = ["statuses(", "true)"].concat();
        assert!(!include_str!("map.rs").contains(&forced));
    }

    #[test]
    fn only_the_native_drivers_that_emit_subagent_events_report_them() {
        use orbyn_contracts::EngineTier as Tier;
        assert!(reports_subagents(Tier::Native, "claude"));
        assert!(reports_subagents(Tier::Native, "codex"));
        assert!(
            !reports_subagents(Tier::Native, "alpha"),
            "another native engine"
        );
        assert!(!reports_subagents(Tier::Acp, "opencode"));
        assert!(
            !reports_subagents(Tier::Acp, "claude"),
            "an ACP setup of a family is not its driver"
        );
        assert!(!reports_subagents(Tier::Agui, "claude"));
        assert!(!reports_subagents(Tier::Terminal, "claude"));
        assert!(!reports_subagents(Tier::Agui, "remote"));
    }

    #[test]
    fn steerable_native_engines_deliver_live_and_acp_delivers_next_turn() {
        use orbyn_contracts::EngineTier as Tier;
        assert_eq!(
            expected_message_delivery(Tier::Native, "codex"),
            FlowDeliveryMode::Live
        );
        assert_eq!(
            expected_message_delivery(Tier::Native, "claude"),
            FlowDeliveryMode::Live
        );
        assert_eq!(
            expected_message_delivery(Tier::Native, "alpha"),
            FlowDeliveryMode::NextTurn
        );
        assert_eq!(
            expected_message_delivery(Tier::Acp, "opencode"),
            FlowDeliveryMode::NextTurn
        );
        assert_eq!(
            expected_message_delivery(Tier::Acp, "codex"),
            FlowDeliveryMode::NextTurn
        );
        assert_eq!(
            expected_message_delivery(Tier::Agui, "claude"),
            FlowDeliveryMode::NextTurn
        );
        assert_eq!(
            expected_message_delivery(Tier::Terminal, "codex"),
            FlowDeliveryMode::NextTurn
        );
    }

    #[test]
    fn a_message_is_labelled_by_its_kind_and_never_by_its_words() {
        for (kind, label) in [
            ("fact", "a fact"),
            ("question", "a question"),
            ("handoff", "a handoff"),
            ("blocker", "a blocker"),
            ("answer", "an answer"),
            ("anything else", "a message"),
        ] {
            assert_eq!(label_of(kind), label);
        }
        assert_eq!(
            delivery_of(Some("next_turn")),
            Some(FlowDeliveryMode::NextTurn)
        );
        assert_eq!(
            delivery_of(Some("tool_result")),
            Some(FlowDeliveryMode::ToolResult)
        );
        assert_eq!(delivery_of(Some("nonsense")), None);
        assert_eq!(delivery_of(None), None);
    }
}
