//! Receipt emitted only by the local Chief chat admission path.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChiefHandoffReceipt {
    pub session_id: String,
    pub request_id: String,
    pub thread_id: String,
    pub prompt: String,
    pub queued_message_id: String,
    pub run_id: Option<String>,
    pub state: String,
}
