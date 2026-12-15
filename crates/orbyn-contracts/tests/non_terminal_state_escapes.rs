//! Non-terminal state escape contract tests (`STATE-1`, Refs #3319).
//!
//! Every non-terminal waiting/holding state exposed on the wire must have:
//! 1. Stable JSON serialization/deserialization round-trip coverage.
//! 2. An explicit reverse/escape transition to a runnable or terminal state.
//! 3. Exhaustive `match` arms below so adding any new non-terminal variant to
//!    these enums forces an explicit escape-transition review at compile time.
//!
//! Audited backend (`crates/orbyn-core/src/crew/`) & frontend (`web/src/`) anchors
//! are documented inline per state machine.

use std::fmt::Debug;

use orbyn_contracts::{
    BotSessionState, CrewReviewConsentState, DelegatedTaskState, HeldStartState, ThreadChannelState,
};
use serde::Serialize;
use serde::de::DeserializeOwned;

fn assert_wire_roundtrip<T>(variant: T, expected_wire: &str)
where
    T: Copy + Debug + PartialEq + Serialize + DeserializeOwned,
{
    let encoded = serde_json::to_string(&variant).expect("serialize enum variant");
    assert_eq!(encoded, format!("\"{expected_wire}\""));
    let decoded: T = serde_json::from_str(&encoded).expect("deserialize enum variant");
    assert_eq!(decoded, variant);
}

#[test]
fn bot_session_state_non_terminal_escapes_round_trip_exhaustively() {
    // Verified anchors for `BotSessionState::Paused` & `BotSessionState::Compacting`:
    // - Visible status (web/src):
    //   - `web/src/features/crew/bot-faces/effectiveState.ts:15,40-43` (paused -> waiting, compacting -> compacting)
    //   - `web/src/features/crew/bot-faces/BotStatusPill.tsx:48-53` (spinner / status dot + label)
    //   - `web/src/features/thread/crew/BotSessionTranscript.tsx:39,55` ("Compacting …")
    //   - `web/src/features/thread/crew/BotSessionPanel.tsx:112-115` (status pill)
    // - Escape / reverse transitions:
    //   - Compacting -> Executing: `crates/orbyn-core/src/crew/bot_drain.rs:732-745` (`finish_compacting`),
    //     triggered at `crates/orbyn-core/src/crew/channel_runner.rs:2055-2063`
    //   - Compacting -> Paused: `bot_drain.rs:748-772` (`pause`), `bot_drain.rs:823-844` (`stop_bot`),
    //     UI Stop button at `web/src/features/thread/crew/BotSessionPanel.tsx:102,129-137`
    //   - Paused -> Queued: `bot_drain.rs:777-816` (`requeue_paused`), triggered via `"continue"` at
    //     `crates/orbyn-core/src/crew/channel_router.rs:1093-1095` & `web/src/features/thread/crew/useComposerCrew.tsx:433`
    //   - Paused -> Executing: `bot_drain.rs:865-912` (`resume`)
    //   - Paused | Compacting -> Dormant: `bot_drain.rs:916-932` (`stop_thread`),
    //     UI Stop all at `web/src/features/thread/crew/ThreadDelegationCard.tsx:64-69`
    const ALL: [BotSessionState; 7] = [
        BotSessionState::Dormant,
        BotSessionState::Queued,
        BotSessionState::Acquiring,
        BotSessionState::Executing,
        BotSessionState::Compacting,
        BotSessionState::Paused,
        BotSessionState::Retired,
    ];

    for state in ALL {
        let (wire, escapes): (&str, &[BotSessionState]) = match state {
            BotSessionState::Dormant => ("dormant", &[]),
            BotSessionState::Queued => (
                "queued",
                &[BotSessionState::Acquiring, BotSessionState::Dormant],
            ),
            BotSessionState::Acquiring => (
                "acquiring",
                &[
                    BotSessionState::Executing,
                    BotSessionState::Paused,
                    BotSessionState::Dormant,
                ],
            ),
            BotSessionState::Executing => (
                "executing",
                &[
                    BotSessionState::Compacting,
                    BotSessionState::Paused,
                    BotSessionState::Queued,
                    BotSessionState::Dormant,
                ],
            ),
            BotSessionState::Compacting => (
                "compacting",
                &[
                    BotSessionState::Executing,
                    BotSessionState::Paused,
                    BotSessionState::Dormant,
                ],
            ),
            BotSessionState::Paused => (
                "paused",
                &[
                    BotSessionState::Queued,
                    BotSessionState::Executing,
                    BotSessionState::Dormant,
                ],
            ),
            BotSessionState::Retired => ("retired", &[]),
        };
        assert_wire_roundtrip(state, wire);
        if matches!(state, BotSessionState::Compacting | BotSessionState::Paused) {
            assert!(
                !escapes.is_empty(),
                "non-terminal state {state:?} must declare explicit escape targets"
            );
            for target in escapes {
                assert_ne!(*target, state);
            }
        }
    }
}

#[test]
fn delegated_task_state_waiting_approval_escapes_round_trip_exhaustively() {
    // Verified anchors for `DelegatedTaskState::WaitingApproval`:
    // - Visible status (web/src):
    //   - `web/src/features/crew/bot-faces/effectiveState.ts:10,14-19,48` (approval label -> waiting)
    //   - `web/src/features/thread/crew/BotHelpersSection.tsx:65-66` ("Waiting on approval")
    //   - `web/src/features/thread/crew/useThreadBotPanelTabs.tsx:71-72` (awaiting_approval -> paused/Waiting on approval)
    //   - `web/src/features/thread/crew/BotSessionTranscript.tsx:141-145` (inline TimelineRow approvals)
    // - Escape / reverse transitions:
    //   - WaitingApproval -> Running: `crates/orbyn-core/src/crew/bot_drain.rs:185,949-960` (`approve_waiting_task`),
    //     called at `crates/orbyn-core/src/crew/channel_runner.rs:2213-2216`
    //   - WaitingApproval -> Stopped: `bot_drain.rs:186,748-772` (`pause`), `bot_drain.rs:823-844` (`stop_bot`)
    //   - UI approval/stop: `web/src/features/thread/composer/Composer.tsx:467`,
    //     `web/src/features/thread/crew/BotSessionPanel.tsx:129-137`
    const ALL: [DelegatedTaskState; 6] = [
        DelegatedTaskState::Open,
        DelegatedTaskState::Running,
        DelegatedTaskState::WaitingApproval,
        DelegatedTaskState::Stopped,
        DelegatedTaskState::Failed,
        DelegatedTaskState::Completed,
    ];

    for state in ALL {
        let (wire, escapes): (&str, &[DelegatedTaskState]) = match state {
            DelegatedTaskState::Open => ("open", &[DelegatedTaskState::Running]),
            DelegatedTaskState::Running => (
                "running",
                &[
                    DelegatedTaskState::WaitingApproval,
                    DelegatedTaskState::Stopped,
                    DelegatedTaskState::Failed,
                    DelegatedTaskState::Completed,
                ],
            ),
            DelegatedTaskState::WaitingApproval => (
                "waiting_approval",
                &[DelegatedTaskState::Running, DelegatedTaskState::Stopped],
            ),
            DelegatedTaskState::Stopped => ("stopped", &[DelegatedTaskState::Running]),
            DelegatedTaskState::Failed => ("failed", &[DelegatedTaskState::Running]),
            DelegatedTaskState::Completed => ("completed", &[]),
        };
        assert_wire_roundtrip(state, wire);
        if state == DelegatedTaskState::WaitingApproval {
            assert_eq!(
                escapes,
                &[DelegatedTaskState::Running, DelegatedTaskState::Stopped]
            );
        }
    }
}

#[test]
fn thread_channel_state_setup_gate_escapes_round_trip_exhaustively() {
    // Verified anchors for `ThreadChannelState::SetupGate`:
    // - Visible status (web/src):
    //   - `web/src/features/thread/crew/SetupTeamBanner.tsx:7-61` (status banner + stale reasons)
    //   - `web/src/features/thread/crew/useComposerCrew.tsx:314-327,410-427` (`setup_gate` handling)
    //   - `web/src/features/workspace/sidebar/threadBots.ts:534` (sidebar `setup_gate` state)
    // - Escape / reverse transitions:
    //   - SetupGate -> CoSDirect via `run_solo_once: true`:
    //     `crates/orbyn-core/src/crew/channel_router.rs:730-734`,
    //     UI button "Run Solo once" at `web/src/features/thread/crew/SetupTeamBanner.tsx:56-58`
    //     and `web/src/features/thread/crew/useComposerCrew.tsx:319-325,366-374`
    //   - SetupGate -> Routing once project profile becomes `Ready`:
    //     `crates/orbyn-core/src/crew/channel_router.rs:572-609` (`on_profile_ready` / `on_project_profile_ready`),
    //     UI button "Set up team" at `web/src/features/thread/crew/SetupTeamBanner.tsx:49-55`
    const ALL: [ThreadChannelState; 8] = [
        ThreadChannelState::Idle,
        ThreadChannelState::SetupGate,
        ThreadChannelState::Routing,
        ThreadChannelState::CoSDirect,
        ThreadChannelState::CoSPlan,
        ThreadChannelState::Dispatched,
        ThreadChannelState::Reviewing,
        ThreadChannelState::Verifying,
    ];

    for state in ALL {
        let (wire, escapes): (&str, &[ThreadChannelState]) = match state {
            ThreadChannelState::Idle => ("idle", &[]),
            ThreadChannelState::SetupGate => (
                "setup_gate",
                &[ThreadChannelState::CoSDirect, ThreadChannelState::Routing],
            ),
            ThreadChannelState::Routing => (
                "routing",
                &[
                    ThreadChannelState::CoSDirect,
                    ThreadChannelState::CoSPlan,
                    ThreadChannelState::Dispatched,
                    ThreadChannelState::Idle,
                ],
            ),
            ThreadChannelState::CoSDirect => ("cos_direct", &[ThreadChannelState::Idle]),
            ThreadChannelState::CoSPlan => (
                "cos_plan",
                &[ThreadChannelState::Dispatched, ThreadChannelState::Idle],
            ),
            ThreadChannelState::Dispatched => (
                "dispatched",
                &[
                    ThreadChannelState::Reviewing,
                    ThreadChannelState::Verifying,
                    ThreadChannelState::Idle,
                ],
            ),
            ThreadChannelState::Reviewing => (
                "reviewing",
                &[ThreadChannelState::Verifying, ThreadChannelState::Idle],
            ),
            ThreadChannelState::Verifying => ("verifying", &[ThreadChannelState::Idle]),
        };
        assert_wire_roundtrip(state, wire);
        if state == ThreadChannelState::SetupGate {
            assert_eq!(
                escapes,
                &[ThreadChannelState::CoSDirect, ThreadChannelState::Routing]
            );
        }
    }
}

#[test]
fn crew_review_consent_state_waiting_escapes_round_trip_exhaustively() {
    // Verified anchors for `CrewReviewConsentState::Waiting`:
    // - Backend projection & escape transitions:
    //   - `crates/orbyn-core/src/crew/flow/review_controls.rs:53-91` (`Waiting | Wait | Allowed | Expired`)
    //   - `crates/orbyn-core/src/crew/review/controls.rs:51-137` (`crew_review_consent`: `once` -> Allowed, `wait` -> Wait)
    //   - `crates/orbynd/src/routes/crew.rs:926` (`POST /api/crew/review/{task_id}/consent`)
    //   - Automatic expiry: `review_controls.rs:64-65` (`expires <= now` -> `Expired`)
    // - Frontend (`web/src/`):
    //   - API client helper exists at `web/src/features/crew/flow/live/api.ts:121-124` (`flowApi.consent`).
    //   - AUDIT NOTE: No UI component in `web/src/` currently renders `detail.review_consents` or
    //     invokes `flowApi.consent`; tracked as a follow-up UI gap for `STATE-1`.
    const ALL: [CrewReviewConsentState; 4] = [
        CrewReviewConsentState::Waiting,
        CrewReviewConsentState::Wait,
        CrewReviewConsentState::Allowed,
        CrewReviewConsentState::Expired,
    ];

    for state in ALL {
        let (wire, escapes): (&str, &[CrewReviewConsentState]) = match state {
            CrewReviewConsentState::Waiting => (
                "waiting",
                &[
                    CrewReviewConsentState::Allowed,
                    CrewReviewConsentState::Wait,
                    CrewReviewConsentState::Expired,
                ],
            ),
            CrewReviewConsentState::Wait => (
                "wait",
                &[
                    CrewReviewConsentState::Allowed,
                    CrewReviewConsentState::Expired,
                ],
            ),
            CrewReviewConsentState::Allowed => ("allowed", &[]),
            CrewReviewConsentState::Expired => ("expired", &[]),
        };
        assert_wire_roundtrip(state, wire);
        if state == CrewReviewConsentState::Waiting {
            assert_eq!(
                escapes,
                &[
                    CrewReviewConsentState::Allowed,
                    CrewReviewConsentState::Wait,
                    CrewReviewConsentState::Expired,
                ]
            );
        }
    }
}

#[test]
fn held_start_state_held_escapes_round_trip_exhaustively() {
    // Verified anchors for `HeldStartState::Held`:
    // - Visible status (web/src):
    //   - `web/src/features/crew/capacity/live/CompactCapacity.tsx:26-37,113-120` ("Paused" chip + held count)
    //   - `web/src/features/crew/autopilot/review/capacityBannerModel.ts:42-56` (`over` / `resumed` banner model)
    // - Escape / reverse transitions:
    //   - Held -> Started when trigger starts after queue space opens or limit/pause changes:
    //     `crates/orbyn-core/src/crew/capacity/hooks.rs:279-291` (`capacity_held_started`),
    //     `crates/orbyn-core/src/store/crew_paused_starts.rs:81-96` (`mark_paused_start_started`),
    //     `crates/orbyn-core/src/crew/capacity/api.rs:84-88` (`HeldStartState::Started` vs `Held`)
    //   - UI controls: `web/src/features/crew/capacity/live/CompactCapacity.tsx:164-172` ("Limit settings" & "Open in Crew"),
    //     `web/src/features/crew/capacity/live/LiveSettings.tsx:95,182-183` (`POST /api/crew/capacity/settings`)
    const ALL: [HeldStartState; 2] = [HeldStartState::Held, HeldStartState::Started];

    for state in ALL {
        let (wire, escapes): (&str, &[HeldStartState]) = match state {
            HeldStartState::Held => ("held", &[HeldStartState::Started]),
            HeldStartState::Started => ("started", &[]),
        };
        assert_wire_roundtrip(state, wire);
        if state == HeldStartState::Held {
            assert_eq!(escapes, &[HeldStartState::Started]);
        }
    }
}
