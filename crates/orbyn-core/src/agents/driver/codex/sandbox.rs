use std::ffi::OsString;

use orbyn_contracts::{PermissionMode, Question, QuestionOption};
use serde_json::{Map, Value, json};

use super::text;
use crate::agents::console::ConsoleSpec;
use crate::agents::driver::{MCP_SERVER_NAME, RunSpec};
use crate::agents::selection::{CYBER_ACCESS, SERVICE_TIER, STANDARD_TIER};
use crate::conversation::questions::Answers;
use crate::error::{CoreError, Result};
use crate::governance::approvals::ApprovalPersistence;

/// What to send for the tier. `None` leaves it out, which keeps what the thread has,
/// so that happens only when no default could be read. Standard is a clear.
pub(super) fn tier_param(spec: &RunSpec) -> Option<Value> {
    let tier = spec.options.get(SERVICE_TIER)?;
    Some(if tier == STANDARD_TIER {
        Value::Null
    } else {
        json!(tier)
    })
}

/// What to send for `cyberAccessProgram`, when selected.
pub(super) fn cyber_access_param(spec: &RunSpec) -> Option<Value> {
    spec.options
        .get(CYBER_ACCESS)
        .filter(|value| !value.is_empty())
        .map(|value| json!(value))
}

/// Collaboration mode controls native planning/question behavior independently
/// of the sandbox. State it on ordinary turns too, so a resumed session leaves
/// any earlier mode.
pub(super) fn collaboration_mode(spec: &RunSpec, thread: &Value) -> Result<Value> {
    let model = spec
        .model
        .as_deref()
        .filter(|model| !model.is_empty())
        .or_else(|| {
            thread
                .get("model")
                .and_then(Value::as_str)
                .filter(|model| !model.is_empty())
        })
        .ok_or_else(|| {
            CoreError::EngineUnavailable(
                "Codex returned no effective model for collaboration mode.".into(),
            )
        })?;
    let effort = spec
        .effort
        .as_deref()
        .or_else(|| thread.get("reasoningEffort").and_then(Value::as_str));
    Ok(json!({
        "mode": "default",
        "settings": {
            "model": model,
            "reasoning_effort": effort,
            // Use Codex's built-in mode instructions. The thread's separate
            // developerInstructions still carry Orbyn's run context.
            "developer_instructions": null,
        },
    }))
}

/// The thread and each turn run in the selected checkout, the only writable root,
/// so the library stays read-only. Skills reach Codex through the run's MCP tools.
pub(super) fn sandbox_policy(
    sandbox: &str,
    checkout: &std::path::Path,
    mode: PermissionMode,
) -> Value {
    match sandbox {
        "read-only" => json!({ "type": "readOnly" }),
        "danger-full-access" => json!({ "type": "dangerFullAccess" }),
        _ => json!({
            "type": "workspaceWrite",
            "writableRoots": [checkout],
            "networkAccess": mode == PermissionMode::FullAccess,
        }),
    }
}

/// Codex's interactive command line on a run's session, in the thread's checkout.
pub fn console_args(console: &ConsoleSpec<'_>, sandbox: &str) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["resume".into(), console.session.into()];
    if let Some(model) = console.model {
        args.extend(["--model".into(), model.into()]);
    }
    args.extend([
        "--sandbox".into(),
        sandbox.into(),
        "--ask-for-approval".into(),
        "on-request".into(),
        "--cd".into(),
        console.checkout.into(),
    ]);
    args
}

/// Who reviews approvals: Codex's auto-reviewer for `Auto`, the user otherwise.
pub(super) fn approvals_reviewer(mode: PermissionMode) -> &'static str {
    if mode == PermissionMode::Auto {
        "auto_review"
    } else {
        "user"
    }
}

/// Auto mode uses granular policy so MCP elicitations still reach the gate.
pub(super) fn approval_policy(mode: PermissionMode) -> Value {
    match mode {
        PermissionMode::Auto => json!({
            "granular": {
                "mcp_elicitations": true,
                "request_permissions": false,
                "rules": false,
                "sandbox_approval": false,
                "skill_approval": false,
            }
        }),
        PermissionMode::FullAccess => json!("never"),
        _ => json!("on-request"),
    }
}

const MCP_STARTUP_GRACE_MS: u64 = 3_000;

/// A line for the model: connectors Codex loads for the user are not in the top-level
/// tool list but inside its code-mode `exec` tool.
pub(super) const CONNECTOR_NOTE: &str = "With an exec tool, the person's connectors and MCP servers (GitHub, Gmail, Calendar) are mcp__* functions inside it.";

/// The per-run MCP server. Dotted key sets only this entry.
pub(super) fn thread_config(spec: &RunSpec) -> Value {
    let mut config = json!({ "mcp_optional_startup_grace_ms": MCP_STARTUP_GRACE_MS });
    if let Some(url) = &spec.mcp_url {
        config[format!("mcp_servers.{MCP_SERVER_NAME}")] =
            json!({ "url": url, "default_tools_approval_mode": "approve" });
    }
    config
}

pub(super) fn non_empty_ptr(value: &Value, pointer: &str) -> Option<String> {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

pub(super) fn is_url_elicitation(params: &Value) -> bool {
    params.get("mode").and_then(Value::as_str) == Some("url") || params.get("url").is_some()
}

pub(super) fn extract_app_name(params: &Value) -> String {
    const PTRS: [&str; 7] = [
        "/_meta/app_name",
        "/_meta/appName",
        "/_meta/app",
        "/_meta/target/app",
        "/_meta/target/name",
        "/_meta/tool_params/app_name",
        "/_meta/tool_params/app",
    ];
    for ptr in PTRS {
        if let Some(name) = non_empty_ptr(params, ptr) {
            return name;
        }
    }
    if let Some(msg) = params.get("message").and_then(Value::as_str) {
        let t = msg.trim();
        let p = "allow chatgpt to use ";
        if t.len() > p.len() + 1 && t[..p.len()].eq_ignore_ascii_case(p) && t.ends_with('?') {
            let inner = t[p.len()..t.len() - 1].trim();
            if !inner.is_empty() {
                return inner.to_owned();
            }
        }
    }
    for ptr in [
        "/_meta/connector_name",
        "/_meta/connectorName",
        "/serverName",
    ] {
        if let Some(name) = non_empty_ptr(params, ptr) {
            return name;
        }
    }
    "an MCP server".to_owned()
}

fn persistence_scope(value: &str) -> Option<ApprovalPersistence> {
    let lower = value.to_ascii_lowercase();
    if lower.contains("session") {
        Some(ApprovalPersistence::Session)
    } else if ["always", "permanent", "forever", "persistent"]
        .iter()
        .any(|k| lower.contains(k))
    {
        Some(ApprovalPersistence::Permanent)
    } else {
        None
    }
}

fn is_one_time_value(value: &str) -> bool {
    if persistence_scope(value).is_some() {
        return false;
    }
    let norm: String = value
        .trim()
        .to_ascii_lowercase()
        .chars()
        .map(|c| if c == '_' || c == '-' { ' ' } else { c })
        .collect();
    let words: Vec<&str> = norm.split_whitespace().collect();
    matches!(
        words.as_slice(),
        ["once" | "accept" | "approve" | "allow"]
            | ["once" | "accept" | "approve" | "allow", "once" | "this", ..]
    ) && matches!(
        words.as_slice(),
        [_] | [_, "once"] | [_, "once", "only"] | [_, "this", "time"]
    )
}

fn field_options(field: &Value) -> Vec<(String, Option<String>)> {
    if let Some(one_of) = field.get("oneOf").and_then(Value::as_array) {
        return one_of
            .iter()
            .filter_map(|o| {
                Some((
                    text(o, "const")?,
                    text(o, "title").filter(|s| !s.is_empty()),
                ))
            })
            .collect();
    }
    let names = field.get("enumNames").and_then(Value::as_array);
    field
        .get("enum")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
        .filter_map(|(i, v)| {
            let raw = v.as_str()?.to_owned();
            let label = names
                .and_then(|a| a.get(i))
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            Some((raw, label))
        })
        .collect()
}

fn is_persistence_field(key: &str, field: &Value) -> bool {
    persistence_scope(key).is_some()
        || key.eq_ignore_ascii_case("persist")
        || text(field, "title")
            .as_deref()
            .and_then(persistence_scope)
            .is_some()
        || text(field, "description")
            .as_deref()
            .and_then(persistence_scope)
            .is_some()
}

fn is_persistence_or_defaulted(key: &str, field: &Value) -> bool {
    let bool_p = field.get("type").and_then(Value::as_str) == Some("boolean")
        && is_persistence_field(key, field);
    let opts = field_options(field);
    let choice_p = !opts.is_empty()
        && opts
            .iter()
            .all(|(v, _)| persistence_scope(v).is_some() || is_one_time_value(v));
    bool_p || choice_p || field.get("default").is_some_and(|d| !d.is_null())
}

pub(super) fn is_tool_approval_schema(params: &Value) -> bool {
    if is_url_elicitation(params) {
        return false;
    }
    if params
        .pointer("/_meta/codex_approval_kind")
        .is_some_and(|k| !k.is_null())
    {
        return true;
    }
    let Some(schema) = params.get("requestedSchema").and_then(Value::as_object) else {
        return false;
    };
    match schema.get("properties").and_then(Value::as_object) {
        None => true,
        Some(props) => {
            props.is_empty() || props.iter().all(|(k, f)| is_persistence_or_defaulted(k, f))
        }
    }
}

pub(super) fn elicitation_detail(params: &Value) -> Value {
    let (mut sess, mut always, mut once) = (None::<String>, None::<String>, None::<String>);
    if let Some(persist) = params.pointer("/_meta/persist") {
        let iter: Vec<&str> = match persist {
            Value::String(s) => vec![s.as_str()],
            Value::Array(arr) => arr.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        for item in iter {
            match persistence_scope(item) {
                Some(ApprovalPersistence::Session) => {
                    sess.get_or_insert_with(String::new);
                }
                Some(ApprovalPersistence::Permanent) => {
                    always.get_or_insert_with(String::new);
                }
                _ if is_one_time_value(item) => {
                    once.get_or_insert_with(String::new);
                }
                _ => {}
            }
        }
    }
    if params
        .pointer("/_meta/allowPersistentApproval")
        .and_then(Value::as_bool)
        == Some(true)
    {
        always.get_or_insert_with(String::new);
    }
    if let Some(props) = params
        .pointer("/requestedSchema/properties")
        .and_then(Value::as_object)
    {
        for (key, field) in props {
            for (val, label) in field_options(field) {
                let lbl = label.unwrap_or_default();
                match persistence_scope(&val) {
                    Some(ApprovalPersistence::Session) => sess = Some(lbl),
                    Some(ApprovalPersistence::Permanent) => always = Some(lbl),
                    _ if is_one_time_value(&val) => once = Some(lbl),
                    _ => {}
                }
            }
            if field.get("type").and_then(Value::as_str) == Some("boolean")
                && is_persistence_field(key, field)
            {
                always = Some(text(field, "title").unwrap_or_default());
            }
        }
    }
    let mut opts = vec![json!({
        "decision": "once",
        "label": once.filter(|s| !s.is_empty()).unwrap_or_else(|| "Approve".to_owned()),
    })];
    for (scope, lbl, decision, fallback) in [
        (
            ApprovalPersistence::Session,
            sess,
            "acceptForSession",
            "Always allow this session",
        ),
        (
            ApprovalPersistence::Permanent,
            always,
            "acceptAlways",
            "Always allow",
        ),
    ] {
        if let Some(lbl) = lbl
            && approval_content_for(params, scope).is_some()
        {
            opts.push(json!({
                "decision": decision,
                "label": if lbl.is_empty() { fallback.to_owned() } else { lbl }
            }));
        }
    }
    let mut detail = params.clone();
    if let Some(obj) = detail.as_object_mut() {
        obj.insert("appName".into(), json!(extract_app_name(params)));
        obj.insert("persistenceOptions".into(), Value::Array(opts));
    }
    detail
}

pub(super) struct FormField {
    key: String,
    kind: String,
    required: bool,
    default: Option<Value>,
    choices: Vec<(String, Value)>,
}

pub(super) fn parse_elicitation_form(params: &Value) -> Option<(Vec<Question>, Vec<FormField>)> {
    let schema = params.get("requestedSchema")?.as_object()?;
    let props = schema
        .get("properties")?
        .as_object()
        .filter(|p| !p.is_empty())?;
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let (mut questions, mut fields) = (Vec::new(), Vec::new());
    for (key, field) in props {
        let kind = text(field, "type").unwrap_or_else(|| "string".to_owned());
        let opts = field_options(field);
        let (q_options, choices, allow_other) = if !opts.is_empty() {
            let qo = opts
                .iter()
                .map(|(v, l)| QuestionOption {
                    label: l.clone().unwrap_or_else(|| v.clone()),
                    description: String::new(),
                })
                .collect();
            let ch = opts
                .into_iter()
                .map(|(v, l)| (l.unwrap_or_else(|| v.clone()), Value::String(v)))
                .collect();
            (qo, ch, false)
        } else if kind == "boolean" {
            let qo = ["Yes", "No"]
                .into_iter()
                .map(|l| QuestionOption {
                    label: l.to_owned(),
                    description: String::new(),
                })
                .collect();
            (qo, Vec::new(), false)
        } else {
            (Vec::new(), Vec::new(), true)
        };
        questions.push(Question {
            id: key.clone(),
            header: text(field, "title")
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| key.clone()),
            question: text(field, "description")
                .filter(|s| !s.is_empty())
                .or_else(|| text(field, "title").filter(|s| !s.is_empty()))
                .unwrap_or_else(|| key.clone()),
            options: q_options,
            multi_select: false,
            allow_other,
            secret: text(field, "format").as_deref() == Some("password"),
        });
        fields.push(FormField {
            key: key.clone(),
            kind,
            required: required.contains(&key.as_str()),
            default: field.get("default").filter(|d| !d.is_null()).cloned(),
            choices,
        });
    }
    Some((questions, fields))
}

pub(super) fn form_content(fields: &[FormField], answers: &Answers) -> Option<Value> {
    let mut content = Map::new();
    for field in fields {
        let Some(raw) = answers
            .get(&field.key)
            .and_then(|v| v.first())
            .map(String::as_str)
            .filter(|s| !s.trim().is_empty())
        else {
            if field.required {
                return None;
            }
            if let Some(d) = &field.default {
                content.insert(field.key.clone(), d.clone());
            }
            continue;
        };
        let value = if !field.choices.is_empty() {
            field
                .choices
                .iter()
                .find(|(lbl, val)| lbl == raw || val.as_str() == Some(raw))
                .map(|(_, val)| val.clone())?
        } else {
            match field.kind.as_str() {
                "boolean" => match raw.trim().to_ascii_lowercase().as_str() {
                    "true" | "yes" | "1" => Value::Bool(true),
                    "false" | "no" | "0" => Value::Bool(false),
                    _ => return None,
                },
                "integer" => json!(raw.trim().parse::<i64>().ok()?),
                "number" => json!(raw.trim().parse::<f64>().ok().filter(|n| n.is_finite())?),
                _ => Value::String(raw.to_owned()),
            }
        };
        content.insert(field.key.clone(), value);
    }
    Some(Value::Object(content))
}

pub(super) fn approval_content_for(
    params: &Value,
    persistence: ApprovalPersistence,
) -> Option<Value> {
    let Some(schema) = params.get("requestedSchema") else {
        return Some(Value::Null);
    };
    let required: Vec<&str> = schema
        .get("required")
        .and_then(Value::as_array)
        .map(|l| l.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let Some(properties) = schema
        .get("properties")
        .and_then(Value::as_object)
        .filter(|p| !p.is_empty())
    else {
        return required.is_empty().then_some(Value::Null);
    };
    let mut content = Map::new();
    let chain: &[Option<ApprovalPersistence>] = match persistence {
        ApprovalPersistence::Permanent => &[
            Some(ApprovalPersistence::Permanent),
            Some(ApprovalPersistence::Session),
            None,
        ],
        ApprovalPersistence::Session => &[Some(ApprovalPersistence::Session), None],
        ApprovalPersistence::Once => &[None],
    };
    for (name, field) in properties {
        let opts = field_options(field);
        let chosen = chain.iter().find_map(|target| {
            opts.iter().find_map(|(val, _)| {
                let matched = match target {
                    Some(scope) => persistence_scope(val) == Some(*scope),
                    None => is_one_time_value(val),
                };
                matched.then(|| val.clone())
            })
        });
        if let Some(val) = chosen {
            content.insert(name.clone(), Value::String(val));
        } else if field.get("type").and_then(Value::as_str) == Some("boolean")
            && is_persistence_field(name, field)
        {
            content.insert(
                name.clone(),
                Value::Bool(persistence == ApprovalPersistence::Permanent),
            );
        } else if let Some(default) = field.get("default").filter(|d| !d.is_null()) {
            content.insert(name.clone(), default.clone());
        } else if required.contains(&name.as_str()) {
            return None;
        }
    }
    (!required.iter().any(|k| !content.contains_key(*k))).then_some(Value::Object(content))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approvals_reviewer_and_policy_match_permission_modes() {
        assert_eq!(approvals_reviewer(PermissionMode::Auto), "auto_review");
        assert_eq!(approvals_reviewer(PermissionMode::Supervised), "user");
        assert_eq!(approvals_reviewer(PermissionMode::AutoEdits), "user");
        assert_eq!(approvals_reviewer(PermissionMode::FullAccess), "user");

        assert_eq!(
            approval_policy(PermissionMode::Auto),
            json!({
                "granular": {
                    "mcp_elicitations": true,
                    "request_permissions": false,
                    "rules": false,
                    "sandbox_approval": false,
                    "skill_approval": false,
                }
            })
        );
        assert_eq!(approval_policy(PermissionMode::FullAccess), json!("never"));
        assert_eq!(
            approval_policy(PermissionMode::Supervised),
            json!("on-request")
        );
    }
}
