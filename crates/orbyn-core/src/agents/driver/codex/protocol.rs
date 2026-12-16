use orbyn_contracts::{
    ActionKind, EngineFeedbackReceipt, EngineFeedbackRequest, Question, QuestionOption,
};
use serde_json::{Map, Value, json};
use tokio::sync::mpsc;

use super::events::TurnMapper;
use super::sandbox::{
    approval_content_for, elicitation_detail, form_content, is_tool_approval_schema,
    is_url_elicitation, non_empty_ptr, parse_elicitation_form,
};
use super::{APP_READ_TIMEOUT, METHOD_NOT_FOUND, text};
use crate::agents::driver::rpc::RpcClient;
use crate::agents::driver::{EngineEvent, ask_paths, ask_question};
use crate::conversation::questions::Answers;
use crate::error::{CoreError, Result};
use crate::governance::approvals::{ApprovalPersistence, Verdict};

const UNKNOWN_PATHS: &str =
    "Orbyn declined this file change because Codex did not say which files it changes.";

fn spawn_reply(rpc: RpcClient, id: Value, result: Value) {
    tokio::spawn(async move {
        let _ = rpc.respond(id, result).await;
    });
}

/// Answers one server request on its own task so the turn keeps flowing while a
/// person decides. Anything unrecognized is refused, never ignored.
pub(super) fn answer_request(
    rpc: &RpcClient,
    events: &mpsc::Sender<EngineEvent>,
    mapper: &TurnMapper,
    id: Value,
    method: String,
    params: Value,
) {
    let rpc = rpc.clone();
    if method == "item/tool/requestUserInput" {
        let events = events.clone();
        tokio::spawn(async move {
            let answers = ask_question(&events, parse_questions(&params)).await;
            let _ = rpc.respond(id, question_response(answers)).await;
        });
        return;
    }
    if method == "mcpServer/elicitation/request" {
        if is_url_elicitation(&params) {
            return spawn_reply(rpc, id, json!({ "action": "cancel" }));
        }
        if !is_tool_approval(&params) {
            let Some((questions, fields)) = parse_elicitation_form(&params) else {
                return spawn_reply(rpc, id, json!({ "action": "cancel" }));
            };
            let events = events.clone();
            tokio::spawn(async move {
                let answers = ask_question(&events, questions).await;
                let reply = match answers.and_then(|a| form_content(&fields, &a)) {
                    Some(content) => json!({ "action": "accept", "content": content }),
                    None => json!({ "action": "cancel" }),
                };
                let _ = rpc.respond(id, reply).await;
            });
            return;
        }
    }
    let Some(req) = classify_request(&method, &params, mapper) else {
        tracing::info!(%method, "refusing an unknown Codex server request");
        tokio::spawn(async move {
            let _ = rpc
                .respond_error(
                    id,
                    METHOD_NOT_FOUND,
                    &format!("Orbyn does not serve {method}."),
                )
                .await;
        });
        return;
    };
    if req.has_no_known_path() {
        tracing::warn!(%method, "declining a file change whose paths are unknown");
        let verdict = Verdict::Deny(UNKNOWN_PATHS.to_owned());
        return spawn_reply(rpc, id, approval_response(&method, &params, &verdict));
    }
    let detail = if method == "mcpServer/elicitation/request" {
        elicitation_detail(&params)
    } else {
        params.clone()
    };
    let events = events.clone();
    tokio::spawn(async move {
        let verdict = ask_paths(
            &events,
            req.kind,
            req.target,
            req.summary,
            detail,
            req.paths,
        )
        .await;
        let _ = rpc
            .respond(id, approval_response(&method, &params, &verdict))
            .await;
    });
}

/// Reads the MCP App page of a finished tool call from the run's own app-server.
pub(super) async fn read_app(
    rpc: &RpcClient,
    session: &str,
    params: &Value,
) -> Option<crate::tools::mcp_apps::McpAppSnapshot> {
    if params
        .get("threadId")
        .and_then(Value::as_str)
        .is_some_and(|t| t != session)
    {
        return None;
    }
    let item = params.get("item")?;
    let (server, tool, uri, display_mode) = crate::tools::mcp_apps::codex_app_target(item)?;
    let tool_call_id = text(item, "id")?;
    let read = rpc
        .call(
            "mcpServer/resource/read",
            json!({ "server": server, "uri": uri, "threadId": session, "originCallId": tool_call_id }),
            APP_READ_TIMEOUT,
        )
        .await
        .map_err(|error| tracing::debug!(%error, "could not read an MCP App page"))
        .ok()?;
    let (html, prefers_border) = crate::tools::mcp_apps::page_from_read(&read, &uri)?;
    Some(crate::tools::mcp_apps::McpAppSnapshot {
        tool_call_id,
        server,
        tool,
        resource_uri: uri,
        html,
        display_mode,
        prefers_border,
        structured: crate::tools::mcp_apps::structured_output(item),
    })
}

pub(super) fn is_missing_thread(message: &str) -> bool {
    let lower = message.to_lowercase();
    lower.contains("no rollout") || lower.contains("not found") || lower.contains("no thread")
}

pub(crate) fn is_invalid_encrypted_content(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("invalid_encrypted_content")
        || lower.contains("encrypted content for item")
        || lower.contains("could not be decrypted or parsed")
}

pub(super) fn is_unresumable_error_value(value: &Value) -> bool {
    is_invalid_encrypted_content(&value.to_string())
}

fn q_opt(label: String, description: String) -> QuestionOption {
    QuestionOption { label, description }
}

fn parse_questions(params: &Value) -> Vec<Question> {
    params
        .get("questions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let options = item
                .get("options")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|o| {
                    q_opt(
                        text(o, "label").unwrap_or_default(),
                        text(o, "description").unwrap_or_default(),
                    )
                })
                .collect();
            Some(Question {
                id: text(item, "id")?,
                header: text(item, "header").unwrap_or_default(),
                question: text(item, "question").unwrap_or_default(),
                options,
                multi_select: false,
                allow_other: item.get("isOther").and_then(Value::as_bool) == Some(true),
                secret: item.get("isSecret").and_then(Value::as_bool) == Some(true),
            })
        })
        .collect()
}

pub(super) fn parse_async_questions(item: &Value) -> Option<Vec<Question>> {
    let questions: Vec<Question> = item
        .get("questions")
        .and_then(Value::as_array)?
        .iter()
        .enumerate()
        .filter_map(|(i, q)| {
            let question = text(q, "title")
                .or_else(|| text(q, "question"))
                .filter(|s| !s.trim().is_empty())?;
            let options: Vec<QuestionOption> = q
                .get("options")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|opt| match opt.as_str() {
                    Some(label) => Some(q_opt(label.to_owned(), String::new())),
                    None => Some(q_opt(
                        text(opt, "label")?,
                        text(opt, "description").unwrap_or_default(),
                    )),
                })
                .collect();
            let allow_other = q
                .get("allowOther")
                .or_else(|| q.get("isOther"))
                .and_then(Value::as_bool)
                .unwrap_or(options.is_empty());
            Some(Question {
                id: text(q, "id").unwrap_or_else(|| i.to_string()),
                header: text(q, "header").unwrap_or_else(|| "Question".to_owned()),
                question,
                multi_select: q
                    .get("multiSelect")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                allow_other,
                secret: q.get("isSecret").and_then(Value::as_bool).unwrap_or(false),
                options,
            })
        })
        .collect();
    (!questions.is_empty()).then_some(questions)
}

pub(super) fn format_async_question_steer(questions: &[Question], answers: &Answers) -> String {
    let mut lines: Vec<String> = questions
        .iter()
        .filter_map(|q| {
            let vals = answers.get(&q.id).filter(|v| !v.is_empty())?;
            let label = if q.question.is_empty() {
                &q.id
            } else {
                &q.question
            };
            Some(format!("{label}: {}", vals.join(", ")))
        })
        .collect();
    if lines.is_empty() {
        lines.extend(
            answers
                .iter()
                .filter(|(_, v)| !v.is_empty())
                .map(|(k, v)| format!("{k}: {}", v.join(", "))),
        );
    }
    lines.join("\n")
}

fn question_response(answers: Option<Answers>) -> Value {
    let map: Map<String, Value> = answers
        .into_iter()
        .flatten()
        .map(|(id, v)| (id, json!({ "answers": v })))
        .collect();
    json!({ "answers": map })
}

pub(super) struct ClassifiedRequest {
    pub(super) kind: ActionKind,
    pub(super) target: String,
    pub(super) summary: String,
    pub(super) paths: Vec<String>,
}

impl ClassifiedRequest {
    pub(super) fn has_no_known_path(&self) -> bool {
        self.kind == ActionKind::FileChange && self.paths.is_empty()
    }

    fn new(kind: ActionKind, target: String, summary: String, paths: Vec<String>) -> Self {
        Self {
            kind,
            target,
            summary,
            paths,
        }
    }

    fn file_change(paths: Vec<String>) -> Self {
        let target = if paths.is_empty() {
            "file changes".to_owned()
        } else {
            paths.join(" ")
        };
        Self::new(
            ActionKind::FileChange,
            target.clone(),
            format!("Change {target}"),
            paths,
        )
    }
}

fn write_roots(params: &Value) -> Vec<String> {
    let Some(fs) = params.pointer("/permissions/fileSystem") else {
        return Vec::new();
    };
    let mut roots: Vec<String> = fs
        .get("write")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|p| p.as_str().unwrap_or("/").to_owned())
        .collect();
    for entry in fs
        .get("entries")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if entry.get("access").and_then(Value::as_str) == Some("write") {
            roots.push(entry_root(entry.get("path")).unwrap_or_else(|| "/".to_owned()));
        }
    }
    roots
}

fn entry_root(path: Option<&Value>) -> Option<String> {
    let path = path?;
    match path.get("type").and_then(Value::as_str)? {
        "path" => text(path, "path"),
        "glob_pattern" => text(path, "pattern"),
        "special" => {
            let v = path.get("value")?;
            match v.get("kind").and_then(Value::as_str)? {
                "root" => Some("/".to_owned()),
                "tmpdir" | "slash_tmp" => Some("/tmp".to_owned()),
                "project_roots" => Some(text(v, "subpath").unwrap_or_else(|| ".".to_owned())),
                "unknown" => text(v, "path"),
                _ => None,
            }
        }
        _ => None,
    }
}

pub(super) fn classify_request(
    method: &str,
    params: &Value,
    mapper: &TurnMapper,
) -> Option<ClassifiedRequest> {
    match method {
        "item/commandExecution/requestApproval" => {
            let target = text(params, "command")
                .or_else(|| text(params, "reason"))
                .unwrap_or_else(|| "command".to_owned());
            let kind = if params
                .get("networkApprovalContext")
                .is_some_and(|c| !c.is_null())
            {
                ActionKind::Network
            } else {
                ActionKind::Command
            };
            Some(ClassifiedRequest::new(
                kind,
                target.clone(),
                format!("Run {target}"),
                Vec::new(),
            ))
        }
        "item/fileChange/requestApproval" => {
            let item = params.get("itemId").and_then(Value::as_str).unwrap_or("");
            let mut paths = mapper.file_paths.get(item).cloned().unwrap_or_default();
            paths.extend(text(params, "grantRoot"));
            Some(ClassifiedRequest::file_change(paths))
        }
        "item/permissions/requestApproval" => {
            let roots = write_roots(params);
            if !roots.is_empty() {
                let target = roots.join(" ");
                return Some(ClassifiedRequest::new(
                    ActionKind::FileChange,
                    target.clone(),
                    format!("Grant write access to {target}"),
                    roots,
                ));
            }
            let kind = if params
                .pointer("/permissions/network")
                .is_some_and(|v| !v.is_null())
            {
                ActionKind::Network
            } else {
                ActionKind::Tool
            };
            let target = text(params, "reason")
                .or_else(|| text(params, "cwd"))
                .unwrap_or_else(|| "additional permissions".to_owned());
            Some(ClassifiedRequest::new(
                kind,
                target.clone(),
                format!("Grant permissions: {target}"),
                Vec::new(),
            ))
        }
        "mcpServer/elicitation/request" if is_tool_approval(params) => {
            let server = text(params, "serverName").unwrap_or_else(|| "an MCP server".to_owned());
            let message = text(params, "message").unwrap_or_default();
            let tool = elicited_tool(params).unwrap_or_else(|| message.clone());
            let summary = if message.is_empty() {
                format!("Use a tool from {server}")
            } else {
                format!("{server}: {message}")
            };
            Some(ClassifiedRequest::new(
                ActionKind::Tool,
                format!("{server}/{tool}"),
                summary,
                Vec::new(),
            ))
        }
        "execCommandApproval" => {
            let target = params
                .get("command")
                .and_then(Value::as_array)
                .map(|p| {
                    p.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_else(|| "command".to_owned());
            Some(ClassifiedRequest::new(
                ActionKind::Command,
                target.clone(),
                format!("Run {target}"),
                Vec::new(),
            ))
        }
        "applyPatchApproval" => {
            let paths = params
                .get("fileChanges")
                .and_then(Value::as_object)
                .map(|c| c.keys().cloned().collect())
                .unwrap_or_default();
            Some(ClassifiedRequest::file_change(paths))
        }
        _ => None,
    }
}

fn elicited_tool(params: &Value) -> Option<String> {
    for ptr in ["/_meta/tool_name", "/_meta/tool", "/_meta/toolName"] {
        if let Some(name) = non_empty_ptr(params, ptr) {
            return Some(name);
        }
    }
    let name = params
        .get("message")?
        .as_str()?
        .split_once("tool \"")?
        .1
        .split_once('"')?
        .0;
    (!name.is_empty()).then(|| name.to_owned())
}

pub(super) fn is_tool_approval(params: &Value) -> bool {
    is_tool_approval_schema(params)
}

#[cfg(test)]
pub(super) fn approval_content(params: &Value) -> Option<Value> {
    approval_content_for(params, ApprovalPersistence::Once)
}

/// The response shape each approval method's schema requires.
pub(super) fn approval_response(method: &str, params: &Value, verdict: &Verdict) -> Value {
    let allowed = verdict.is_allowed();
    match method {
        "mcpServer/elicitation/request" => {
            if !allowed {
                return json!({ "action": "decline", "content": null });
            }
            let persistence = verdict.persistence();
            let Some(content) = approval_content_for(params, persistence) else {
                return json!({ "action": "cancel" });
            };
            let mut reply = json!({ "action": "accept", "content": content });
            let persist = match persistence {
                ApprovalPersistence::Session => Some("session"),
                ApprovalPersistence::Permanent => Some("always"),
                ApprovalPersistence::Once => None,
            };
            if let Some(p) = persist {
                reply["_meta"] = json!({ "persist": p });
            }
            reply
        }
        "item/permissions/requestApproval" => {
            if allowed {
                let mut granted = params.get("permissions").cloned().unwrap_or(json!({}));
                if !write_roots(params).is_empty()
                    && let Some(object) = granted.as_object_mut()
                {
                    object.remove("network");
                }
                json!({ "permissions": granted, "scope": "turn" })
            } else {
                json!({ "permissions": {}, "scope": "turn" })
            }
        }
        "execCommandApproval" | "applyPatchApproval" => {
            json!({ "decision": if allowed { "approved" } else { "denied" } })
        }
        _ => json!({ "decision": if allowed { "accept" } else { "decline" } }),
    }
}

pub(super) fn feedback_params(request: &EngineFeedbackRequest) -> Value {
    let mut params = json!({ "classification": "bug", "includeLogs": request.include_logs });
    let object = params
        .as_object_mut()
        .expect("feedback params are an object");
    for (key, value) in [
        ("reason", &request.reason),
        ("threadId", &request.thread_id),
    ] {
        if let Some(text) = value.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            object.insert(key.into(), json!(text));
        }
    }
    params
}

pub(super) fn feedback_receipt(value: &Value) -> Result<EngineFeedbackReceipt> {
    let thread_id = text(value, "threadId")
        .ok_or_else(|| CoreError::Internal("feedback/upload answered without threadId".into()))?;
    Ok(EngineFeedbackReceipt {
        thread_id,
        prompt_hash: text(value, "promptHash"),
    })
}

#[cfg(test)]
mod elicitation_and_async_tests {
    use super::*;

    #[test]
    fn elicitation_approval_persistence_form_and_async_questions_work() {
        let p: Value = serde_json::from_str(r#"{"serverName":"codex_apps","mode":"form","message":"Allow ChatGPT to use Gmail?","_meta":{"codex_approval_kind":"mcp_tool_call","persist":["session","always"]},"requestedSchema":{"type":"object","required":["scope"],"properties":{"scope":{"type":"string","enum":["once","session","always"]}}}}"#).unwrap();
        let d = elicitation_detail(&p);
        assert!(is_tool_approval(&p) && d["appName"] == "Gmail");
        assert_eq!(d["persistenceOptions"].as_array().unwrap().len(), 3);
        let r = approval_response(
            "mcpServer/elicitation/request",
            &p,
            &Verdict::AllowWith(ApprovalPersistence::Session),
        );
        assert_eq!(
            r,
            json!({"action":"accept","content":{"scope":"session"},"_meta":{"persist":"session"}})
        );
        let f: Value = serde_json::from_str(r#"{"mode":"form","requestedSchema":{"type":"object","required":["count","ok"],"properties":{"count":{"type":"integer"},"ok":{"type":"boolean"},"env":{"type":"string","enum":["prod"],"enumNames":["Production"]}}}}"#).unwrap();
        assert!(!is_tool_approval(&f));
        let (qs, fields) = parse_elicitation_form(&f).unwrap();
        let ans = Answers::from([
            ("count".into(), vec!["42".into()]),
            ("ok".into(), vec!["Yes".into()]),
            ("env".into(), vec!["Production".into()]),
        ]);
        assert_eq!(qs.len(), 3);
        assert_eq!(
            form_content(&fields, &ans),
            Some(json!({"count":42,"ok":true,"env":"prod"}))
        );
        let aqs = parse_async_questions(
            &json!({"delivery":"async","questions":[{"title":"Branch?","options":["main"]}]}),
        )
        .unwrap();
        assert_eq!(
            format_async_question_steer(&aqs, &Answers::from([("0".into(), vec!["main".into()])])),
            "Branch?: main"
        );
    }
}
