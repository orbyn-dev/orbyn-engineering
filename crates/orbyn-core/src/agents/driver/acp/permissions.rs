use std::sync::{Arc, Mutex};

use orbyn_contracts::{ActionKind, AgUiEvent};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

use super::METHOD_NOT_FOUND;
use super::antigravity::{
    COMMAND_INPUT_KEYS, ClientDisposition, EDIT_PATH_KEYS, answer_elicitation, answer_user_input,
    attach_security_warning, classify_error_message, client_disposition, current_run_context,
    extract_elicitation_form, extract_user_input_question, first_non_blank_str,
};
use crate::agents::driver::rpc::RpcClient;
use crate::agents::driver::{EngineEvent, EngineOutcome, ask_paths};
use crate::governance::approvals::Verdict;

/// Shared slot holding the most recent policy/Autopilot denial reason for a run,
/// so if an ACP agent cancels the turn after `reject_once`, Orbyn surfaces the real
/// denial reason instead of reporting a silent user cancellation.
pub(super) type DenialSlot = Arc<Mutex<Option<String>>>;

/// How the turn that answered our prompt ended. `stopReason` is required by the
/// protocol, so a reply without a known one is not proof of success: the run fails
/// plainly instead of looking finished. A reply with no output at all is
/// the run pump's to report ("No reply"), never hidden here, unless it also used
/// no tokens: see `stop_outcome_after`.
pub(super) fn stop_outcome(reply: &Value) -> EngineOutcome {
    match reply.get("stopReason").and_then(Value::as_str) {
        Some("end_turn") => EngineOutcome::Completed,
        Some("cancelled") => EngineOutcome::Cancelled,
        Some("max_tokens") => stopped("it ran out of tokens"),
        Some("max_turn_requests") => stopped("it reached its limit of model requests for one turn"),
        Some("refusal") => refusal_outcome(reply),
        Some(reason) => stopped(&format!("it gave the reason \"{reason}\"")),
        None => stopped("it did not say why"),
    }
}

fn refusal_detail(reply: &Value) -> Option<String> {
    for pointer in [
        "/error/message",
        "/message",
        "/reason",
        "/_meta/error/message",
        "/_meta/refusal",
        "/_meta/reason",
    ] {
        if let Some(text) = reply
            .pointer(pointer)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(text.to_owned());
        }
    }
    None
}

fn refusal_outcome(reply: &Value) -> EngineOutcome {
    let msg = match refusal_detail(reply) {
        Some(detail) => classify_error_message(&detail).unwrap_or_else(|| {
            format!(
                "The provider refused this request due to content-filter or policy restrictions ({detail}). \
                 Modify your prompt or run /compact to clear earlier context, then try again."
            )
        }),
        None => "The provider refused this request due to content-filter or policy restrictions. \
                 Modify your prompt or run /compact to clear earlier context, then try again."
            .to_owned(),
    };
    EngineOutcome::Failed(msg)
}

/// `stop_outcome`, told how many events the agent sent during the turn and which program it
/// is. An `end_turn` that sent nothing and reports no `usage` never ran: OpenCode 1.15.10
/// answers that way when a newer OpenCode already migrated its database and its own prompt
/// handler fails. Asking the person to send again cannot help, so name the program and
/// version. A turn that ran reports its tokens even when it said nothing, and stays the run
/// pump's "No reply".
pub(super) fn stop_outcome_after(reply: &Value, sent: usize, agent: &str) -> EngineOutcome {
    match stop_outcome(reply) {
        EngineOutcome::Completed if sent == 0 && reply.get("usage").is_none() => {
            EngineOutcome::Failed(format!(
                "{agent} ended the turn without running it. Check its log or update it."
            ))
        }
        outcome => outcome,
    }
}

/// Like `stop_outcome_after`, except `/compact` may legitimately finish silently with `end_turn`.
pub(super) fn stop_outcome_for(
    reply: &Value,
    sent: usize,
    agent: &str,
    kind: crate::agents::driver::RunKind,
) -> EngineOutcome {
    if kind == crate::agents::driver::RunKind::Compact {
        stop_outcome(reply)
    } else {
        stop_outcome_after(reply, sent, agent)
    }
}

fn stopped(why: &str) -> EngineOutcome {
    EngineOutcome::Failed(format!("The agent stopped before finishing: {why}."))
}

pub(super) fn answer_request(
    rpc: &RpcClient,
    events: &mpsc::Sender<EngineEvent>,
    cancel: &CancellationToken,
    last_denial: Option<&DenialSlot>,
    id: Value,
    method: String,
    params: Value,
) {
    let rpc = rpc.clone();
    let run_ctx = current_run_context();
    if matches!(
        method.as_str(),
        "elicitation/create" | "session/elicitation" | "unstable_session/elicitation"
    ) && let Some(form) = extract_elicitation_form(&params)
    {
        let (events, cancel) = (events.clone(), cancel.clone());
        tokio::spawn(async move { answer_elicitation(&rpc, id, form, &events, &cancel).await });
        return;
    }
    if method != "session/request_permission" {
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
    }
    let (events, cancel, last_denial) = (events.clone(), cancel.clone(), last_denial.cloned());
    tokio::spawn(async move {
        if let Some(iq) = extract_user_input_question(&params) {
            answer_user_input(&rpc, id, iq, &events, &cancel).await;
            return;
        }
        let (kind, target, summary) = classify(&params);
        let paths = gate_paths(&params, kind);
        let verdict = match client_disposition(run_ctx, &params, kind, &paths) {
            ClientDisposition::Allow => Verdict::Allow,
            ClientDisposition::Deny(reason) => Verdict::Deny(reason),
            ClientDisposition::Ask => {
                let mut detail = params.clone();
                attach_security_warning(&mut detail);
                ask_paths(&events, kind, target, summary, detail, paths).await
            }
        };
        if let Verdict::Deny(reason) = &verdict
            && !cancel.is_cancelled()
            && !reason.trim().is_empty()
        {
            if let Some(slot) = &last_denial {
                *slot
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(reason.clone());
            }
            let id_str = params
                .pointer("/toolCall/toolCallId")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let ev = AgUiEvent::Custom {
                name: "permission.denied".into(),
                value: json!({ "toolCallId": id_str, "reason": reason }),
            };
            let _ = events.send(ev.into()).await;
        }
        let outcome = permission_outcome(&params, &verdict, cancel.is_cancelled());
        let _ = rpc.respond(id, json!({ "outcome": outcome })).await;
    });
}

/// Picks the option that matches the verdict. Fails closed: with no matching
/// option the request is reported cancelled, never allowed.
///
/// An allow answers with a one-time grant only: `allow_always` is the agent keeping the
/// permission for good, which this approval did not ask for, so an option set that offers no
/// `allow_once` is cancelled rather than remembered.
pub(super) fn permission_outcome(params: &Value, verdict: &Verdict, cancelled: bool) -> Value {
    if cancelled {
        return json!({ "outcome": "cancelled" });
    }
    let wanted: &[&str] = if verdict.is_allowed() {
        &["allow_once"]
    } else {
        &["reject_once", "reject_always"]
    };
    let options = params
        .get("options")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    wanted
        .iter()
        .find_map(|kind| {
            options
                .iter()
                .find(|option| option.get("kind").and_then(Value::as_str) == Some(kind))
        })
        .and_then(|option| option.get("optionId").and_then(Value::as_str))
        .filter(|id| !id.trim().is_empty())
        .map_or_else(
            || json!({ "outcome": "cancelled" }),
            |id| json!({ "outcome": "selected", "optionId": id }),
        )
}

fn strip_file_scheme(raw: &str) -> &str {
    raw.strip_prefix("file://").unwrap_or(raw)
}

fn kiro_meta(params: &Value) -> Option<&serde_json::Map<String, Value>> {
    params.pointer("/_meta/kiro").and_then(Value::as_object)
}

fn kiro_turn_approval_files(params: &Value) -> Option<Vec<String>> {
    let kiro = kiro_meta(params)?;
    if kiro.get("type").and_then(Value::as_str) != Some("turn_approval") {
        return None;
    }
    let mut files = Vec::new();
    for entry in kiro
        .get("files")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let raw = entry
            .as_str()
            .or_else(|| entry.get("path").and_then(Value::as_str));
        let Some(path) = raw
            .map(str::trim)
            .map(strip_file_scheme)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if !files.iter().any(|seen| seen == path) {
            files.push(path.to_owned());
        }
    }
    Some(files)
}

fn kiro_consent(params: &Value) -> Option<(String, Option<&str>)> {
    let kiro = kiro_meta(params)?;
    if kiro.get("type").and_then(Value::as_str) == Some("turn_approval") {
        return None;
    }
    let consent = kiro.get("consent").and_then(Value::as_object)?;
    let resource = consent
        .get("resource")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let capability = consent
        .get("capability")
        .and_then(Value::as_str)
        .or_else(|| kiro.get("toolId").and_then(Value::as_str));
    Some((resource.to_owned(), capability))
}

/// Every file a file-changing request names, so the gate scope-checks all of them.
/// Empty for any other kind, and for a file change that names none: that one is
/// declined by the caller, never gated as a path derived from its title.
///
/// `locations` is the protocol's own list, but some engines name a file only in `rawInput`:
/// a move's `destination` or a single `filePath`/`file_path`/`path` field (Grok Build sends
/// `file_path` and no `locations`), and Kiro names files under `_meta.kiro`. Those are files
/// the request touches too, so they are collected and scope-checked; a duplicate is listed once.
pub(super) fn gate_paths(params: &Value, kind: ActionKind) -> Vec<String> {
    if kind != ActionKind::FileChange {
        return Vec::new();
    }
    let mut paths: Vec<String> = Vec::new();
    let mut add = |path: &str| {
        if !paths.iter().any(|seen| seen == path) {
            paths.push(path.to_owned());
        }
    };
    for location in params
        .pointer("/toolCall/locations")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        if let Some(path) = location.get("path").and_then(Value::as_str) {
            let normalized = strip_file_scheme(path).trim();
            if !normalized.is_empty() {
                add(normalized);
            }
        }
    }
    for field in EDIT_PATH_KEYS {
        if let Some(path) = params
            .pointer(&format!("/toolCall/rawInput/{field}"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            add(path);
        }
    }
    if let Some(files) = kiro_turn_approval_files(params) {
        for file in files {
            add(&file);
        }
    }
    if let Some((resource, Some("fs_write"))) = kiro_consent(params) {
        let normalized = strip_file_scheme(&resource).trim();
        if !normalized.is_empty() {
            add(normalized);
        }
    }
    paths
}

pub(super) fn classify(params: &Value) -> (ActionKind, String, String) {
    let call = params.get("toolCall").cloned().unwrap_or(Value::Null);
    let title = call
        .get("title")
        .or_else(|| params.get("title"))
        .and_then(Value::as_str)
        .unwrap_or("Agent action")
        .to_owned();
    if let Some(files) = kiro_turn_approval_files(params) {
        let target = files.first().cloned().unwrap_or_else(|| title.clone());
        let summary = if files.is_empty() {
            title
        } else {
            files.join("\n")
        };
        return (ActionKind::FileChange, target, summary);
    }
    let path = call
        .pointer("/locations/0/path")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| first_non_blank_str(call.get("rawInput"), EDIT_PATH_KEYS).map(str::to_owned));
    let command = first_non_blank_str(call.get("rawInput"), COMMAND_INPUT_KEYS).map(str::to_owned);
    let tool_kind = call.get("kind").and_then(Value::as_str);
    let (kind, target, summary) = match tool_kind {
        Some("execute") => (
            ActionKind::Command,
            command.clone().unwrap_or_else(|| title.clone()),
            title.clone(),
        ),
        Some("edit" | "delete" | "move") => (
            ActionKind::FileChange,
            path.clone().unwrap_or_else(|| title.clone()),
            title.clone(),
        ),
        Some("fetch" | "search") => (ActionKind::Network, title.clone(), title.clone()),
        _ => (ActionKind::Tool, title.clone(), title.clone()),
    };

    if let Some((resource, capability)) = kiro_consent(params) {
        let has_structured_detail = command.is_some() || path.is_some();
        let normalized = strip_file_scheme(&resource).trim().to_owned();
        match capability {
            Some("fs_write") => {
                let kind = if matches!(tool_kind, Some("execute" | "fetch" | "search")) {
                    kind
                } else {
                    ActionKind::FileChange
                };
                let target = path.unwrap_or_else(|| {
                    if normalized.is_empty() {
                        resource.clone()
                    } else {
                        normalized
                    }
                });
                let summary = if has_structured_detail {
                    title
                } else {
                    resource
                };
                return (kind, target, summary);
            }
            Some("fs_read") => {
                let kind = if matches!(
                    tool_kind,
                    Some("execute" | "edit" | "delete" | "move" | "fetch" | "search")
                ) {
                    kind
                } else {
                    ActionKind::Tool
                };
                let target = path.unwrap_or_else(|| {
                    if normalized.is_empty() {
                        resource.clone()
                    } else {
                        normalized
                    }
                });
                let summary = if has_structured_detail {
                    title
                } else {
                    format!("Read {resource}")
                };
                return (kind, target, summary);
            }
            _ if !has_structured_detail => {
                let summary = if tool_kind == Some("read") {
                    format!("Read {resource}")
                } else {
                    resource.clone()
                };
                return (kind, resource, summary);
            }
            _ => {}
        }
    }

    let file = call.pointer("/rawInput/path").and_then(Value::as_str);
    if let (Some("read"), "read", Some(path)) = (tool_kind, target.as_str(), file) {
        return (kind, target, format!("Read {path}"));
    }
    (kind, target, summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kiro_turn_approval_classifies_and_deduplicates_files() {
        let params = json!({
            "title": "Review changes",
            "_meta": {
                "kiro": {
                    "type": "turn_approval",
                    "files": [
                        "file:///repo/src/lib.rs",
                        { "path": "/repo/src/lib.rs" },
                        { "path": "/repo/src/main.rs" },
                        "   ",
                        { "path": "file:///repo/src/main.rs" }
                    ]
                }
            }
        });
        let (kind, target, summary) = classify(&params);
        assert_eq!(kind, ActionKind::FileChange);
        assert_eq!(target, "/repo/src/lib.rs");
        assert_eq!(summary, "/repo/src/lib.rs\n/repo/src/main.rs");
        assert_eq!(
            gate_paths(&params, kind),
            vec!["/repo/src/lib.rs", "/repo/src/main.rs"]
        );
    }

    #[test]
    fn kiro_consent_fs_write_classifies_as_file_change_and_populates_gate_paths() {
        let params = json!({
            "toolCall": { "title": "Write file" },
            "_meta": {
                "kiro": {
                    "toolId": "fs_write",
                    "consent": {
                        "resource": "file:///repo/Cargo.toml"
                    }
                }
            }
        });
        let (kind, target, summary) = classify(&params);
        assert_eq!(kind, ActionKind::FileChange);
        assert_eq!(target, "/repo/Cargo.toml");
        assert_eq!(summary, "file:///repo/Cargo.toml");
        assert_eq!(gate_paths(&params, kind), vec!["/repo/Cargo.toml"]);
    }

    #[test]
    fn kiro_consent_fs_read_classifies_as_tool_with_read_summary() {
        let params = json!({
            "toolCall": { "title": "Read file" },
            "_meta": {
                "kiro": {
                    "consent": {
                        "capability": "fs_read",
                        "resource": "/etc/hosts"
                    }
                }
            }
        });
        let (kind, target, summary) = classify(&params);
        assert_eq!(kind, ActionKind::Tool);
        assert_eq!(target, "/etc/hosts");
        assert_eq!(summary, "Read /etc/hosts");
        assert!(gate_paths(&params, kind).is_empty());
    }

    #[test]
    fn kiro_consent_fallback_uses_resource_only_without_command_or_location() {
        let bare = json!({
            "toolCall": { "title": "Run tool" },
            "_meta": {
                "kiro": {
                    "toolId": "mcp_fetch",
                    "consent": {
                        "resource": "https://example.test/api"
                    }
                }
            }
        });
        let (kind, target, summary) = classify(&bare);
        assert_eq!(kind, ActionKind::Tool);
        assert_eq!(target, "https://example.test/api");
        assert_eq!(summary, "https://example.test/api");

        let with_command = json!({
            "toolCall": {
                "kind": "execute",
                "title": "Run cargo test",
                "rawInput": { "command": "cargo test" }
            },
            "_meta": {
                "kiro": {
                    "toolId": "shell",
                    "consent": {
                        "resource": "ignored-when-command-exists"
                    }
                }
            }
        });
        let (kind, target, summary) = classify(&with_command);
        assert_eq!(kind, ActionKind::Command);
        assert_eq!(target, "cargo test");
        assert_eq!(summary, "Run cargo test");
    }

    #[test]
    fn permission_outcome_fails_closed_when_only_allow_always_is_offered() {
        let params = json!({
            "options": [
                { "kind": "allow_always", "optionId": "always-1" },
                { "kind": "reject_once", "optionId": "deny-1" }
            ]
        });
        assert_eq!(
            permission_outcome(&params, &Verdict::Allow, false),
            json!({ "outcome": "cancelled" })
        );

        let with_once = json!({
            "options": [
                { "kind": "allow_always", "optionId": "always-1" },
                { "kind": "allow_once", "optionId": "once-1" }
            ]
        });
        assert_eq!(
            permission_outcome(&with_once, &Verdict::Allow, false),
            json!({ "outcome": "selected", "optionId": "once-1" })
        );

        let blank_once = json!({
            "options": [
                { "kind": "allow_once", "optionId": "   " }
            ]
        });
        assert_eq!(
            permission_outcome(&blank_once, &Verdict::Allow, false),
            json!({ "outcome": "cancelled" })
        );
    }

    #[test]
    fn gate_paths_strips_file_scheme_from_locations_and_dedupes_with_kiro_files() {
        let params = json!({
            "toolCall": {
                "kind": "edit",
                "locations": [{ "path": "file:///work/a.ts" }]
            },
            "_meta": {
                "kiro": {
                    "type": "turn_approval",
                    "files": ["file:///work/a.ts"]
                }
            }
        });
        assert_eq!(
            gate_paths(&params, ActionKind::FileChange),
            vec!["/work/a.ts"]
        );
    }
}
