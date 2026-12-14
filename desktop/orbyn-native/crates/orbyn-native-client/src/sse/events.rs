//! Typed SSE event decoder for multiplexed `/api/stream` and standalone `orbynd` SSE endpoints.

use orbyn_contracts::{
    Approval, EngineUpdateProgress, EnvironmentTheme, QuestionRequest, SessionPlanState,
    ShellEvent, ThreadChannelEvent, ThreadEvent, ThreadSetup, VcsBranch, VcsStatusUpdate,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::sse::parser::SseEvent;

/// Multiplexed stream topic identifier matching `orbynd`'s `/api/stream` router.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StreamTopic {
    Environment,
    Shell,
    EngineUpdates,
    Thread(String),
    CrewChannel(String),
    Explorer(String),
    VcsBranch(String),
    VcsStatus(String),
    Setup(String),
    Other(String),
}

impl StreamTopic {
    /// Parses a raw topic string into a typed [`StreamTopic`].
    pub fn parse(raw: &str) -> Self {
        match raw {
            "environment" => Self::Environment,
            "shell" => Self::Shell,
            "engine-updates" => Self::EngineUpdates,
            _ => match raw.split_once(':') {
                Some(("thread", id)) if !id.is_empty() => Self::Thread(id.to_owned()),
                Some(("crew-channel", id)) if !id.is_empty() => Self::CrewChannel(id.to_owned()),
                Some(("explorer", pairs)) if !pairs.is_empty() => Self::Explorer(pairs.to_owned()),
                Some(("vcs-branch", pairs)) if !pairs.is_empty() => {
                    Self::VcsBranch(pairs.to_owned())
                }
                Some(("vcs-status", pairs)) if !pairs.is_empty() => {
                    Self::VcsStatus(pairs.to_owned())
                }
                Some(("setup", id)) if !id.is_empty() => Self::Setup(id.to_owned()),
                _ => Self::Other(raw.to_owned()),
            },
        }
    }

    /// Returns the canonical wire topic string.
    pub fn as_topic_str(&self) -> String {
        match self {
            Self::Environment => "environment".to_owned(),
            Self::Shell => "shell".to_owned(),
            Self::EngineUpdates => "engine-updates".to_owned(),
            Self::Thread(id) => format!("thread:{id}"),
            Self::CrewChannel(id) => format!("crew-channel:{id}"),
            Self::Explorer(pairs) => format!("explorer:{pairs}"),
            Self::VcsBranch(pairs) => format!("vcs-branch:{pairs}"),
            Self::VcsStatus(pairs) => format!("vcs-status:{pairs}"),
            Self::Setup(id) => format!("setup:{id}"),
            Self::Other(raw) => raw.clone(),
        }
    }
}

/// Handshake payload emitted on `event: hello` when `/api/stream` opens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamHello {
    pub stream_id: String,
    pub version: u8,
    pub epoch: String,
}

/// Control frame kind emitted on `event: topic` when a topic must resync or closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamControlKind {
    Resync,
    Closed,
    #[serde(other)]
    Unknown,
}

/// Control frame for a single multiplexed topic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamControl {
    pub topic: StreamTopic,
    pub kind: StreamControlKind,
    pub reason: Option<String>,
}

/// Normalized tool-call update payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCallUpdate {
    pub tool_call_id: String,
    pub tool_call_name: Option<String>,
    pub args_delta: Option<String>,
    pub result: Option<String>,
    pub finished: bool,
    pub exit_code: Option<i64>,
}

/// Typed event decoded from a raw [`SseEvent`].
#[derive(Debug, Clone, PartialEq)]
pub enum StreamEvent {
    Hello(StreamHello),
    Control(StreamControl),
    Thread {
        topic: String,
        seq: Option<i64>,
        event: ThreadEvent,
    },
    CrewChannel {
        topic: String,
        seq: Option<i64>,
        is_snapshot: bool,
        event: ThreadChannelEvent,
    },
    Environment {
        topic: String,
        theme: EnvironmentTheme,
    },
    Shell {
        topic: String,
        event: ShellEvent,
    },
    EngineUpdate {
        topic: String,
        progress: EngineUpdateProgress,
    },
    Explorer {
        topic: String,
        event: ShellEvent,
    },
    VcsBranch {
        topic: String,
        branch: VcsBranch,
    },
    VcsStatus {
        topic: String,
        status: VcsStatusUpdate,
    },
    Setup {
        topic: String,
        thread_id: String,
        setup: Option<ThreadSetup>,
    },
    ApprovalRequested(Approval),
    QuestionRequested(QuestionRequest),
    SessionPlanUpdated {
        thread_id: Option<String>,
        state: SessionPlanState,
    },
    ToolCall(ToolCallUpdate),
    Unknown {
        event: Option<String>,
        topic: Option<String>,
        data: Value,
    },
}

/// Error returned when an [`SseEvent`] cannot be decoded into a [`StreamEvent`].
#[derive(Debug, Error)]
pub enum DecodeEventError {
    #[error("SSE frame has empty data")]
    EmptyData,
    #[error("invalid JSON in SSE frame: {0}")]
    Json(#[from] serde_json::Error),
    #[error("malformed multiplexed topic frame: {0}")]
    MalformedTopicFrame(&'static str),
}

#[derive(Deserialize)]
struct TopicEnvelope {
    topic: String,
    #[serde(default)]
    seq: Option<i64>,
    #[serde(default)]
    event: Option<Value>,
    #[serde(default)]
    control: Option<StreamControlKind>,
    #[serde(default)]
    reason: Option<String>,
}

#[derive(Deserialize)]
struct CrewChannelTopicPayload {
    kind: String,
    event: ThreadChannelEvent,
}

#[derive(Deserialize)]
struct SessionPlanEnvelope {
    #[serde(default)]
    thread_id: Option<String>,
    state: SessionPlanState,
}

/// Decodes a raw [`SseEvent`] from either `/api/stream` or a standalone `orbynd` SSE endpoint.
pub fn decode_sse_event(raw: &SseEvent) -> Result<StreamEvent, DecodeEventError> {
    if raw.data.trim().is_empty() {
        return Err(DecodeEventError::EmptyData);
    }

    match raw.event.as_deref() {
        Some("hello") => Ok(StreamEvent::Hello(serde_json::from_str(&raw.data)?)),
        Some("topic") => decode_topic_envelope(&raw.data),
        Some("resync") => {
            let value: Value = serde_json::from_str(&raw.data)?;
            let reason = value
                .get("reason")
                .and_then(Value::as_str)
                .map(str::to_owned);
            Ok(StreamEvent::Control(StreamControl {
                topic: StreamTopic::Other("thread".to_owned()),
                kind: StreamControlKind::Resync,
                reason,
            }))
        }
        Some(kind @ ("snapshot" | "update")) => {
            let event: ThreadChannelEvent = serde_json::from_str(&raw.data)?;
            let topic = format!("crew-channel:{}", event.thread_id);
            let seq = raw.id.as_deref().and_then(|s| s.parse::<i64>().ok());
            Ok(StreamEvent::CrewChannel {
                topic,
                seq,
                is_snapshot: kind == "snapshot",
                event,
            })
        }
        Some("approval" | "approval_requested") => Ok(StreamEvent::ApprovalRequested(
            serde_json::from_str(&raw.data)?,
        )),
        Some("question" | "question_requested") => Ok(StreamEvent::QuestionRequested(
            serde_json::from_str(&raw.data)?,
        )),
        Some("session_plan" | "session_plan_updated") => decode_session_plan(&raw.data),
        None => decode_untagged_frame(raw),
        Some(other) => {
            let data: Value = serde_json::from_str(&raw.data)?;
            Ok(StreamEvent::Unknown {
                event: Some(other.to_owned()),
                topic: None,
                data,
            })
        }
    }
}

fn decode_topic_envelope(raw_data: &str) -> Result<StreamEvent, DecodeEventError> {
    let env: TopicEnvelope = serde_json::from_str(raw_data)?;
    let parsed_topic = StreamTopic::parse(&env.topic);

    if let Some(kind) = env.control {
        return Ok(StreamEvent::Control(StreamControl {
            topic: parsed_topic,
            kind,
            reason: env.reason,
        }));
    }

    let payload = env
        .event
        .ok_or(DecodeEventError::MalformedTopicFrame("missing event field"))?;

    match parsed_topic {
        StreamTopic::Thread(_) => {
            let event: ThreadEvent = serde_json::from_value(payload)?;
            Ok(StreamEvent::Thread {
                topic: env.topic,
                seq: env.seq.or(Some(event.seq)),
                event,
            })
        }
        StreamTopic::CrewChannel(_) => {
            let wrapped: CrewChannelTopicPayload = serde_json::from_value(payload)?;
            Ok(StreamEvent::CrewChannel {
                topic: env.topic,
                seq: env.seq,
                is_snapshot: wrapped.kind == "snapshot",
                event: wrapped.event,
            })
        }
        StreamTopic::Environment => Ok(StreamEvent::Environment {
            topic: env.topic,
            theme: serde_json::from_value(payload)?,
        }),
        StreamTopic::Shell => Ok(StreamEvent::Shell {
            topic: env.topic,
            event: serde_json::from_value(payload)?,
        }),
        StreamTopic::EngineUpdates => Ok(StreamEvent::EngineUpdate {
            topic: env.topic,
            progress: serde_json::from_value(payload)?,
        }),
        StreamTopic::Explorer(_) => Ok(StreamEvent::Explorer {
            topic: env.topic,
            event: serde_json::from_value(payload)?,
        }),
        StreamTopic::VcsBranch(_) => Ok(StreamEvent::VcsBranch {
            topic: env.topic,
            branch: serde_json::from_value(payload)?,
        }),
        StreamTopic::VcsStatus(_) => Ok(StreamEvent::VcsStatus {
            topic: env.topic,
            status: serde_json::from_value(payload)?,
        }),
        StreamTopic::Setup(thread_id) => Ok(StreamEvent::Setup {
            topic: env.topic,
            thread_id,
            setup: serde_json::from_value(payload)?,
        }),
        StreamTopic::Other(_) => Ok(StreamEvent::Unknown {
            event: Some("topic".to_owned()),
            topic: Some(env.topic),
            data: payload,
        }),
    }
}

fn decode_session_plan(raw_data: &str) -> Result<StreamEvent, DecodeEventError> {
    let value: Value = serde_json::from_str(raw_data)?;
    if value.get("state").is_some() {
        let env: SessionPlanEnvelope = serde_json::from_value(value)?;
        return Ok(StreamEvent::SessionPlanUpdated {
            thread_id: env.thread_id,
            state: env.state,
        });
    }
    let state: SessionPlanState = serde_json::from_value(value)?;
    Ok(StreamEvent::SessionPlanUpdated {
        thread_id: None,
        state,
    })
}

fn decode_untagged_frame(raw: &SseEvent) -> Result<StreamEvent, DecodeEventError> {
    let value: Value = serde_json::from_str(&raw.data)?;
    if let Ok(event) = serde_json::from_value::<ThreadEvent>(value.clone()) {
        return Ok(StreamEvent::Thread {
            topic: format!("thread:{}", event.thread_id),
            seq: Some(event.seq),
            event,
        });
    }
    if let Ok(event) = serde_json::from_value::<ShellEvent>(value.clone()) {
        return Ok(StreamEvent::Shell {
            topic: "shell".to_owned(),
            event,
        });
    }
    if let Ok(progress) = serde_json::from_value::<EngineUpdateProgress>(value.clone()) {
        return Ok(StreamEvent::EngineUpdate {
            topic: "engine-updates".to_owned(),
            progress,
        });
    }
    if let Ok(theme) = serde_json::from_value::<EnvironmentTheme>(value.clone()) {
        return Ok(StreamEvent::Environment {
            topic: "environment".to_owned(),
            theme,
        });
    }
    Ok(StreamEvent::Unknown {
        event: None,
        topic: None,
        data: value,
    })
}
