//! L2 read-model coverage: every closed recovery notice branch and the closed summary parser.

use super::*;

use crate::agents::context_recovery::{
    CompactionRoute, RecoveryCode, RecoveryExtras, read_summary, write_recovery,
};

struct NoticeCase {
    code: RecoveryCode,
    notice: &'static str,
    tone: &'static str,
    required: &'static [&'static str],
    episode: Option<&'static str>,
    checkpoint: Option<&'static str>,
    reason_has: Option<&'static str>,
}

#[tokio::test]
async fn every_closed_recovery_notice_and_summary_is_read_from_existing_events() {
    let cases = [
        NoticeCase {
            code: RecoveryCode::RestartInterrupted,
            notice: "worker_restart_paused",
            tone: "warning",
            required: &[],
            episode: Some("compaction:1"),
            checkpoint: None,
            reason_has: None,
        },
        NoticeCase {
            code: RecoveryCode::CheckpointSaved,
            notice: "worker_restart_paused",
            tone: "warning",
            required: &[],
            episode: None,
            checkpoint: Some("cp-1"),
            reason_has: None,
        },
        NoticeCase {
            code: RecoveryCode::CheckpointUnavailable,
            notice: "worker_restart_no_checkpoint",
            tone: "warning",
            required: &[],
            episode: None,
            checkpoint: None,
            reason_has: None,
        },
        NoticeCase {
            code: RecoveryCode::Stopped,
            notice: "worker_restart_stopped",
            tone: "neutral",
            required: &[],
            episode: None,
            checkpoint: None,
            reason_has: None,
        },
        NoticeCase {
            code: RecoveryCode::WriteOutcomeUnknown,
            notice: "worker_restart_paused",
            tone: "warning",
            required: &[],
            episode: None,
            checkpoint: None,
            reason_has: None,
        },
        NoticeCase {
            code: RecoveryCode::ReplayUnsafe,
            notice: "worker_restart_paused",
            tone: "warning",
            required: &[],
            episode: None,
            checkpoint: None,
            reason_has: None,
        },
        NoticeCase {
            code: RecoveryCode::PrivateHistoryNotRestored,
            notice: "worker_private_history_not_restored",
            tone: "warning",
            required: &[],
            episode: Some("compaction:1"),
            checkpoint: None,
            reason_has: None,
        },
        NoticeCase {
            code: RecoveryCode::GrantRevoked,
            notice: "worker_recovery_grant_revoked",
            tone: "error",
            required: &[],
            episode: None,
            checkpoint: None,
            reason_has: None,
        },
        NoticeCase {
            code: RecoveryCode::RequiredSourceUnavailable,
            notice: "worker_restore_unavailable",
            tone: "warning",
            required: &["brief"],
            episode: Some("compaction:2"),
            checkpoint: None,
            reason_has: Some("brief"),
        },
        NoticeCase {
            code: RecoveryCode::NativeReconciled,
            notice: "worker_compaction_reconciled",
            tone: "neutral",
            required: &["instructions", "brief"],
            episode: Some("compaction:2"),
            checkpoint: None,
            reason_has: Some("instructions"),
        },
        NoticeCase {
            code: RecoveryCode::StaleGeneration,
            notice: "worker_compaction_stale",
            tone: "warning",
            required: &[],
            episode: None,
            checkpoint: None,
            reason_has: None,
        },
    ];
    for case in cases {
        let dir = TempDir::new();
        let core = open(&dir);
        let (project, cwd) = add_project(&core, &dir, true);
        save_roster(&core, &project);
        let parent = add_thread(&core, &project, &cwd, "chief", None, None);
        let child = add_thread(
            &core,
            &project,
            &cwd,
            "Crew @builder",
            Some(&parent),
            Some("subagent"),
        );
        let child_thread = core.store.thread(&child).unwrap();
        let route = CompactionRoute::native_auto("claude-cli");
        let required: Vec<String> = case
            .required
            .iter()
            .map(|name| (*name).to_owned())
            .collect();
        let generation = format!("thread:alpha:{child}");
        write_recovery(
            &core.store,
            &child_thread,
            None,
            &route,
            &generation,
            case.code,
            &RecoveryExtras {
                episode: case.episode,
                checkpoint_id: case.checkpoint,
                required_restored: &required,
                ..Default::default()
            },
        )
        .unwrap();
        // The closed summary parses the newest record without free text.
        let events = core.store.thread_event_tail(&child, 500).unwrap();
        let summary = read_summary(&events).expect("closed recovery summary");
        assert_eq!(summary.code, case.code, "{:?}", case.notice);
        assert_eq!(summary.generation, generation, "{:?}", case.notice);
        assert_eq!(summary.checkpoint_id.as_deref(), case.checkpoint);
        assert_eq!(summary.required_restored, required);
        // The session view renders the matching closed notice from the same events.
        let view = core.crew_thread_session(&parent).await.unwrap();
        let notice = view
            .notices
            .iter()
            .find(|notice| notice.code == case.notice)
            .unwrap_or_else(|| {
                panic!(
                    "missing notice {} for {:?}: {:?}",
                    case.notice, case.code, view.notices
                )
            });
        assert_eq!(notice.tone, case.tone, "{}", case.notice);
        assert_eq!(
            notice.worker_thread_id.as_deref(),
            Some(child.as_str()),
            "{}",
            case.notice
        );
        if let Some(needle) = case.reason_has {
            assert!(
                notice.reason.contains(needle),
                "{}: {} missing {needle}",
                case.notice,
                notice.reason
            );
        }
    }
}
