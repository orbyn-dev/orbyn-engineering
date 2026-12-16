//! Human-to-bot direct conversation commands and their durable acknowledged state.
//!
//! A direct message goes to a bot's own conversation without a Chief inference turn. Text is not
//! stored here: the queued prompt and the worker transcript own it. This record holds identity,
//! target and the last state acknowledged by a real step (queue, dispatch, run admission, refusal).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::state::DelegatedBotSummary;

wire_enum! {
/// What a direct message to a bot's own conversation was acknowledged as.
#[derive(Default)]
pub enum DirectBotMessageStatus {
    #[default]
    Queued,
    Accepted,
    Delivered,
    Declined,
    Uncertain,
}
}

wire_enum! {
/// The action the person explicitly chose. The runtime never substitutes another action.
#[derive(Default)]
pub enum DirectBotAction {
    #[default]
    Send,
    Queue,
    Steer,
    Continue,
}
}

wire! {
/// `POST /api/crew/threads/{id}/bots/{bot_id}/messages`.
/// No permission, model, effort or lease override is accepted; a direct message cannot widen authority.
#[serde(deny_unknown_fields)]
pub struct DirectBotMessageRequest {
    pub project_id: String,
    /// The person's own id for this message. Retries reuse it and share one durable message id.
    pub client_message_id: String,
    pub text: String,
    #[serde(default)]
    pub action: DirectBotAction,
    #[serde(default)]
    #[ts(optional = nullable)]
    pub reply_to_task_id: Option<String>,
    #[serde(default)]
    #[ts(optional, as = "Option<Vec<String>>")]
    pub attachment_ids: Vec<String>,
}
}

wire! {
/// One durable human-to-bot message and the last state a real acknowledgment put it in.
pub struct DirectBotMessage {
    pub id: String,
    /// The parent conversation the message was addressed from.
    pub thread_id: String,
    pub project_id: String,
    pub bot_id: String,
    pub client_message_id: String,
    pub action: DirectBotAction,
    pub status: DirectBotMessageStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub task_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub worker_thread_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional = nullable)]
    pub reason: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}
}

wire! {
/// Answer to a direct send: the durable record after this request's acknowledgment.
pub struct DirectBotMessageResponse {
    pub message: DirectBotMessage,
    /// The client id already had a queued or later record; nothing was dispatched again.
    pub replayed: bool,
    #[serde(default)]
    pub delegated_bots: Vec<DelegatedBotSummary>,
}
}

wire! {
/// `GET /api/crew/threads/{id}/bots/{bot_id}/messages`, oldest of the newest page first.
pub struct DirectBotMessagesResponse {
    pub thread_id: String,
    pub bot_id: String,
    pub messages: Vec<DirectBotMessage>,
}
}
