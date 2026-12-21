use orbyn_contracts::{
    AgUiEvent, ContextHandoffStrategy, HistoricalItemKind, ProviderThreadSessionWatermark,
    ThreadEvent,
};

use super::*;

fn sample_watermark(
    thread_id: &str,
    engine: &str,
    seq: i64,
    session: Option<&str>,
) -> ProviderThreadSessionWatermark {
    ProviderThreadSessionWatermark {
        thread_id: thread_id.to_owned(),
        engine: engine.to_owned(),
        engine_session: session.map(str::to_owned),
        last_seen_run_ordinal: 1,
        last_seen_seq: seq,
        last_used_tokens: None,
        last_max_tokens: None,
        auto_compact_threshold: None,
        updated_at: "2026-12-21T00:00:00Z".into(),
    }
}

fn base_input(family: &str) -> TransitionInput {
    TransitionInput {
        thread_id: "t-1".into(),
        source_engine: Some(family.into()),
        target_engine: family.into(),
        target_family: family.into(),
        current_session: Some("sess-1".into()),
        has_warm_process: false,
        previous_model: Some(Some("model-a".into())),
        target_model: Some("model-a".into()),
        pending_handoff: None,
        target_watermark: None,
        current_through_seq: 10,
        is_retry: false,
        session_lost: false,
        is_compact: false,
        require_resume: false,
        capabilities: ProviderTransitionCapabilities::for_family(family),
    }
}

#[test]
fn capabilities_match_each_supported_provider_family() {
    let codex = ProviderTransitionCapabilities::for_family("codex");
    assert!(!codex.supports_in_session_model_switch);
    assert!(codex.supports_resume);
    assert!(codex.supports_native_history_replay);

    for family in ["claude", "deepseek", "gemini", "opencode", "acp"] {
        let caps = ProviderTransitionCapabilities::for_family(family);
        assert!(caps.supports_in_session_model_switch, "{family}");
        assert!(caps.supports_resume, "{family}");
        assert!(!caps.supports_native_history_replay, "{family}");
    }
}

#[test]
fn transition_policy_covers_reuse_switch_resume_handoff_and_reject_across_providers() {
    for family in ["codex", "claude", "deepseek", "gemini", "opencode", "acp"] {
        // Reuse when warm process is available and model is unchanged.
        let mut warm = base_input(family);
        warm.has_warm_process = true;
        assert_eq!(
            decide_session_transition(&warm),
            ProviderSessionTransition::Reuse,
            "{family} warm reuse"
        );

        // RestartAndResume when no warm process is available and model is unchanged.
        let resume = base_input(family);
        assert_eq!(
            decide_session_transition(&resume),
            ProviderSessionTransition::RestartAndResume {
                engine_session: "sess-1".into(),
            },
            "{family} restart and resume"
        );

        // Model change: Codex rotates via CreateWithHandoff; others switch in-session.
        let mut model_switch = base_input(family);
        model_switch.target_model = Some("model-b".into());
        if family == "codex" {
            assert_eq!(
                decide_session_transition(&model_switch),
                ProviderSessionTransition::CreateWithHandoff {
                    strategy: ContextHandoffStrategy::FullThreadSummary,
                    delta_after_seq: None,
                },
                "codex model change rotates session"
            );
        } else {
            assert_eq!(
                decide_session_transition(&model_switch),
                ProviderSessionTransition::SwitchModelInSession {
                    target_model: Some("model-b".into()),
                },
                "{family} model change stays in session"
            );
        }

        // Switching to a fresh engine with no watermark uses FullThreadSummary.
        let mut no_watermark = base_input(family);
        no_watermark.source_engine = Some("other-engine".into());
        no_watermark.current_session = None;
        no_watermark.target_watermark = None;
        assert_eq!(
            decide_session_transition(&no_watermark),
            ProviderSessionTransition::CreateWithHandoff {
                strategy: ContextHandoffStrategy::FullThreadSummary,
                delta_after_seq: None,
            },
            "{family} no watermark uses full summary"
        );

        // Switching back to an engine with an older watermark uses DeltaSinceTargetLastSeen.
        let mut delta = base_input(family);
        delta.source_engine = Some("other-engine".into());
        delta.current_session = None;
        delta.target_watermark = Some(sample_watermark("t-1", family, 6, Some("prior-sess")));
        delta.current_through_seq = 10;
        assert_eq!(
            decide_session_transition(&delta),
            ProviderSessionTransition::CreateWithHandoff {
                strategy: ContextHandoffStrategy::DeltaSinceTargetLastSeen,
                delta_after_seq: Some(6),
            },
            "{family} prior watermark uses delta"
        );

        // Switching back with no new events resumes prior session directly.
        let mut caught_up = base_input(family);
        caught_up.source_engine = Some("other-engine".into());
        caught_up.current_session = None;
        caught_up.target_watermark = Some(sample_watermark("t-1", family, 10, Some("prior-sess")));
        caught_up.current_through_seq = 10;
        assert_eq!(
            decide_session_transition(&caught_up),
            ProviderSessionTransition::RestartAndResume {
                engine_session: "prior-sess".into(),
            },
            "{family} caught up watermark resumes"
        );

        // Switching back with no saved engine_session or without resume must never use delta-only.
        let mut no_session = delta.clone();
        no_session.target_watermark = Some(sample_watermark("t-1", family, 6, None));
        assert_eq!(
            decide_session_transition(&no_session),
            ProviderSessionTransition::CreateWithHandoff {
                strategy: ContextHandoffStrategy::FullThreadSummary,
                delta_after_seq: None,
            },
            "{family} missing session falls back to full summary"
        );
        let mut non_resumable = delta.clone();
        non_resumable.capabilities.supports_resume = false;
        assert_eq!(
            decide_session_transition(&non_resumable),
            ProviderSessionTransition::CreateWithHandoff {
                strategy: ContextHandoffStrategy::FullThreadSummary,
                delta_after_seq: None,
            },
            "{family} non-resumable driver falls back to full summary"
        );
    }

    // Reject cases: empty fields, negative seq, mismatched watermark, retry engine switch, non-resumable require_resume.
    let mut empty_engine = base_input("codex");
    empty_engine.target_engine = "  ".into();
    assert!(matches!(
        decide_session_transition(&empty_engine),
        ProviderSessionTransition::Reject { .. }
    ));

    let mut negative_seq = base_input("claude");
    negative_seq.current_through_seq = -1;
    assert!(matches!(
        decide_session_transition(&negative_seq),
        ProviderSessionTransition::Reject { .. }
    ));

    let mut bad_wm = base_input("codex");
    bad_wm.target_watermark = Some(sample_watermark("other-thread", "codex", 3, None));
    assert!(matches!(
        decide_session_transition(&bad_wm),
        ProviderSessionTransition::Reject { .. }
    ));

    let mut retry_switch = base_input("deepseek");
    retry_switch.source_engine = Some("codex".into());
    retry_switch.is_retry = true;
    assert!(matches!(
        decide_session_transition(&retry_switch),
        ProviderSessionTransition::Reject { .. }
    ));

    let mut no_resume = base_input("terminal");
    no_resume.require_resume = true;
    assert!(matches!(
        decide_session_transition(&no_resume),
        ProviderSessionTransition::Reject { .. }
    ));
}

fn msg_events(
    thread_id: &str,
    run_id: &str,
    base_seq: i64,
    role: &str,
    text: &str,
) -> Vec<ThreadEvent> {
    let msg_id = format!("{run_id}-{role}");
    vec![
        ThreadEvent {
            thread_id: thread_id.into(),
            seq: base_seq,
            run_id: Some(run_id.into()),
            ts: "2026-12-21T00:00:01Z".into(),
            event: AgUiEvent::TextMessageStart {
                message_id: msg_id.clone(),
                role: role.into(),
            },
        },
        ThreadEvent {
            thread_id: thread_id.into(),
            seq: base_seq + 1,
            run_id: Some(run_id.into()),
            ts: "2026-12-21T00:00:02Z".into(),
            event: AgUiEvent::TextMessageContent {
                message_id: msg_id.clone(),
                delta: text.into(),
            },
        },
        ThreadEvent {
            thread_id: thread_id.into(),
            seq: base_seq + 2,
            run_id: Some(run_id.into()),
            ts: "2026-12-21T00:00:03Z".into(),
            event: AgUiEvent::TextMessageEnd { message_id: msg_id },
        },
    ]
}

#[test]
fn delta_item_filtering_and_driver_rendering_distinguishes_codex_from_attributed_drivers() {
    let mut events = Vec::new();
    events.extend(msg_events(
        "t-1",
        "run-1",
        1,
        "user",
        "first codex question",
    ));
    events.extend(msg_events(
        "t-1",
        "run-1",
        4,
        "assistant",
        "first codex answer",
    ));
    events.extend(msg_events(
        "t-1",
        "run-2",
        7,
        "user",
        "deepseek delta question",
    ));
    events.extend(msg_events(
        "t-1",
        "run-2",
        10,
        "assistant",
        "deepseek delta answer",
    ));

    let delta_items = build_delta_handoff_items(&events, Some(6), DEFAULT_HANDOFF_BUDGET_CHARS);
    assert_eq!(delta_items.len(), 2);
    assert_eq!(delta_items[0].text, "deepseek delta question");
    assert_eq!(delta_items[1].text, "deepseek delta answer");

    let codex_payload = render_handoff_for_driver(
        &ProviderTransitionCapabilities::for_family("codex"),
        &delta_items,
    );
    match codex_payload {
        HandoffPayload::NativeMessages(msgs) => {
            assert_eq!(msgs.len(), 2);
            assert_eq!(msgs[0].role, "user");
            assert_eq!(msgs[0].kind, HistoricalItemKind::UserMessage);
            assert_eq!(msgs[0].content, "deepseek delta question");
            assert_eq!(msgs[0].metadata.thread_id, "t-1");
            assert_eq!(msgs[0].metadata.run_id.as_deref(), Some("run-2"));
            assert_eq!(msgs[1].role, "assistant");
            assert_eq!(msgs[1].kind, HistoricalItemKind::AssistantMessage);
        }
        other => panic!("expected NativeMessages for codex, got {other:?}"),
    }

    for family in ["claude", "deepseek", "gemini", "opencode", "acp"] {
        let payload = render_handoff_for_driver(
            &ProviderTransitionCapabilities::for_family(family),
            &delta_items,
        );
        match payload {
            HandoffPayload::AttributedText(text) => {
                assert!(
                    text.contains(
                        "[Historical user; user_message; thread=t-1; run=run-2; item=run-2-user]"
                    ),
                    "{family}: {text}"
                );
                assert!(
                    text.contains("[Historical assistant; assistant_message; thread=t-1; run=run-2; item=run-2-assistant]"),
                    "{family}: {text}"
                );
                assert!(text.contains("deepseek delta question"), "{family}");
                assert!(text.contains("deepseek delta answer"), "{family}");
                assert!(!text.contains("first codex"), "{family}");
            }
            other => panic!("expected AttributedText for {family}, got {other:?}"),
        }
    }
}

#[test]
fn delta_builder_extracts_tools_diffs_plans_errors_and_enforces_budget() {
    let mut events = msg_events("t-1", "run-1", 1, "user", "older message that gets trimmed");
    events.push(ThreadEvent {
        thread_id: "t-1".into(),
        seq: 4,
        run_id: Some("run-2".into()),
        ts: "2026-12-21T00:00:04Z".into(),
        event: AgUiEvent::ToolCallStart {
            tool_call_id: "tc-1".into(),
            tool_call_name: "bash".into(),
        },
    });
    events.push(ThreadEvent {
        thread_id: "t-1".into(),
        seq: 5,
        run_id: Some("run-2".into()),
        ts: "2026-12-21T00:00:05Z".into(),
        event: AgUiEvent::ToolCallResult {
            message_id: "tm-1".into(),
            tool_call_id: "tc-1".into(),
            content: "tests passed".into(),
            role: None,
        },
    });
    events.push(ThreadEvent {
        thread_id: "t-1".into(),
        seq: 6,
        run_id: Some("run-2".into()),
        ts: "2026-12-21T00:00:06Z".into(),
        event: AgUiEvent::RunError {
            message: "minor warning".into(),
            code: Some("warn".into()),
        },
    });
    let (items, omitted) = build_delta_handoff_with_omissions(&events, Some(3), 45);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].kind, HistoricalItemKind::CommandExecution);
    assert_eq!(items[1].kind, HistoricalItemKind::Error);
    assert!(omitted.is_empty());

    let (budgeted, omitted_ids) = build_delta_handoff_with_omissions(&events, None, 40);
    assert_eq!(budgeted.len(), 2);
    assert_eq!(omitted_ids, vec!["run-1-user".to_owned()]);
}

#[test]
fn last_model_for_engine_resolves_beyond_500_events() {
    let dir = crate::testing::TempDir::new();
    let store = crate::store::Store::open(&dir.path().join("test.sqlite3"), "test").unwrap();
    let project = store
        .add_project(crate::store::NewProject {
            path: &dir.path().to_string_lossy(),
            name: "p",
            is_git: false,
            managed: false,
            scratch: false,
        })
        .unwrap();
    store.trust_project(&project.id, "u").unwrap();
    let thread = store
        .create_thread(crate::store::NewThread {
            project_id: project.id,
            title: "t".into(),
            engine: "codex".into(),
            model: Some("gpt-5".into()),
            cwd: dir.path().to_string_lossy().into_owned(),
            worktree: None,
            skill_profile: None,
            parent_thread_id: None,
            relation: None,
            scratch: false,
        })
        .unwrap();
    let run = store
        .admit_run(crate::store::Admission {
            thread_id: &thread.id,
            prompt: "hi",
            actor: "u",
        })
        .unwrap();
    for i in 0..520 {
        store
            .note_thread_event(&thread.id, "noise", serde_json::json!({ "i": i }))
            .unwrap();
    }
    store
        .append_run_event(
            &run.id,
            &AgUiEvent::Custom {
                name: "engine.selection".into(),
                value: serde_json::json!({ "model": "gpt-5.4" }),
            },
        )
        .unwrap();
    assert_eq!(
        handoff::last_model_for_engine(&store, &thread.id, "codex"),
        Some(Some("gpt-5.4".to_owned()))
    );
}
