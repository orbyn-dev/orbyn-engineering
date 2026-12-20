use std::collections::{HashMap, HashSet};

use futures_util::{future::BoxFuture, stream::FuturesUnordered};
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
    let id = id.to_owned();
    match parse(request) {
        Ok(form) => {
            let (reply, rx) = oneshot::channel();
            let questions = form.questions.clone();
            let event = EngineEvent::Question(QuestionAsk { questions, reply });
            if tx.send(event).await.is_err() {
                return false;
            }
            pending.insert(id.clone());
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
            pending.insert(id.clone());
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
    MultiChoice { min: f64, max: f64 },
}

struct Field {
    id: String,
    kind: Kind,
    required: bool,
    secret: bool,
    title: String,
    description: String,
    choices: Choices,
    folded: bool,
    companion: Option<String>,
    question: String,
}

impl Form {
    pub(super) fn respond(&self, answers: Option<Answers>) -> Value {
        let Some(answers) = answers else {
            return json!({ "action": "decline" });
        };
        let mut content = Map::new();
        for field in &self.fields {
            if field.folded {
                continue;
            }
            let answer = answers
                .get(&field.question)
                .or_else(|| answers.get(&field.id));
            let Some(values) = answer else {
                if field.required {
                    return json!({ "action": "decline" });
                }
                continue;
            };
            if let Some(value) = typed(field, values) {
                content.insert(field.id.clone(), value);
            } else if let Some(companion) = &field.companion
                && let Some(first) = values.first()
            {
                content.insert(companion.clone(), json!(first));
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
        Kind::Choice => {
            let answer = first?;
            if let Some((_, _, raw)) = field.choices.iter().find(|(label, _, _)| label == answer) {
                Some(json!(raw))
            } else if field.choices.iter().any(|(_, _, raw)| raw == answer) {
                Some(json!(answer))
            } else {
                None
            }
        }
        Kind::MultiChoice { min, max } => {
            let mapped: Vec<&str> = values
                .iter()
                .map(|value| {
                    field
                        .choices
                        .iter()
                        .find(|(label, _, _)| label == value)
                        .map_or(value.as_str(), |(_, _, raw)| raw.as_str())
                })
                .collect();
            let mut selected: Vec<&str> = Vec::new();
            for token in mapped {
                if field.choices.iter().any(|(_, _, raw)| raw == token)
                    && !selected.contains(&token)
                {
                    selected.push(token);
                }
            }
            if selected.is_empty() && !values.is_empty() {
                return None;
            }
            let count = selected.len() as f64;
            (count >= min && count <= max).then(|| json!(selected))
        }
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
    let mut fields = Vec::new();
    for (id, property) in properties {
        if id.is_empty() || id.trim() != id {
            return None;
        }
        let property = property.as_object()?;
        let secret = property.get("format").and_then(Value::as_str) == Some("password")
            || property.get("writeOnly").and_then(Value::as_bool) == Some(true);
        let (kind, choices) = field_kind(property)?;
        let text = |key: &str| {
            property
                .get(key)
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
        };
        fields.push(Field {
            id: id.clone(),
            kind,
            required: required.contains(id),
            secret,
            title: text("title").to_owned(),
            description: text("description").to_owned(),
            choices,
            folded: false,
            companion: None,
            question: String::new(),
        });
    }
    let mut links: Vec<(usize, usize, String)> = Vec::new();
    {
        let by_id: HashMap<&str, usize> = fields
            .iter()
            .enumerate()
            .map(|(index, field)| (field.id.as_str(), index))
            .collect();
        for (index, field) in fields.iter().enumerate() {
            if !matches!(field.kind, Kind::Choice) || field.required {
                continue;
            }
            let companion_id = format!("{}__other", field.id);
            if let Some(&other) = by_id.get(companion_id.as_str())
                && matches!(fields[other].kind, Kind::Text)
                && !fields[other].required
                && !fields[other].secret
            {
                links.push((index, other, companion_id));
            }
        }
    }
    for (index, _, companion_id) in &links {
        fields[*index].companion = Some(companion_id.clone());
    }
    let folded: HashSet<usize> = links.iter().map(|(_, other, _)| *other).collect();
    let (mut questions, mut seen) = (Vec::new(), HashSet::new());
    for (index, field) in fields.iter_mut().enumerate() {
        if folded.contains(&index) {
            field.folded = true;
            continue;
        }
        let header = if field.title.is_empty() {
            format!("Question {}", questions.len() + 1)
        } else {
            field.title.clone()
        };
        let mut question = if field.description.is_empty() {
            message.unwrap_or("")
        } else {
            &field.description
        }
        .to_owned();
        if question.is_empty() {
            question = header.clone();
        }
        if !seen.insert(question.clone()) {
            question = format!("{question} ({})", field.id);
            seen.insert(question.clone());
        }
        field.question = question.clone();
        let options = field
            .choices
            .iter()
            .map(|(label, description, _)| QuestionOption {
                label: label.clone(),
                description: description.clone(),
            })
            .collect();
        questions.push(Question {
            id: field.id.clone(),
            header,
            question,
            options,
            multi_select: matches!(field.kind, Kind::MultiChoice { .. }),
            allow_other: matches!(field.kind, Kind::Text | Kind::Number(_))
                || field.companion.is_some(),
            secret: field.secret,
        });
    }
    (!questions.is_empty()).then_some(Form { questions, fields })
}

fn field_kind(property: &Map<String, Value>) -> Option<(Kind, Choices)> {
    let type_name = property.get("type").and_then(Value::as_str)?;
    match type_name {
        "string" => match (
            property.get("enum").filter(|value| !value.is_null()),
            property.get("oneOf").filter(|value| !value.is_null()),
        ) {
            (Some(values), _) => Some((Kind::Choice, enum_options(values)?)),
            (None, Some(entries)) => Some((Kind::Choice, titled_options(entries)?)),
            (None, None) => Some((Kind::Text, Vec::new())),
        },
        "boolean" => Some((
            Kind::Boolean,
            [("true", "Yes"), ("false", "No")]
                .into_iter()
                .map(|(value, description)| (value.into(), description.into(), value.into()))
                .collect(),
        )),
        "number" | "integer" => Some((Kind::Number(type_name == "integer"), Vec::new())),
        "array" => {
            let items = property.get("items")?.as_object()?;
            let options = match items.get("type") {
                Some(Value::String(kind)) if kind == "string" => enum_options(items.get("enum")?)?,
                None => titled_options(items.get("anyOf")?)?,
                Some(_) => return None,
            };
            let min = property
                .get("minItems")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let max = property
                .get("maxItems")
                .and_then(Value::as_f64)
                .unwrap_or(f64::INFINITY);
            let distinct: HashSet<&str> = options.iter().map(|(_, _, raw)| raw.as_str()).collect();
            if max <= 0.0 || min > max || min > distinct.len() as f64 {
                return None;
            }
            Some((Kind::MultiChoice { min, max }, options))
        }
        _ => None,
    }
}

fn quoted(value: &str) -> String {
    json!(value).to_string()
}

fn enum_options(value: &Value) -> Option<Choices> {
    let entries = value.as_array().filter(|entries| !entries.is_empty())?;
    let raw: Vec<&str> = entries.iter().map(Value::as_str).collect::<Option<_>>()?;
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for value in &raw {
        *counts.entry(value.trim()).or_default() += 1;
    }
    let mut labels: Vec<String> = raw
        .iter()
        .map(|value| {
            let plain = value.trim();
            if !plain.is_empty() && counts.get(plain).copied() == Some(1) {
                plain.to_owned()
            } else {
                quoted(value)
            }
        })
        .collect();
    let mut used = HashSet::new();
    if !labels.iter().all(|label| used.insert(label.as_str())) {
        labels = raw.iter().map(|value| quoted(value)).collect();
    }
    Some(
        labels
            .into_iter()
            .zip(raw)
            .map(|(label, value)| (label.clone(), label, value.to_owned()))
            .collect(),
    )
}

fn titled_options(value: &Value) -> Option<Choices> {
    let entries = value.as_array().filter(|entries| !entries.is_empty())?;
    entries
        .iter()
        .map(|entry| {
            let entry = entry.as_object()?;
            let raw = entry.get("const")?.as_str()?;
            let text = |key: &str| {
                entry
                    .get(key)
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|text| !text.is_empty())
            };
            let label = text("title").or_else(|| text("const"))?.to_owned();
            let description = text("description").map_or_else(|| label.clone(), str::to_owned);
            Some((label, description, raw.to_owned()))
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
