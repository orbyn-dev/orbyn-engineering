use super::super::args::run_env;
use super::super::events::StreamMapper;
use super::*;
use crate::agents::driver::RunKind;
use orbyn_contracts::{AgUiEvent, ThreadUsage};

/// The task-tool flag is a person's opt-in: off sets nothing, a confined run gets
/// nothing, and a value the person already set is left alone, `0` included.
#[test]
fn the_task_tools_flag_is_set_only_for_an_opted_in_unconfined_run() {
    use std::ffi::OsStr;
    let on = [("CLAUDE_CODE_ENABLE_TODO_TOOLS", "1")];
    assert!(run_env(false, false, None).is_empty());
    assert_eq!(run_env(true, false, None), on);
    assert!(run_env(true, true, None).is_empty());
    assert!(run_env(true, false, Some(OsStr::new("0"))).is_empty());
    assert!(run_env(true, false, Some(OsStr::new("1"))).is_empty());
}

#[test]
fn system_status_maps_compacting_and_compaction_failures() {
    let mut mapper = StreamMapper::default();

    let compacting = mapper.on_frame(&json!({
        "type": "system",
        "subtype": "status",
        "status": "compacting",
    }));
    assert!(matches!(
        &compacting[..],
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compacting" && *value == json!({ "trigger": "auto" })
    ));

    // Non-compacting status like "requesting" emits nothing.
    assert!(
        mapper
            .on_frame(&json!({
                "type": "system",
                "subtype": "status",
                "status": "requesting",
                "compact_result": "failed",
            }))
            .is_empty()
    );

    // Non-failure compact_result emits nothing.
    assert!(
        mapper
            .on_frame(&json!({
                "type": "system",
                "subtype": "status",
                "status": null,
                "compact_result": { "status": "completed", "message": "Compacted without errors" },
            }))
            .is_empty()
    );

    // String compact_result failure and interruption.
    let interrupted = mapper.on_frame(&json!({
        "type": "system",
        "subtype": "status",
        "status": null,
        "compact_result": "interrupted",
    }));
    assert!(matches!(
        &interrupted[..],
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compaction_failed"
                && *value == json!({
                    "trigger": "auto",
                    "message": "interrupted",
                    "cancelled": true,
                })
    ));

    // Object compact_result with error / status / message.
    let failed = mapper.on_frame(&json!({
        "type": "system",
        "subtype": "status",
        "compact_result": {
            "status": "failed",
            "message": "Compaction failed due to API error",
        },
    }));
    assert!(matches!(
        &failed[..],
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compaction_failed"
                && *value == json!({
                    "trigger": "auto",
                    "message": "Compaction failed due to API error",
                    "cancelled": false,
                })
    ));

    let errored = mapper.on_frame(&json!({
        "type": "system",
        "subtype": "status",
        "status": null,
        "compact_result": { "error": "rate limit" },
    }));
    assert!(matches!(
        &errored[..],
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compaction_failed"
                && *value == json!({
                    "trigger": "auto",
                    "message": "rate limit",
                    "cancelled": false,
                })
    ));
}

#[test]
fn compact_boundary_emits_metadata_and_tracks_post_compact_usage() {
    let mut mapper = StreamMapper::default();

    let boundary = mapper.on_frame(&json!({
        "type": "system",
        "subtype": "compact_boundary",
        "compact_metadata": {
            "trigger": "manual",
            "pre_tokens": 120000,
            "post_tokens": 4500,
            // Captured real shape (Claude Code 2.1.351 / Agent SDK 0.3.321): duration and
            // kept-message UUIDs only. There is no covered-history count or covered tokens;
            // kept UUIDs are not covered history and must never be mined into one.
            "duration_ms": 1234,
            "preserved_segment": {
                "head_uuid": "head-uuid",
                "anchor_uuid": "anchor-uuid",
                "tail_uuid": "tail-uuid",
            },
            "preserved_messages": { "anchor_uuid": "anchor-uuid", "uuids": ["kept-1", "kept-2"] },
        },
    }));
    assert!(matches!(
        &boundary[..],
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compacted"
                && *value == json!({
                    "trigger": "manual",
                    "beforeTokens": 120000,
                    "afterTokens": 4500,
                })
    ));

    // With no post-compaction assistant usage, result emits cumulative billing usage
    // followed by a compacted post-compact snapshot.
    let done = mapper.on_frame(&json!({
        "type": "result",
        "subtype": "success",
        "is_error": false,
        "usage": { "input_tokens": 100000, "output_tokens": 20000 },
        "modelUsage": {
            "claude-sonnet-4-6": { "contextWindow": 200000 },
        },
    }));
    let usages: Vec<&ThreadUsage> = done
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Usage(usage) => Some(usage),
            _ => None,
        })
        .collect();
    assert_eq!(usages.len(), 2, "{usages:?}");
    assert_eq!(usages[0].total_tokens, Some(120_000));
    assert_eq!(usages[0].context_window, Some(200_000));
    assert_eq!(usages[1].total_tokens, Some(4500));
    assert_eq!(usages[1].context_window, Some(200_000));
    assert_eq!(
        usages[1].raw,
        json!({ "compacted": true, "afterTokens": 4500 })
    );
    assert!(!mapper.compacted_this_turn);

    // Mid-turn auto compaction: a subsequent assistant frame updates post_compact_step_tokens.
    let auto_boundary = mapper.on_frame(&json!({
        "type": "system",
        "subtype": "compact_boundary",
        "compact_metadata": {
            "pre_tokens": 160000,
            "post_tokens": 12000,
        },
    }));
    assert!(matches!(
        &auto_boundary[..],
        [EngineEvent::Agui(AgUiEvent::Custom { name, value })]
            if name == "context.compacted"
                && value["trigger"] == "auto"
                && value["beforeTokens"] == 160000
                && value["afterTokens"] == 12000
    ));
    mapper.on_frame(&json!({
        "type": "assistant",
        "message": {
            "content": [{ "type": "text", "text": "Continuing." }],
            "usage": {
                "input_tokens": 10,
                "cache_read_input_tokens": 14000,
                "cache_creation_input_tokens": 1000,
                "output_tokens": 200,
            },
        },
    }));
    let done_after_step = mapper.on_frame(&json!({
        "type": "result",
        "subtype": "success",
        "is_error": false,
        "usage": { "input_tokens": 175000, "output_tokens": 5000 },
        "modelUsage": {
            "claude-haiku-4-5": { "contextWindow": 200000 },
            "claude-sonnet-4-6": { "contextWindow": 1000000 },
        },
    }));
    let usages_after_step: Vec<&ThreadUsage> = done_after_step
        .iter()
        .filter_map(|event| match event {
            EngineEvent::Usage(usage) => Some(usage),
            _ => None,
        })
        .collect();
    assert_eq!(usages_after_step.len(), 2, "{usages_after_step:?}");
    assert_eq!(usages_after_step[0].total_tokens, Some(180_000));
    assert_eq!(usages_after_step[0].context_window, Some(1_000_000));
    assert_eq!(usages_after_step[1].total_tokens, Some(15_210));
    assert_eq!(usages_after_step[1].context_window, Some(1_000_000));
    assert_eq!(
        usages_after_step[1].raw,
        json!({ "compacted": true, "afterTokens": 15_210 })
    );

    // Leftover result arm also resets compaction state so it cannot leak into the prompt turn.
    let mut leftover_mapper = StreamMapper::answering("prompt-1");
    leftover_mapper.leftover = true;
    leftover_mapper.on_frame(&json!({
        "type": "system",
        "subtype": "compact_boundary",
        "compact_metadata": { "post_tokens": 5000 },
    }));
    assert!(leftover_mapper.compacted_this_turn);
    leftover_mapper.on_frame(&json!({ "type": "result", "subtype": "success", "is_error": false }));
    assert!(!leftover_mapper.compacted_this_turn);
    assert_eq!(leftover_mapper.post_compact_tokens, None);
    assert_eq!(leftover_mapper.post_compact_step_tokens, None);
}

#[test]
fn local_command_stdout_compaction_noise_is_suppressed() {
    let mut mapper = StreamMapper::default();
    let suppressed = mapper.on_frame(&json!({
        "type": "assistant",
        "message": {
            "content": [{
                "type": "text",
                "text": "<local-command-stdout>Compacted (ctrl+o to see full summary)</local-command-stdout>",
            }],
        },
    }));
    assert!(suppressed.is_empty());

    let user_noise = mapper.on_frame(&json!({
        "type": "user",
        "message": {
            "role": "user",
            "content": [{
                "type": "text",
                "text": "<local-command-stdout>Compacted</local-command-stdout>",
            }],
        },
    }));
    assert!(user_noise.is_empty());

    let normal = mapper.on_frame(&json!({
        "type": "assistant",
        "message": {
            "content": [{ "type": "text", "text": "Real reply" }],
        },
    }));
    assert_eq!(normal.len(), 3);
}

#[test]
fn result_extracts_max_positive_context_window_from_model_usage() {
    let mut mapper = StreamMapper::default();
    let events = mapper.on_frame(&json!({
        "type": "result",
        "subtype": "success",
        "is_error": false,
        "usage": { "input_tokens": 10, "output_tokens": 5 },
        "modelUsage": {
            "zero-model": { "contextWindow": 0 },
            "small-model": { "contextWindow": 200000 },
            "large-model": { "contextWindow": 1000000 },
        },
    }));
    assert!(events.iter().any(|event| matches!(
        event,
        EngineEvent::Usage(usage)
            if usage.total_tokens == Some(15) && usage.context_window == Some(1000000)
    )));
}

fn context_argument(spec: &RunSpec) -> (&'static str, String) {
    if cfg!(windows) {
        (
            "--append-system-prompt-file",
            spec.run_dir
                .join(super::super::args::CONTEXT_FILE)
                .to_string_lossy()
                .into_owned(),
        )
    } else {
        ("--append-system-prompt", spec.context.clone())
    }
}

#[test]
fn every_run_kind_preserves_context_via_append_system_prompt_on_claude_cli() {
    use crate::agents::driver::GoalAction;

    let mut goal = spec();
    goal.kind = RunKind::Goal(GoalAction::Set("ship the fix".into()));
    goal.user_prompt = "/goal ship the fix".into();
    goal.context = "<orbyn_context>\n<chief_of_staff_coordinator>Delegate via crew_delegate.</chief_of_staff_coordinator>\n</orbyn_context>".into();
    goal.prompt = format!("{}\n\n{}", goal.context, goal.user_prompt);

    let args: Vec<String> = run_args(&goal, Path::new("/tmp/mcp.json"))
        .into_iter()
        .map(|arg| arg.into_string().unwrap())
        .collect();
    let (flag, expected) = context_argument(&goal);
    let idx = args
        .iter()
        .position(|arg| arg == flag)
        .expect("Goal turn must pass context");
    assert_eq!(args[idx + 1], expected);

    // Ordinary turns use the same system-prompt channel as SDK turns, leaving stdin bare.
    let mut turn = goal.clone();
    turn.kind = RunKind::Turn;
    let turn_args: Vec<String> = run_args(&turn, Path::new("/tmp/mcp.json"))
        .into_iter()
        .map(|arg| arg.into_string().unwrap())
        .collect();
    let idx = turn_args
        .iter()
        .position(|arg| arg == flag)
        .expect("Turn must pass context");
    assert_eq!(turn_args[idx + 1], expected);

    // Compaction uses the same channel; empty context never adds a flag.
    let mut compact = goal.clone();
    compact.kind = RunKind::Compact;
    let compact_args: Vec<String> = run_args(&compact, Path::new("/tmp/mcp.json"))
        .into_iter()
        .map(|arg| arg.into_string().unwrap())
        .collect();
    let idx = compact_args
        .iter()
        .position(|arg| arg == flag)
        .expect("Compaction must pass context");
    assert_eq!(compact_args[idx + 1], expected);

    for args in [&args, &turn_args, &compact_args] {
        let other = if cfg!(windows) {
            "--append-system-prompt"
        } else {
            "--append-system-prompt-file"
        };
        assert!(!args.iter().any(|arg| arg == other));
        let snapshot = args
            .iter()
            .position(|arg| arg == "--system-prompt-snapshot")
            .expect("every run disables Claude's system-prompt snapshot");
        assert_eq!(args[snapshot + 1], "off");
    }
    let mut blank_goal = goal;
    blank_goal.context = "   ".into();
    let blank_args = run_args(&blank_goal, Path::new("/tmp/mcp.json"));
    assert!(
        !blank_args
            .iter()
            .any(|arg| arg == "--append-system-prompt" || arg == "--append-system-prompt-file")
    );
}
