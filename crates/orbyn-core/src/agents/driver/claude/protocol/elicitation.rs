//! MCP elicitation control requests over the Claude CLI stream-json channel, ported from the removed engine-host controller.

use std::collections::HashSet;

use futures_util::future::BoxFuture;
use futures_util::stream::FuturesUnordered;
use orbyn_contracts::{ActionKind, Question, QuestionOption};
use serde_json::{Map, Value, json};
use tokio::io::AsyncWrite;
use tokio::sync::{mpsc, oneshot};

use super::frames::write_frame;
use crate::agents::driver::{EngineEvent, PermissionRequest, QuestionAsk};
use crate::conversation::questions::Answers;
use crate::governance::approvals::Verdict;

const SERVER: &str = "mcp_elicitation";

type Choices = Vec<(String, String, String)>;

pub(super) type Replies = FuturesUnordered<BoxFuture<'static, (String, Value)>>;

pub(super) fn request_id(frame: &Value) -> Option<&str> {
    (frame.pointer("/request/subtype").and_then(Value::as_str) == Some("elicitation"))
        .then(|| frame.get("request_id").and_then(Value::as_str))
        .flatten()
}

pub(super) fn cancel_request(frame: &Value, pending: &mut HashSet<String>) {
    if let Some(id) = frame.get("request_id").and_then(Value::as_str) {
        pending.remove(id);
    }
}

pub(super) async fn open(
    request: &Value,
    id: &str,
    tx: &mpsc::Sender<EngineEvent>,
    pending: &mut HashSet<String>,
    replies: &mut Replies,
) -> bool {
    match parse(request) {
        Ok(form) => {
            let (reply, rx) = oneshot::channel();
            let questions = form.questions.clone();
            let event = EngineEvent::Question(QuestionAsk { questions, reply });
            if tx.send(event).await.is_err() {
                return false;
            }
            pending.insert(id.to_owned());
            let id = id.to_owned();
            replies.push(Box::pin(async move {
                (id, form.respond(rx.await.ok().flatten()))
            }));
        }
        Err(detail) => {
            let (reply, rx) = oneshot::channel();
            let event = EngineEvent::Permission(permission(detail, reply));
            if tx.send(event).await.is_err() {
                return false;
            }
            pending.insert(id.to_owned());
            let id = id.to_owned();
            replies.push(Box::pin(async move {
                let verdict = rx
                    .await
                    .unwrap_or_else(|_| Verdict::Deny("The run has ended.".into()));
                (id, verdict_response(&verdict))
            }));
        }
    }
    true
}

pub(super) struct Form {
    pub(super) questions: Vec<Question>,
    fields: Vec<Field>,
}

#[derive(Clone, Copy)]
enum Kind {
    Text,
    Boolean,
    Number(bool),
    Choice,
}

struct Field {
    id: String,
    kind: Kind,
    required: bool,
    values: Vec<String>,
    question: String,
}

impl Form {
    pub(super) fn respond(&self, answers: Option<Answers>) -> Value {
        let Some(answers) = answers else {
            return json!({ "action": "decline" });
        };
        let mut content = Map::new();
        for field in &self.fields {
            let answer = answers
                .get(&field.question)
                .or_else(|| answers.get(&field.id));
            if let Some(value) = answer.and_then(|values| typed(field, values)) {
                content.insert(field.id.clone(), value);
            } else if field.required {
                return json!({ "action": "decline" });
            }
        }
        json!({ "action": "accept", "content": content })
    }
}

fn typed(field: &Field, values: &[String]) -> Option<Value> {
    let first = values.first().map(String::as_str);
    match field.kind {
        Kind::Text => first.map(|value| Value::String(value.to_owned())),
        Kind::Boolean => match first? {
            "true" => Some(json!(true)),
            "false" => Some(json!(false)),
            _ => None,
        },
        Kind::Number(integer) => {
            let number: f64 = first?.trim().parse().ok().filter(|n: &f64| n.is_finite())?;
            if integer && number.fract() != 0.0 {
                return None;
            }
            let whole = number.fract() == 0.0 && number.abs() <= i64::MAX as f64;
            Some(if whole {
                json!(number as i64)
            } else {
                json!(number)
            })
        }
        Kind::Choice => first
            .filter(|raw| field.values.iter().any(|value| value == raw))
            .map(|raw| json!(raw)),
    }
}

pub(super) fn parse(request: &Value) -> Result<Form, Value> {
    let get = |snake: &str, camel: &str| request.get(snake).or_else(|| request.get(camel));
    let message = get("message", "message")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|message| !message.is_empty());
    if get("mode", "mode").and_then(Value::as_str) == Some("form")
        && let Some(form) = get("requested_schema", "requestedSchema")
            .and_then(|schema| parse_form(schema, message))
    {
        return Ok(form);
    }
    let input: Map<String, Value> = [
        ("serverName", "mcp_server_name"),
        ("message", "message"),
        ("mode", "mode"),
        ("url", "url"),
        ("displayName", "display_name"),
        ("title", "title"),
    ]
    .into_iter()
    .filter_map(|(key, snake)| get(snake, key).map(|value| (key.to_owned(), value.clone())))
    .collect();
    Err(json!({ "tool": SERVER, "input": Value::Object(input) }))
}

fn parse_form(schema: &Value, message: Option<&str>) -> Option<Form> {
    let properties = schema
        .get("properties")?
        .as_object()
        .filter(|p| !p.is_empty())?;
    let required: HashSet<String> = schema["required"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect();
    let (mut questions, mut fields, mut seen) = (Vec::new(), Vec::new(), HashSet::new());
    for (id, property) in properties {
        if id.is_empty() || id.trim() != id {
            return None;
        }
        let property = property.as_object()?;
        let (kind, choices) = field_kind(property)?;
        let text = |key: &str| {
            property
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
        };
        let title = text("title");
        let header = if title.is_empty() {
            format!("Question {}", questions.len() + 1)
        } else {
            title.to_owned()
        };
        let description = text("description");
        let mut question = if description.is_empty() {
            message.unwrap_or("")
        } else {
            description
        }
        .to_owned();
        if question.is_empty() {
            question = header.clone();
        }
        if !seen.insert(question.clone()) {
            question = format!("{question} ({id})");
            seen.insert(question.clone());
        }
        let options = choices
            .iter()
            .map(|(label, description, _)| QuestionOption {
                label: label.clone(),
                description: description.clone(),
            })
            .collect();
        let values = choices.iter().map(|(label, _, _)| label.clone()).collect();
        questions.push(Question {
            id: id.clone(),
            header,
            question: question.clone(),
            options,
            multi_select: false,
            allow_other: matches!(kind, Kind::Text | Kind::Number(_)),
            secret: false,
        });
        fields.push(Field {
            id: id.clone(),
            kind,
            required: required.contains(id),
            values,
            question,
        });
    }
    (!questions.is_empty()).then_some(Form { questions, fields })
}

fn field_kind(property: &Map<String, Value>) -> Option<(Kind, Choices)> {
    let type_name = property.get("type").and_then(Value::as_str)?;
    match type_name {
        "string" => match property.get("enum").filter(|value| !value.is_null()) {
            Some(values) => Some((Kind::Choice, enum_options(values)?)),
            None if property.get("oneOf").is_some_and(|value| !value.is_null()) => None,
            None => Some((Kind::Text, Vec::new())),
        },
        "boolean" => Some((
            Kind::Boolean,
            [("true", "Yes"), ("false", "No")]
                .into_iter()
                .map(|(value, description)| (value.into(), description.into(), value.into()))
                .collect(),
        )),
        "number" | "integer" => Some((Kind::Number(type_name == "integer"), Vec::new())),
        _ => None,
    }
}

fn enum_options(value: &Value) -> Option<Choices> {
    let entries = value.as_array().filter(|entries| !entries.is_empty())?;
    entries
        .iter()
        .map(|entry| {
            let value = entry.as_str()?;
            let plain = value.trim();
            let label = if plain.is_empty() {
                serde_json::to_string(value).ok()?
            } else {
                plain.to_owned()
            };
            Some((label.clone(), label, value.to_owned()))
        })
        .collect()
}

pub(super) fn permission(detail: Value, reply: oneshot::Sender<Verdict>) -> PermissionRequest {
    PermissionRequest {
        kind: ActionKind::Tool,
        target: SERVER.into(),
        summary: "Use mcp_elicitation".into(),
        detail,
        paths: Vec::new(),
        reply,
    }
}

pub(super) fn verdict_response(verdict: &Verdict) -> Value {
    match verdict {
        Verdict::Allow | Verdict::AllowWith(_) => json!({ "action": "accept" }),
        Verdict::Deny(_) => json!({ "action": "decline" }),
    }
}

pub(super) fn response(request_id: &str, response: &Value) -> String {
    json!({ "type": "control_response", "response": { "subtype": "success", "request_id": request_id, "response": response } }).to_string()
}

pub(super) async fn settle<W: AsyncWrite + Unpin>(pending: &mut HashSet<String>, stdin: &mut W) {
    let mut ids: Vec<String> = pending.drain().collect();
    ids.sort();
    let cancelled = json!({ "action": "cancel" });
    for id in ids {
        let frame = response(&id, &cancelled);
        let _ = write_frame(stdin, &frame, "settle an MCP elicitation").await;
    }
}
