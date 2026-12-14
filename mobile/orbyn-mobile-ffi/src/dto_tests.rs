use orbyn_contracts::{
    ActionKind, Approval, ApprovalState, BotEffort, BotFaceShape, BotSessionState, CrewBotRole,
    DelegatedBotSummary, FileDiff, FlowSubagentRow, Run, RunState, SessionPlan, SessionPlanState,
    SessionPlanStep, Thread, ThreadBotsResponse, ThreadChannelHandoff, ThreadChannelState,
};
use serde_json::json;
use std::collections::BTreeMap;

use crate::dto::{
    MobileActionKind, MobileApprovalState, MobileBotState, project_approval, project_bot_state,
    project_diff_summary, project_session_plan, project_team_strip_with_handoff,
    project_thread_summary,
};

fn sample_bot(
    id: &str,
    role: CrewBotRole,
    state: BotSessionState,
    label: &str,
) -> DelegatedBotSummary {
    DelegatedBotSummary {
        thread_id: "t-1".to_owned(),
        bot_id: id.to_owned(),
        bot_name: id.to_owned(),
        role,
        face_shape: BotFaceShape::Circle,
        face_color: "#22aa88".to_owned(),
        state,
        status_label: label.to_owned(),
        active_task_id: Some("task-1".to_owned()),
        queue_depth: 0,
        worker_thread_id: None,
        worktree: None,
        owned_paths: Vec::new(),
        context_percent: Some(42),
        active_tool_calls: Vec::new(),
        last_error: None,
        last_summary: None,
        subagents: None,
        helpers: Vec::new(),
    }
}

#[test]
fn maps_bot_session_states_and_role_specific_execution() {
    assert_eq!(
        MobileBotState::from(BotSessionState::Dormant),
        MobileBotState::Idle
    );
    assert_eq!(
        MobileBotState::from(BotSessionState::Acquiring),
        MobileBotState::Thinking
    );
    assert_eq!(
        MobileBotState::from(BotSessionState::Executing),
        MobileBotState::Coding
    );
    assert_eq!(
        MobileBotState::from(BotSessionState::Paused),
        MobileBotState::Waiting
    );
    assert_eq!(
        MobileBotState::from(BotSessionState::Retired),
        MobileBotState::Done
    );

    let reviewer = sample_bot("rev", CrewBotRole::Reviewer, BotSessionState::Executing, "");
    assert_eq!(project_bot_state(&reviewer), MobileBotState::Reviewing);

    let mut failed = sample_bot("bld", CrewBotRole::Builder, BotSessionState::Dormant, "");
    failed.last_error = Some("exit 1".to_owned());
    assert_eq!(project_bot_state(&failed), MobileBotState::Failed);

    let mut settled_done = sample_bot(
        "bld",
        CrewBotRole::Builder,
        BotSessionState::Dormant,
        "Done",
    );
    settled_done.last_error = Some("stale error".to_owned());
    assert_eq!(project_bot_state(&settled_done), MobileBotState::Done);
}

#[test]
fn projects_team_strip_with_helpers_and_handoff() {
    let mut bld = sample_bot(
        "builder",
        CrewBotRole::Builder,
        BotSessionState::Executing,
        "Writing tests",
    );
    bld.helpers.push(FlowSubagentRow {
        title: "helper-1".to_owned(),
        engine: "codex".to_owned(),
        state: Some("running".to_owned()),
        tokens: None,
        source: None,
        scope: None,
    });
    let resp = ThreadBotsResponse {
        thread_id: "t-1".to_owned(),
        state: ThreadChannelState::Dispatched,
        bots: vec![bld],
        goal: None,
    };
    let handoff = ThreadChannelHandoff {
        task_id: "task-9".to_owned(),
        sender_bot_id: "builder".to_owned(),
        recipient_bot_id: "reviewer".to_owned(),
    };
    let strip = project_team_strip_with_handoff(&resp, Some(&handoff));
    assert_eq!(strip.channel_state, "dispatched");
    assert_eq!(strip.bots.len(), 1);
    assert_eq!(strip.bots[0].state, MobileBotState::Coding);
    assert_eq!(strip.handoffs.len(), 2);
    assert_eq!(strip.handoffs[1].to_bot_id, "reviewer");
}

#[test]
fn projects_session_plan_progress_and_empty_plan() {
    let empty = project_session_plan(&SessionPlanState {
        revision: 0,
        plan: None,
    });
    assert!(!empty.has_plan);
    assert_eq!(empty.progress_percent, 0);

    let state = SessionPlanState {
        revision: 3,
        plan: Some(SessionPlan {
            id: "plan-1".to_owned(),
            title: "Ship mobile FFI".to_owned(),
            markdown: "- step 1".to_owned(),
            constraints: "no unsafe".to_owned(),
            steps: vec![
                SessionPlanStep {
                    id: "s1".to_owned(),
                    title: "Config".to_owned(),
                    completed: true,
                    ..SessionPlanStep::default()
                },
                SessionPlanStep {
                    id: "s2".to_owned(),
                    title: "Client".to_owned(),
                    completed: false,
                    status: Some("in_progress".to_owned()),
                    owner_bot: Some("builder".to_owned()),
                    ..SessionPlanStep::default()
                },
                SessionPlanStep {
                    id: "s3".to_owned(),
                    title: "Verify".to_owned(),
                    completed: false,
                    status: Some("completed".to_owned()),
                    ..SessionPlanStep::default()
                },
            ],
        }),
    };

    let view = project_session_plan(&state);
    assert!(view.has_plan);
    assert_eq!(view.completed_steps, 2);
    assert_eq!(view.total_steps, 3);
    assert_eq!(view.progress_percent, 66);
    assert_eq!(view.steps[1].owner_bot.as_deref(), Some("builder"));
}

#[test]
fn projects_diff_summary_approval_and_thread() {
    let diffs = vec![
        FileDiff {
            path: "a.rs".to_owned(),
            status: "modified".to_owned(),
            additions: 12,
            deletions: 3,
            patch: "@@".to_owned(),
            hunk_staging: Vec::new(),
            repo_id: None,
        },
        FileDiff {
            path: "b.rs".to_owned(),
            status: "added".to_owned(),
            additions: 20,
            deletions: 0,
            patch: "@@".to_owned(),
            hunk_staging: Vec::new(),
            repo_id: Some("repo-2".to_owned()),
        },
    ];
    let diff_summary = project_diff_summary(&diffs);
    assert_eq!(diff_summary.file_count, 2);
    assert_eq!(diff_summary.total_additions, 32);
    assert_eq!(diff_summary.total_deletions, 3);
    assert_eq!(diff_summary.files[1].repo_id.as_deref(), Some("repo-2"));

    let approval = Approval {
        id: "app-1".to_owned(),
        thread_id: "t-1".to_owned(),
        run_id: "r-1".to_owned(),
        kind: ActionKind::Command,
        summary: "cargo test".to_owned(),
        detail: json!({"cmd":"cargo test"}),
        state: ApprovalState::Pending,
        decided_by: None,
        decided_at: None,
        created_at: "2026-12-14T00:00:00Z".to_owned(),
        via: None,
    };
    let card = project_approval(&approval);
    assert_eq!(card.kind, MobileActionKind::Command);
    assert_eq!(card.state, MobileApprovalState::Pending);
    assert!(card.detail_json.contains("cargo test"));

    let thread = Thread {
        id: "t-1".to_owned(),
        project_id: "p-1".to_owned(),
        title: "Mobile FFI".to_owned(),
        engine: "codex".to_owned(),
        model: Some("gpt-5".to_owned()),
        cwd: "/tmp/proj".to_owned(),
        worktree: None,
        skill_profile: None,
        active_run: Some(Run {
            id: "r-1".to_owned(),
            thread_id: "t-1".to_owned(),
            state: RunState::Running,
            error: None,
            started_at: "2026-12-14T00:00:00Z".to_owned(),
            ended_at: None,
        }),
        last_run_state: Some(RunState::Running),
        created_at: "2026-12-14T00:00:00Z".to_owned(),
        updated_at: "2026-12-14T00:01:00Z".to_owned(),
        lifecycle: None,
        effort: None,
        options: BTreeMap::new(),
        goal: None,
        scratch: false,
        project_removed: false,
        removed_project_name: None,
        source: None,
        imported_at: None,
        profile_application: None,
    };
    let summary = project_thread_summary(&thread);
    assert!(summary.is_running);
    assert_eq!(summary.active_run_state.as_deref(), Some("running"));

    let _unused = BotEffort::Default;
}
