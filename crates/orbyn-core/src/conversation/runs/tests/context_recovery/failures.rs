//! Failure codes: manual failures, owner-specific auto failures and unsupported-route messages.

use super::*;

use crate::agents::context_recovery::{
    CompactionOwner, OwnerLabel, RecoveryCode, UNSUPPORTED_COMPACT_MESSAGE,
    UNSUPPORTED_KIRO_COMPACT_MESSAGE,
};

#[tokio::test]
async fn manual_compaction_failure_is_recorded_once() {
    let script: Script = Arc::new(move |spec: RunSpec, events, _| {
        tokio::spawn(async move {
            let _ = events.send(EngineEvent::Session("s-fail".into())).await;
            if spec.kind == RunKind::Compact {
                let _ = events
                    .send(
                        AgUiEvent::Custom {
                            name: "context.compacting".into(),
                            value: json!({"trigger": "manual"}),
                        }
                        .into(),
                    )
                    .await;
                let failed = json!({"trigger": "manual", "message": "compaction interrupted"});
                for _ in 0..2 {
                    let _ = events
                        .send(
                            AgUiEvent::Custom {
                                name: "context.compaction_failed".into(),
                                value: failed.clone(),
                            }
                            .into(),
                        )
                        .await;
                }
            } else {
                let _ = events.send(text("hi")).await;
            }
            let _ = events
                .send(EngineEvent::Finished(EngineOutcome::Completed))
                .await;
        })
    });
    let f = fixture_family("claude-manual-fail", "claude", script).await;
    let first = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &first.id).await,
        RunState::Completed
    );
    let compact = f.core.runs.admit(&f.thread, "/compact", "t").unwrap();
    assert_eq!(
        until_terminal(&f.core, &compact.id).await,
        RunState::Completed
    );

    let stored = recovery_events(&f.core, &f.thread);
    assert_eq!(
        codes(&stored),
        vec![
            "owner_selected",
            "manual_compaction_recorded",
            "manual_compaction_failed"
        ],
        "{stored:?}"
    );
    let failed = parse_record(&stored[2]).unwrap();
    assert_eq!(failed.code, RecoveryCode::ManualCompactionFailed);
    assert_eq!(failed.owner, OwnerLabel::Manual);
    assert_eq!(failed.route_owner, CompactionOwner::NativeAuto);
    assert_eq!(failed.route_version, "claude-cli");
    assert_eq!(failed.generation, "session:claude-manual-fail:s-fail");
    assert!(!failed.after_compaction);
    assert_eq!((failed.compaction, failed.retry), (1, 0));
    let first_failed = first_custom_seq(&f.core, &f.thread, "context.compaction_failed");
    assert_eq!(failed.episode, Some(format!("compaction:{first_failed}")));
}

#[tokio::test]
async fn auto_compaction_failures_use_the_owner_specific_code() {
    let cases = [
        (
            "claude-auto-fail",
            "claude",
            "native_compaction_failed",
            OwnerLabel::Native,
            CompactionOwner::NativeAuto,
            "claude-cli",
        ),
        (
            "kiro-auto-fail",
            "kiro",
            "host_compaction_failed",
            OwnerLabel::Host,
            CompactionOwner::HostTriggered,
            "kiro-extension",
        ),
    ];
    for (id, family, expected_code, expected_owner, expected_route, version) in cases {
        let script: Script = Arc::new(move |_, events, _| {
            tokio::spawn(async move {
                let _ = events.send(EngineEvent::Session("s-auto".into())).await;
                let _ = events
                    .send(
                        AgUiEvent::Custom {
                            name: "context.compacting".into(),
                            value: json!({"trigger": "auto"}),
                        }
                        .into(),
                    )
                    .await;
                let _ = events
                    .send(
                        AgUiEvent::Custom {
                            name: "context.compaction_failed".into(),
                            value: json!({"trigger": "auto", "message": "boom"}),
                        }
                        .into(),
                    )
                    .await;
                let _ = events.send(text("ok")).await;
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
            })
        });
        let f = fixture_family(id, family, script).await;
        let run = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
        assert_eq!(until_terminal(&f.core, &run.id).await, RunState::Completed);
        let stored = recovery_events(&f.core, &f.thread);
        assert_eq!(
            codes(&stored),
            vec!["owner_selected", expected_code],
            "{stored:?}"
        );
        let failed = parse_record(&stored[1]).unwrap();
        assert_eq!(failed.owner, expected_owner, "{id}");
        assert_eq!(failed.route_owner, expected_route, "{id}");
        assert_eq!(failed.route_version, version, "{id}");
        assert_eq!(failed.generation, format!("session:{id}:s-auto"), "{id}");
        assert!(!failed.after_compaction);
        assert_eq!((failed.compaction, failed.retry), (1, 0));
        assert!(
            !stored
                .iter()
                .any(|event| event["code"] == "native_compacted")
        );
    }
}

#[tokio::test]
async fn unsupported_compaction_messages_map_to_unsupported_route() {
    let cases = [
        (
            "acp-unadvertised",
            "acp-unadvertised",
            UNSUPPORTED_COMPACT_MESSAGE,
            CompactionOwner::Unsupported,
            "acp-available-commands",
        ),
        (
            "kiro-old-version",
            "kiro",
            UNSUPPORTED_KIRO_COMPACT_MESSAGE,
            CompactionOwner::HostTriggered,
            "kiro-extension",
        ),
    ];
    for (id, family, message, expected_route, version) in cases {
        let script: Script = Arc::new(move |spec: RunSpec, events, _| {
            tokio::spawn(async move {
                if spec.kind == RunKind::Compact {
                    let _ = events
                        .send(EngineEvent::Finished(EngineOutcome::Failed(message.into())))
                        .await;
                    return;
                }
                let _ = events.send(EngineEvent::Session("s1".into())).await;
                let _ = events.send(text("hi")).await;
                let _ = events
                    .send(EngineEvent::Finished(EngineOutcome::Completed))
                    .await;
            })
        });
        let f = fixture_family(id, family, script).await;
        let first = f.core.runs.admit(&f.thread, "hello", "t").unwrap();
        assert_eq!(
            until_terminal(&f.core, &first.id).await,
            RunState::Completed
        );
        let compact = f.core.runs.admit(&f.thread, "/compact", "t").unwrap();
        assert_eq!(until_terminal(&f.core, &compact.id).await, RunState::Failed);

        let stored = recovery_events(&f.core, &f.thread);
        assert_eq!(
            codes(&stored),
            vec![
                "owner_selected",
                "manual_compaction_recorded",
                "unsupported_route"
            ],
            "{id}: {stored:?}"
        );
        let refused = parse_record(&stored[2]).unwrap();
        assert_eq!(refused.code, RecoveryCode::UnsupportedRoute, "{id}");
        assert_eq!(refused.owner, OwnerLabel::Unsupported, "{id}");
        assert_eq!(refused.route_owner, expected_route, "{id}");
        assert_eq!(refused.route_version, version, "{id}");
        assert_eq!(refused.generation, format!("session:{id}:s1"), "{id}");
        assert_eq!(refused.run.as_deref(), Some(compact.id.as_str()), "{id}");
        assert_eq!(refused.episode, None, "{id}");
        assert!(!refused.after_compaction, "{id}");
        assert_eq!((refused.compaction, refused.retry), (0, 0), "{id}");
        assert!(
            !stored.iter().any(|event| matches!(
                event["code"].as_str(),
                Some(
                    "native_compaction_failed"
                        | "host_compaction_failed"
                        | "manual_compaction_failed"
                )
            )),
            "{id}: {stored:?}"
        );
    }
}
