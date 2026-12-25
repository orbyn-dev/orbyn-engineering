//! Chief of Staff tool-call-only user communication wire contracts (`#4668` / `#4669`).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::AgUiEvent;

/// Service-attested `AgUiEvent::Custom` event names for Chief communication mode and visibility.
pub const CHIEF_COMMS_MODE_EVENT: &str = "crew.chief_comms_mode";
pub const CHIEF_MESSAGE_EVENT: &str = "crew.chief_message";
pub const CHIEF_INTERNAL_TEXT_EVENT: &str = "chief.internal_text";
pub const CHIEF_SILENT_HANDOFF_EVENT: &str = "crew.chief_silent_handoff";
pub const CHIEF_EMPTY_NOTICE_EVENT: &str = "crew.chief_empty_notice";

wire_enum! {
/// Communication mode for Chief of Staff in Team threads.
/// `standard` streams assistant prose directly to the main chat;
/// `tool_only` keeps raw scratchpad/tools in the Work Log and delivers
/// user-facing messages only through `crew_tell_user`.
#[derive(Default)]
pub enum ChiefCommsMode {
    #[default]
    Standard,
    ToolOnly,
}
}

wire_enum! {
/// Kind of user-facing Chief message emitted in `tool_only` mode.
pub enum ChiefMessageKind {
    Update,
    Question,
    Final,
    Fallback,
}
}

wire_enum! {
/// Reason a requested `tool_only` Chief communication mode downgraded to `standard`.
pub enum ChiefCommsDowngradeReason {
    EngineWithoutMcp,
    McpBridgeUnavailable,
    NotTeamChiefThread,
}
}

wire! {
/// Service-attested `CUSTOM crew.chief_comms_mode` payload recorded once per Chief run.
#[serde(rename_all = "camelCase")]
pub struct ChiefCommsModeEvent {
    pub run_id: String,
    pub mode: ChiefCommsMode,
    pub requested_mode: ChiefCommsMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub downgrade_reason: Option<ChiefCommsDowngradeReason>,
}
}

impl ChiefCommsModeEvent {
    /// Wraps this payload in its service-attested `AgUiEvent::Custom`.
    pub fn into_event(self) -> AgUiEvent {
        AgUiEvent::Custom {
            name: CHIEF_COMMS_MODE_EVENT.into(),
            value: serde_json::to_value(self).expect("ChiefCommsModeEvent always serializes"),
        }
    }
}

wire! {
/// Service-attested `CUSTOM crew.chief_message` payload paired with a user-facing `TextMessage*`.
#[serde(rename_all = "camelCase")]
pub struct ChiefMessageEvent {
    pub message_id: String,
    pub run_id: String,
    pub kind: ChiefMessageKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub headline: Option<String>,
    #[serde(default)]
    pub worker_refs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub fallback_reason: Option<String>,
    pub call_index: u32,
}
}

impl ChiefMessageEvent {
    /// Wraps this payload in its service-attested `AgUiEvent::Custom`.
    pub fn into_event(self) -> AgUiEvent {
        AgUiEvent::Custom {
            name: CHIEF_MESSAGE_EVENT.into(),
            value: serde_json::to_value(self).expect("ChiefMessageEvent always serializes"),
        }
    }
}

wire! {
/// Service-attested `CUSTOM chief.internal_text` payload capturing raw Chief scratchpad chunks.
#[serde(rename_all = "camelCase")]
pub struct ChiefInternalTextEvent {
    pub run_id: String,
    pub internal_message_id: String,
    pub seq_chunk: u32,
    pub text: String,
    pub done: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub truncated: Option<bool>,
}
}

impl ChiefInternalTextEvent {
    /// Wraps this payload in its service-attested `AgUiEvent::Custom`.
    pub fn into_event(self) -> AgUiEvent {
        AgUiEvent::Custom {
            name: CHIEF_INTERNAL_TEXT_EVENT.into(),
            value: serde_json::to_value(self).expect("ChiefInternalTextEvent always serializes"),
        }
    }
}

wire! {
/// Service-attested `CUSTOM crew.chief_silent_handoff` payload for a quiet handoff turn.
#[serde(rename_all = "camelCase")]
pub struct ChiefSilentHandoffEvent {
    pub run_id: String,
    #[serde(default)]
    pub delegated_bots: Vec<String>,
    pub active_workers: u32,
    pub pending_wake_batches: u32,
}
}

impl ChiefSilentHandoffEvent {
    /// Wraps this payload in its service-attested `AgUiEvent::Custom`.
    pub fn into_event(self) -> AgUiEvent {
        AgUiEvent::Custom {
            name: CHIEF_SILENT_HANDOFF_EVENT.into(),
            value: serde_json::to_value(self).expect("ChiefSilentHandoffEvent always serializes"),
        }
    }
}

wire! {
/// Service-attested `CUSTOM crew.chief_empty_notice` payload when a `tool_only` turn produces no output.
#[serde(rename_all = "camelCase")]
pub struct ChiefEmptyNoticeEvent {
    pub run_id: String,
    pub message: String,
}
}

impl ChiefEmptyNoticeEvent {
    /// Wraps this payload in its service-attested `AgUiEvent::Custom`.
    pub fn into_event(self) -> AgUiEvent {
        AgUiEvent::Custom {
            name: CHIEF_EMPTY_NOTICE_EVENT.into(),
            value: serde_json::to_value(self).expect("ChiefEmptyNoticeEvent always serializes"),
        }
    }
}

wire! {
/// Request body for `PUT /api/crew/threads/{id}/comms-mode`.
/// `mode: None` clears the per-thread override back to project/global inheritance.
#[serde(deny_unknown_fields)]
pub struct SetThreadChiefCommsMode {
    #[serde(default)]
    #[ts(optional = nullable)]
    pub mode: Option<ChiefCommsMode>,
}
}

#[cfg(test)]
mod tests {
    use serde_json::{json, to_value};

    use super::*;
    use crate::{CrewGlobalSettings, ProjectCrewProfile, Run, RunState, ThreadBotsResponse};

    #[test]
    fn chief_comms_enums_and_events_serialize_as_specified() {
        assert_eq!(ChiefCommsMode::default(), ChiefCommsMode::Standard);
        assert_eq!(
            to_value(ChiefCommsMode::Standard).unwrap(),
            json!("standard")
        );
        assert_eq!(
            to_value(ChiefCommsMode::ToolOnly).unwrap(),
            json!("tool_only")
        );
        assert_eq!(
            to_value(ChiefMessageKind::Fallback).unwrap(),
            json!("fallback")
        );
        assert_eq!(
            to_value(ChiefCommsDowngradeReason::EngineWithoutMcp).unwrap(),
            json!("engine_without_mcp")
        );
        assert_eq!(
            to_value(ChiefCommsDowngradeReason::McpBridgeUnavailable).unwrap(),
            json!("mcp_bridge_unavailable")
        );
        assert_eq!(
            to_value(ChiefCommsDowngradeReason::NotTeamChiefThread).unwrap(),
            json!("not_team_chief_thread")
        );

        assert_eq!(
            to_value(ChiefCommsModeEvent {
                run_id: "r1".into(),
                mode: ChiefCommsMode::Standard,
                requested_mode: ChiefCommsMode::ToolOnly,
                downgrade_reason: Some(ChiefCommsDowngradeReason::EngineWithoutMcp),
            })
            .unwrap(),
            json!({"runId":"r1","mode":"standard","requestedMode":"tool_only","downgradeReason":"engine_without_mcp"})
        );
        assert_eq!(
            to_value(ChiefCommsModeEvent {
                run_id: "r2".into(),
                mode: ChiefCommsMode::ToolOnly,
                requested_mode: ChiefCommsMode::ToolOnly,
                downgrade_reason: None,
            })
            .unwrap(),
            json!({"runId":"r2","mode":"tool_only","requestedMode":"tool_only"})
        );
        assert_eq!(
            to_value(ChiefMessageEvent {
                message_id: "chief-msg-r1-1".into(),
                run_id: "r1".into(),
                kind: ChiefMessageKind::Update,
                headline: Some("Delegated build".into()),
                worker_refs: vec!["builder".into()],
                fallback_reason: None,
                call_index: 1,
            })
            .unwrap(),
            json!({"messageId":"chief-msg-r1-1","runId":"r1","kind":"update","headline":"Delegated build","workerRefs":["builder"],"callIndex":1})
        );
        assert_eq!(
            to_value(ChiefInternalTextEvent {
                run_id: "r1".into(),
                internal_message_id: "int-1".into(),
                seq_chunk: 0,
                text: "thinking".into(),
                done: false,
                truncated: None,
            })
            .unwrap(),
            json!({"runId":"r1","internalMessageId":"int-1","seqChunk":0,"text":"thinking","done":false})
        );
        assert_eq!(
            to_value(ChiefSilentHandoffEvent {
                run_id: "r1".into(),
                delegated_bots: vec!["builder".into()],
                active_workers: 1,
                pending_wake_batches: 0,
            })
            .unwrap(),
            json!({"runId":"r1","delegatedBots":["builder"],"activeWorkers":1,"pendingWakeBatches":0})
        );
        assert_eq!(
            to_value(ChiefEmptyNoticeEvent {
                run_id: "r1".into(),
                message: "empty".into(),
            })
            .unwrap(),
            json!({"runId":"r1","message":"empty"})
        );
    }

    #[test]
    fn legacy_json_deserializes_and_request_rejects_unknown_fields() {
        let global: CrewGlobalSettings = serde_json::from_value(json!({})).unwrap();
        assert_eq!(global.chief_comms_mode, None);
        assert!(to_value(&global).unwrap().get("chief_comms_mode").is_none());

        let profile: ProjectCrewProfile =
            serde_json::from_value(json!({"project_id": "p1"})).unwrap();
        assert_eq!(profile.chief_comms_mode, None);
        assert!(
            to_value(&profile)
                .unwrap()
                .get("chief_comms_mode")
                .is_none()
        );

        let bots: ThreadBotsResponse =
            serde_json::from_value(json!({"thread_id":"t1","state":"idle","bots":[]})).unwrap();
        assert_eq!(bots.chief_comms_mode, None);
        assert_eq!(bots.effective_chief_comms_mode, None);
        assert_eq!(bots.chief_comms_downgrade_reason, None);

        let run: Run = serde_json::from_value(json!({
            "id":"r1","thread_id":"t1","state":"completed","error":null,
            "started_at":"2026-12-24T00:00:00Z","ended_at":"2026-12-24T00:01:00Z"
        }))
        .unwrap();
        assert_eq!(run.state, RunState::Completed);
        assert_eq!(run.chief_comms_mode, None);
        assert!(!run.chief_silent_handoff);
        let run_val = to_value(&run).unwrap();
        assert!(run_val.get("chief_comms_mode").is_none());
        assert!(run_val.get("chief_silent_handoff").is_none());

        let clear: SetThreadChiefCommsMode = serde_json::from_value(json!({"mode": null})).unwrap();
        assert_eq!(clear.mode, None);
        let set: SetThreadChiefCommsMode =
            serde_json::from_value(json!({"mode": "tool_only"})).unwrap();
        assert_eq!(set.mode, Some(ChiefCommsMode::ToolOnly));
        assert!(
            serde_json::from_value::<SetThreadChiefCommsMode>(
                json!({"mode": "standard", "extra": 1})
            )
            .is_err()
        );
    }
}
