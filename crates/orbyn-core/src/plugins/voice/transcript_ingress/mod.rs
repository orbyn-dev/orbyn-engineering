//! Per-call replay protection for HTTP transcript delivery. Never retry uncertain
//! backend delivery automatically. A new deliberate utterance gets a fresh ID.
use super::LiveTalkerTranscriptRequest;
use crate::error::{CoreError, Result};
use crate::util::sha256_hex;
use std::collections::HashMap;

const MAX_FINALS: usize = 4096;

#[derive(Default)]
pub(super) struct TranscriptIngress(HashMap<String, String>);

impl TranscriptIngress {
    pub(super) fn claim(
        &mut self,
        request: &LiveTalkerTranscriptRequest,
        session: &str,
        chief: bool,
    ) -> Result<bool> {
        match request.session_id.as_deref() {
            Some(id) if id == session => {}
            None if !chief && request.request_id.is_none() => return Ok(true),
            _ => {
                return Err(CoreError::Invalid(
                    "This transcript belongs to a different voice session.".into(),
                ));
            }
        }
        if !request.is_final && request.request_id.is_none() {
            return Ok(true);
        }
        let key = request
            .request_id
            .as_deref()
            .filter(|key| {
                request.is_final
                    && !key.is_empty()
                    && key.len() <= 128
                    && key
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
            })
            .ok_or_else(|| {
                CoreError::Invalid("Expected one request ID per final transcript.".into())
            })?;
        let digest = sha256_hex(request.text.as_bytes());
        if let Some(previous) = self.0.get(key) {
            return if previous == &digest {
                Ok(false)
            } else {
                Err(CoreError::Stale(
                    "This voice request ID belongs to different speech.".into(),
                ))
            };
        }
        if self.0.len() >= MAX_FINALS {
            return Err(CoreError::Invalid(
                "Start a new call to continue speaking.".into(),
            ));
        }
        self.0.insert(key.to_owned(), digest);
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chief_requires_current_session_and_distinct_final_identity() {
        let mut claims = TranscriptIngress::default();
        let mut request = LiveTalkerTranscriptRequest {
            text: "Check login".into(),
            is_final: true,
            ..Default::default()
        };
        assert!(claims.claim(&request, "call", false).unwrap());
        assert!(claims.claim(&request, "call", true).is_err());
        request.session_id = Some("call".into());
        assert!(claims.claim(&request, "call", true).is_err());
        request.is_final = false;
        assert!(claims.claim(&request, "call", true).unwrap());
        request.is_final = true;
        request.request_id = Some("first".into());
        assert!(claims.claim(&request, "next", true).is_err());
        assert!(claims.claim(&request, "call", true).unwrap());
        assert!(!claims.claim(&request, "call", true).unwrap());
        request.request_id = Some("second".into());
        assert!(claims.claim(&request, "call", true).unwrap());
        request.text = "Deploy".into();
        assert!(claims.claim(&request, "call", true).is_err());
    }
}
