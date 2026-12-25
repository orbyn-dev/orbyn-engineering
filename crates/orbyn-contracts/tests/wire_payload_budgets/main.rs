//! Wire-payload budget regression tests (`DTO-1`, Refs #3319).
//!
//! Hot list and poll wire DTOs (`DelegatedBotSummary`, `FlowMap`, `CrewDashboard`,
//! and `Thread`) must stay compact and predictable in field count and serialized
//! byte size. Bulky outputs — raw logs, full diffs, full transcripts, check output,
//! or command stdout/stderr — belong on dedicated on-demand endpoints rather than
//! hot list/poll payloads.
//!
//! Adding a top-level field to any of these DTOs intentionally fails its pinned
//! `MAX_FIELDS` check so wire growth requires deliberate budget review.

use orbyn_contracts::{
    BotFaceShape, BotFaceStyle, BotSessionState, BotToolCallKind, BotToolCallSummary, CrewBotRole,
    CrewChecks, CrewDashboard, CrewDashboardArea, CrewDashboardCost, CrewDashboardCycle,
    CrewDashboardEngine, CrewDashboardLive, CrewDashboardRecent, CrewDashboardRevert,
    CrewDashboardWaiting, CrewDashboardWeek, CrewDashboardWorking, CrewNeeded, CrewRevertBy,
    DelegatedBotSummary, FlowDeliveryMode, FlowEdge, FlowEngineRow, FlowEngineStatus, FlowMap,
    FlowNode, FlowNodeTokens, FlowQuiet, FlowRole, FlowSubagentRow, FlowSubagentScope,
    FlowSubagentSource, FlowSubagents, FlowWorking, NeedsYouKind, SessionWorkspaceLease,
    SessionWorkspaceMode,
};
use serde::Serialize;

mod thread;

pub(crate) fn assert_budget<T: Serialize>(
    label: &str,
    value: &T,
    max_fields: usize,
    max_bytes: usize,
) {
    let json_val = serde_json::to_value(value).expect("serialize to serde_json::Value");
    let obj = json_val
        .as_object()
        .expect("wire DTO must serialize as a JSON object");
    assert!(
        obj.len() <= max_fields,
        "{label}: top-level field count {} exceeds budget {max_fields}; \
         bulky or optional data belongs on an on-demand endpoint or requires budget review",
        obj.len()
    );
    let bytes = serde_json::to_vec(value).expect("serialize to JSON bytes");
    assert!(
        bytes.len() <= max_bytes,
        "{label}: serialized byte size {} exceeds budget {max_bytes}",
        bytes.len()
    );
}

#[test]
fn delegated_bot_summary_stays_within_wire_budget() {
    // Pinned to 25 top-level fields on `DelegatedBotSummary` (including #4434 attempt/timing/workspace).
    // 2 KiB per bot summary keeps thread channel polls & SSE snapshots lean.
    const MAX_FIELDS: usize = 25;
    const MAX_BYTES: usize = 2048;

    let representative = DelegatedBotSummary {
        thread_id: "thr_01j9examplethread0001".to_owned(),
        bot_id: "bot_builder".to_owned(),
        bot_name: "Builder".to_owned(),
        role: CrewBotRole::Builder,
        face_shape: BotFaceShape::Hex,
        face_style: BotFaceStyle::Mochi,
        face_color: "#3b82f6".to_owned(),
        state: BotSessionState::Executing,
        status_label: "Working · running tests".to_owned(),
        active_task_id: Some("task_01j9example0001".to_owned()),
        queue_depth: 2,
        worker_thread_id: Some("thr_01j9workerthread01".to_owned()),
        worktree: Some("wt/builder-wire-budgets".to_owned()),
        owned_paths: vec![
            "crates/orbyn-contracts/tests/".to_owned(),
            "crates/orbyn-contracts/src/crew/".to_owned(),
        ],
        context_percent: Some(42),
        active_tool_calls: vec![
            BotToolCallSummary {
                id: "call_1".to_owned(),
                kind: BotToolCallKind::Read,
                label: "Read channel.rs".to_owned(),
                running: false,
            },
            BotToolCallSummary {
                id: "call_2".to_owned(),
                kind: BotToolCallKind::Run,
                label: "cargo test -p orbyn-contracts".to_owned(),
                running: true,
            },
        ],
        last_error: None,
        last_summary: Some("Added wire payload budget checks for hot DTOs.".to_owned()),
        subagents: Some(FlowSubagents::Reported),
        helpers: vec![FlowSubagentRow {
            title: "Verify DTO field budgets".to_owned(),
            engine: "codex".to_owned(),
            state: Some("running".to_owned()),
            tokens: Some(FlowNodeTokens {
                input: 12_400,
                output: 1_850,
                cached: Some(6_200),
                total: Some(14_250),
                unit: "tokens".to_owned(),
            }),
            source: Some(FlowSubagentSource::Native),
            scope: Some(FlowSubagentScope::Attempt),
        }],
        attempt_id: Some("task_01j9example0001".to_owned()),
        attempt_number: Some(1),
        started_at: Some("2026-12-21T10:00:00Z".to_owned()),
        ended_at: None,
        workspace: Some(SessionWorkspaceLease {
            workspace_id: "ws:code:bot_builder".to_owned(),
            mode: SessionWorkspaceMode::Code,
            generation: 1,
            checkout: Some("wt/builder-wire-budgets".to_owned()),
            profile_id: None,
            preview_tab_id: None,
            expires_at: None,
            policy_revision: None,
        }),
    };
    let representative_val = serde_json::to_value(&representative).unwrap();
    assert_eq!(
        representative_val.get("face_style"),
        Some(&serde_json::json!("mochi"))
    );
    assert_budget(
        "DelegatedBotSummary (representative)",
        &representative,
        MAX_FIELDS,
        MAX_BYTES,
    );

    let minimal = DelegatedBotSummary {
        thread_id: "thr_1".to_owned(),
        bot_id: "builder".to_owned(),
        bot_name: "Builder".to_owned(),
        role: CrewBotRole::Builder,
        face_shape: BotFaceShape::Circle,
        face_style: BotFaceStyle::Mochi,
        face_color: "#2563eb".to_owned(),
        state: BotSessionState::Dormant,
        status_label: "Idle".to_owned(),
        active_task_id: None,
        queue_depth: 0,
        worker_thread_id: None,
        worktree: None,
        owned_paths: Vec::new(),
        context_percent: None,
        active_tool_calls: Vec::new(),
        last_error: None,
        last_summary: None,
        subagents: None,
        helpers: Vec::new(),
        attempt_id: None,
        attempt_number: None,
        started_at: None,
        ended_at: None,
        workspace: None,
    };
    let minimal_val = serde_json::to_value(&minimal).unwrap();
    let minimal_obj = minimal_val.as_object().unwrap();
    assert!(
        !minimal_obj.contains_key("subagents"),
        "subagents must be omitted when None"
    );
    assert!(
        !minimal_obj.contains_key("helpers"),
        "helpers must be omitted when empty"
    );
    for key in [
        "attempt_id",
        "attempt_number",
        "started_at",
        "ended_at",
        "workspace",
    ] {
        assert!(
            !minimal_obj.contains_key(key),
            "{key} must be omitted when None"
        );
    }
    assert_budget(
        "DelegatedBotSummary (minimal)",
        &minimal,
        MAX_FIELDS - 7,
        1024,
    );

    let styled = DelegatedBotSummary {
        face_style: BotFaceStyle::BabyBoss,
        ..representative
    };
    let styled_val = serde_json::to_value(&styled).unwrap();
    assert_eq!(
        styled_val.get("face_style"),
        Some(&serde_json::json!("baby_boss"))
    );
    assert_budget(
        "DelegatedBotSummary (non-default face_style)",
        &styled,
        MAX_FIELDS,
        MAX_BYTES,
    );
}

#[test]
fn flow_map_stays_within_wire_budget() {
    // Pinned to the current 6 top-level fields on `FlowMap` and 22 on `FlowNode`.
    // 8 KiB accommodates a lead + several active workers, edges, and engine rows.
    const MAX_MAP_FIELDS: usize = 6;
    const MAX_NODE_FIELDS: usize = 22;
    const MAX_MAP_BYTES: usize = 8192;

    let lead = FlowNode {
        member: "lead".to_owned(),
        role: FlowRole::Lead,
        task: None,
        engine: "claude".to_owned(),
        model: Some("claude-sonnet-4-5".to_owned()),
        effort: Some("medium".to_owned()),
        state: None,
        quiet: FlowQuiet::Active,
        branch: None,
        working: None,
        engine_status: FlowEngineStatus::Ready,
        subagents: FlowSubagents::Reported,
        outcome: "Coordinate wire payload budget tests".to_owned(),
        lease: Vec::new(),
        read_only: true,
        unread: 0,
        started_by: None,
        created_at: Some("2026-12-14T03:00:00Z".to_owned()),
        updated_at: Some("2026-12-14T03:15:00Z".to_owned()),
        tokens: None,
        subagent_rows: Vec::new(),
        message_delivery: None,
    };

    let worker = |name: &str, task: &str, engine: &str, working: FlowWorking| FlowNode {
        member: name.to_owned(),
        role: FlowRole::Worker,
        task: Some(task.to_owned()),
        engine: engine.to_owned(),
        model: Some("gpt-5.4".to_owned()),
        effort: Some("high".to_owned()),
        state: Some("running".to_owned()),
        quiet: FlowQuiet::Active,
        branch: Some(format!("crew/{name}")),
        working: Some(working),
        engine_status: FlowEngineStatus::Ready,
        subagents: FlowSubagents::Reported,
        outcome: "Add bounded wire contract assertions".to_owned(),
        lease: vec![
            "crates/orbyn-contracts/tests/**".to_owned(),
            "crates/orbyn-contracts/src/**".to_owned(),
        ],
        read_only: false,
        unread: 1,
        started_by: Some("lead".to_owned()),
        created_at: Some("2026-12-14T03:01:00Z".to_owned()),
        updated_at: Some("2026-12-14T03:14:00Z".to_owned()),
        tokens: Some(FlowNodeTokens {
            input: 24_000,
            output: 3_100,
            cached: Some(12_000),
            total: Some(27_100),
            unit: "tokens".to_owned(),
        }),
        subagent_rows: vec![FlowSubagentRow {
            title: "Inspect DTO definitions".to_owned(),
            engine: engine.to_owned(),
            state: Some("completed".to_owned()),
            tokens: None,
            source: Some(FlowSubagentSource::Crew),
            scope: Some(FlowSubagentScope::Attempt),
        }],
        message_delivery: Some(FlowDeliveryMode::Live),
    };

    let representative = FlowMap {
        crew: "crew_01j9example0001".to_owned(),
        idle: false,
        nodes: vec![
            lead.clone(),
            worker("builder-1", "task_01", "codex", FlowWorking::Running),
            worker("reviewer-1", "task_02", "claude", FlowWorking::Verifying),
            worker("tester-1", "task_03", "codex", FlowWorking::Running),
        ],
        edges: vec![
            FlowEdge {
                from: "lead".to_owned(),
                to: "builder-1".to_owned(),
                kind: "instruction".to_owned(),
                label: "an instruction".to_owned(),
                count: 3,
                delivery: Some(FlowDeliveryMode::Live),
            },
            FlowEdge {
                from: "builder-1".to_owned(),
                to: "reviewer-1".to_owned(),
                kind: "handoff".to_owned(),
                label: "a handoff".to_owned(),
                count: 1,
                delivery: Some(FlowDeliveryMode::NextTurn),
            },
        ],
        engines: vec![
            FlowEngineRow {
                engine: "claude".to_owned(),
                status: FlowEngineStatus::Ready,
            },
            FlowEngineRow {
                engine: "codex".to_owned(),
                status: FlowEngineStatus::Ready,
            },
        ],
        truncated: false,
    };

    assert_budget(
        "FlowMap (representative)",
        &representative,
        MAX_MAP_FIELDS,
        MAX_MAP_BYTES,
    );
    assert_budget(
        "FlowNode (worker with subagent_rows)",
        &representative.nodes[1],
        MAX_NODE_FIELDS,
        2048,
    );

    // Lead node has empty `subagent_rows` which must be omitted via `skip_serializing_if`.
    let lead_val = serde_json::to_value(&lead).unwrap();
    let lead_obj = lead_val.as_object().unwrap();
    assert!(
        !lead_obj.contains_key("subagent_rows"),
        "FlowNode.subagent_rows must be omitted when empty"
    );
    assert_budget("FlowNode (minimal lead)", &lead, MAX_NODE_FIELDS - 1, 1024);

    let minimal_map = FlowMap {
        crew: "crew_empty".to_owned(),
        idle: true,
        nodes: Vec::new(),
        edges: Vec::new(),
        engines: Vec::new(),
        truncated: false,
    };
    assert_budget("FlowMap (minimal)", &minimal_map, MAX_MAP_FIELDS, 256);
}

#[test]
fn crew_dashboard_stays_within_wire_budget_including_documented_caps() {
    // Pinned to the current 18 top-level fields on `CrewDashboard`.
    const MAX_FIELDS: usize = 18;
    const MAX_REPRESENTATIVE_BYTES: usize = 4096;
    // Full documented caps (`weeks <= 14`, `engines <= 12`, `areas <= 50`,
    // `reverts <= 20`, `recent <= 20`, `truncated: true`) must stay <= 24 KiB.
    const MAX_CAPPED_BYTES: usize = 24_576;

    let representative = CrewDashboard {
        project: "proj_01j9example0001".to_owned(),
        days: 60,
        as_of: 1_797_220_000,
        min_rate_sample: 5,
        min_median_sample: 5,
        merges: 18,
        unaided: 14,
        reverted: 1,
        reverted_auto: 0,
        reverted_by_person: 1,
        cycle: Some(CrewDashboardCycle {
            median_s: Some(920),
            p90_s: Some(2_400),
            fastest_s: Some(210),
            slowest_s: Some(3_900),
        }),
        weeks: vec![
            CrewDashboardWeek {
                start: 1_796_000_000,
                merges: 9,
                unaided: 7,
                reverted: 0,
            },
            CrewDashboardWeek {
                start: 1_796_604_800,
                merges: 9,
                unaided: 7,
                reverted: 1,
            },
        ],
        engines: vec![CrewDashboardEngine {
            name: "codex".to_owned(),
            model: Some("gpt-5.4".to_owned()),
            merges: 18,
            unaided: 14,
            reverted: 1,
            cost: Some(CrewDashboardCost {
                unit: "tokens".to_owned(),
                amount: 1_420_000,
            }),
        }],
        areas: vec![CrewDashboardArea {
            name: "crates/orbyn-contracts".to_owned(),
            merges: 10,
            unaided: 8,
            reverted: 0,
        }],
        reverts: vec![CrewDashboardRevert {
            title: "Revert experimental cache key".to_owned(),
            at: 1_797_100_000,
            by: CrewRevertBy::Person,
            certain: Some(true),
        }],
        recent: vec![CrewDashboardRecent {
            title: "Add wire payload budget regression tests".to_owned(),
            engine: "codex".to_owned(),
            at: 1_797_210_000,
            needed: CrewNeeded::Nothing,
            checks: CrewChecks::Passed,
        }],
        live: CrewDashboardLive {
            needs_you: vec![CrewDashboardWaiting {
                kind: NeedsYouKind::MergeWaiting,
                count: 2,
            }],
            working: vec![CrewDashboardWorking {
                why: FlowWorking::Running,
                count: 3,
            }],
            idle: false,
            truncated: false,
        },
        truncated: false,
    };
    assert_budget(
        "CrewDashboard (representative)",
        &representative,
        MAX_FIELDS,
        MAX_REPRESENTATIVE_BYTES,
    );

    // Documented list caps from `crates/orbyn-contracts/src/crew_dashboard.rs`.
    let capped = CrewDashboard {
        project: "proj_01j9capped00001".to_owned(),
        days: 90,
        as_of: 1_797_220_000,
        min_rate_sample: 5,
        min_median_sample: 5,
        merges: 250,
        unaided: 210,
        reverted: 25,
        reverted_auto: 10,
        reverted_by_person: 15,
        cycle: representative.cycle.clone(),
        weeks: (0..14)
            .map(|i| CrewDashboardWeek {
                start: 1_790_000_000 + i * 604_800,
                merges: 18,
                unaided: 15,
                reverted: 1,
            })
            .collect(),
        engines: (0..12)
            .map(|i| CrewDashboardEngine {
                name: format!("engine-{i:02}"),
                model: Some(format!("model-series-{i:02}")),
                merges: 20,
                unaided: 17,
                reverted: 2,
                cost: Some(CrewDashboardCost {
                    unit: "tokens".to_owned(),
                    amount: 500_000 + i as u64 * 10_000,
                }),
            })
            .collect(),
        areas: (0..50)
            .map(|i| CrewDashboardArea {
                name: format!("crates/area-{i:02}"),
                merges: 5,
                unaided: 4,
                reverted: 0,
            })
            .collect(),
        reverts: (0..20)
            .map(|i| CrewDashboardRevert {
                title: format!("Revert brief outcome #{i:02}: rollback migration step"),
                at: 1_797_000_000 + i * 3_600,
                by: if i % 2 == 0 {
                    CrewRevertBy::Auto
                } else {
                    CrewRevertBy::Person
                },
                certain: Some(true),
            })
            .collect(),
        recent: (0..20)
            .map(|i| CrewDashboardRecent {
                title: format!("Recent merge outcome #{i:02}: tighten contract checks"),
                engine: "codex".to_owned(),
                at: 1_797_100_000 + i * 1_800,
                needed: CrewNeeded::Nothing,
                checks: CrewChecks::Passed,
            })
            .collect(),
        live: representative.live.clone(),
        truncated: true,
    };
    assert_eq!(capped.weeks.len(), 14);
    assert_eq!(capped.engines.len(), 12);
    assert_eq!(capped.areas.len(), 50);
    assert_eq!(capped.reverts.len(), 20);
    assert_eq!(capped.recent.len(), 20);
    assert!(capped.truncated);
    assert_budget(
        "CrewDashboard (documented caps)",
        &capped,
        MAX_FIELDS,
        MAX_CAPPED_BYTES,
    );

    let minimal = CrewDashboard {
        project: "proj_empty".to_owned(),
        days: 60,
        as_of: 1_797_220_000,
        min_rate_sample: 5,
        min_median_sample: 5,
        merges: 0,
        unaided: 0,
        reverted: 0,
        reverted_auto: 0,
        reverted_by_person: 0,
        cycle: None,
        weeks: Vec::new(),
        engines: Vec::new(),
        areas: Vec::new(),
        reverts: Vec::new(),
        recent: Vec::new(),
        live: CrewDashboardLive {
            needs_you: Vec::new(),
            working: Vec::new(),
            idle: false,
            truncated: false,
        },
        truncated: false,
    };
    assert_budget("CrewDashboard (minimal)", &minimal, MAX_FIELDS, 512);
}
