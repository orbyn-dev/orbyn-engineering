use orbyn_contracts::{Approval, FileDiff, SessionPlanState, Thread, ThreadBotsResponse};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::config;
use crate::dto::{
    project_approval, project_diff_summary, project_session_plan, project_team_strip,
    project_thread_summary,
};
use crate::error::MobileError;
use crate::sse::SseParser;

/// Pure-Rust JSON FFI boundary ready for UniFFI wrappers without `unsafe`.
#[derive(Clone, Copy, Debug, Default)]
pub struct MobileBridge;

impl MobileBridge {
    /// Parses a wire `Approval` JSON payload and serializes a [`crate::MobileApprovalCard`].
    pub fn project_approval_json(approval_json: &str) -> Result<String, MobileError> {
        let approval: Approval = decode_json(approval_json, "approval")?;
        encode_json(&project_approval(&approval))
    }

    /// Parses a wire `ThreadBotsResponse` JSON payload and serializes a [`crate::MobileTeamStrip`].
    pub fn project_team_strip_json(bots_json: &str) -> Result<String, MobileError> {
        let bots: ThreadBotsResponse = decode_json(bots_json, "thread bots")?;
        encode_json(&project_team_strip(&bots))
    }

    /// Parses a wire `SessionPlanState` JSON payload and serializes a [`crate::MobilePlanView`].
    pub fn project_session_plan_json(plan_state_json: &str) -> Result<String, MobileError> {
        let state: SessionPlanState = decode_json(plan_state_json, "session plan")?;
        encode_json(&project_session_plan(&state))
    }

    /// Parses a wire `Vec<FileDiff>` JSON payload and serializes a [`crate::MobileDiffSummary`].
    pub fn project_diff_summary_json(diff_json: &str) -> Result<String, MobileError> {
        let diffs: Vec<FileDiff> = decode_json(diff_json, "file diffs")?;
        encode_json(&project_diff_summary(&diffs))
    }

    /// Parses a wire `Thread` JSON payload and serializes a [`crate::MobileThreadSummary`].
    pub fn project_thread_summary_json(thread_json: &str) -> Result<String, MobileError> {
        let thread: Thread = decode_json(thread_json, "thread")?;
        encode_json(&project_thread_summary(&thread))
    }

    /// Parses complete SSE frames in `chunk` and returns a JSON array of [`crate::MobileEvent`].
    pub fn parse_sse_chunk_json(chunk: &str) -> Result<String, MobileError> {
        let mut parser = SseParser::new();
        let events = parser.push_chunk(chunk.as_bytes())?;
        encode_json(&events)
    }

    /// Validates an Orbyn endpoint URL and returns its canonicalized string form.
    pub fn validate_endpoint_url(raw: &str) -> Result<String, MobileError> {
        config::validate_endpoint_url(raw).map(|url| url.into())
    }
}

fn decode_json<T: DeserializeOwned>(raw: &str, label: &str) -> Result<T, MobileError> {
    serde_json::from_str(raw)
        .map_err(|err| MobileError::Decode(format!("invalid {label} JSON: {err}")))
}

fn encode_json<T: Serialize>(value: &T) -> Result<String, MobileError> {
    serde_json::to_string(value)
        .map_err(|err| MobileError::Decode(format!("failed to encode projected JSON: {err}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_and_normalizes_endpoint_url() {
        let ok = MobileBridge::validate_endpoint_url("https://box.example.com:8443")
            .expect("valid https endpoint");
        assert_eq!(ok, "https://box.example.com:8443/");

        let err = MobileBridge::validate_endpoint_url("http://remote.example.com")
            .expect_err("non-loopback http must fail");
        assert!(matches!(err, MobileError::InvalidEndpoint(_)));
    }

    #[test]
    fn projects_json_payloads_through_bridge() {
        let plan_json = r#"{"revision":2,"plan":{"id":"p1","title":"Plan","markdown":"","constraints":"","steps":[{"id":"s1","title":"Step 1","completed":true},{"id":"s2","title":"Step 2","completed":false}]}}"#;
        let out = MobileBridge::project_session_plan_json(plan_json).expect("valid plan");
        let parsed: serde_json::Value = serde_json::from_str(&out).expect("valid output json");
        assert_eq!(parsed["completed_steps"], 1);
        assert_eq!(parsed["total_steps"], 2);
        assert_eq!(parsed["progress_percent"], 50);

        let diff_json = r#"[{"path":"src/lib.rs","status":"modified","additions":7,"deletions":2,"patch":"@@"}]"#;
        let diff_out = MobileBridge::project_diff_summary_json(diff_json).expect("valid diff");
        let diff_val: serde_json::Value =
            serde_json::from_str(&diff_out).expect("valid diff output");
        assert_eq!(diff_val["total_additions"], 7);
        assert_eq!(diff_val["total_deletions"], 2);

        let sse_out =
            MobileBridge::parse_sse_chunk_json("data: {\"type\":\"changed\"}\n\n").expect("sse");
        let sse_val: serde_json::Value = serde_json::from_str(&sse_out).expect("valid sse output");
        assert_eq!(sse_val[0]["kind"], "shell");
    }
}
