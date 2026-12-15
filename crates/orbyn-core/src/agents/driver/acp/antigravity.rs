use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::path::Path;

use orbyn_contracts::{ActionKind, PermissionMode, Question, QuestionOption};
use serde_json::{Map, Value, json};

use crate::agents::driver::MCP_SERVER_NAME;
use crate::agents::driver::pipes::{EngineProcess, StderrTail};
use crate::conversation::questions::Answers;
use crate::error::{CoreError, Result};
use crate::host::confine::Confinement;
use crate::host::process::{ManagedChild, ResolvedCommand, engine_command};
use crate::tools::mcp::OWN_TOOL_PREFIX;

pub(crate) const FAMILY: &str = "antigravity";

pub(crate) fn is_antigravity(family: &str) -> bool {
    family == FAMILY
}

pub(crate) const STRIPPED_ENV_VARS: [&str; 18] = [
    "GEMINI_API_KEY",
    "GOOGLE_API_KEY",
    "GOOGLE_APPLICATION_CREDENTIALS",
    "GOOGLE_CLOUD_PROJECT",
    "GOOGLE_CLOUD_LOCATION",
    "GOOGLE_CLOUD_QUOTA_PROJECT",
    "GOOGLE_GENAI_USE_VERTEXAI",
    "GCLOUD_PROJECT",
    "CLOUDSDK_CORE_PROJECT",
    "AGY_ACP_CCPA_PROJECT",
    "AGY_ACP_ENABLE_OAUTH",
    "GEMINI_HOME",
    "AGY_ACP_FORCE_FILE_STORAGE",
    "AGY_CLI_DISABLE_AUTO_UPDATE",
    "BROWSER",
    "PYTHONUNBUFFERED",
    "ELECTRON_RUN_AS_NODE",
    "CHROME_CRASHPAD_PIPE_NAME",
];

pub(crate) const COMMAND_INPUT_KEYS: &[&str] =
    &["CommandLine", "command_line", "commandLine", "command"];
pub(crate) const EDIT_PATH_KEYS: &[&str] = &[
    "TargetFile",
    "target_file",
    "AbsolutePath",
    "absolute_path",
    "Path",
    "filePath",
    "file_path",
    "path",
    "destination",
];

const SECURITY_WARNING_LIMIT: usize = 512;
const QUESTION_LABEL_LIMIT: usize = 512;
const QUESTION_TEXT_LIMIT: usize = 8_000;
const NO_BROWSER_PREFIX: &str = "No browser is available here";
const SUBSCRIPTION_MARKER: &str = "SUBSCRIPTION_REQUIRED";
const SUBSCRIPTION_MESSAGE: &str =
    "Google requires an eligible Antigravity subscription for this account.";
const NO_BROWSER_MESSAGE: &str =
    "Antigravity is not signed in. Run `agy acp --login` in a terminal, then try again.";

pub(crate) fn is_stripped_env_var(name: &str) -> bool {
    STRIPPED_ENV_VARS
        .iter()
        .any(|c| name.eq_ignore_ascii_case(c))
}

pub(crate) fn stripped_inherited_keys(inherited: &[(OsString, OsString)]) -> Vec<OsString> {
    inherited
        .iter()
        .filter(|(k, _)| is_stripped_env_var(&k.to_string_lossy()))
        .map(|(k, _)| k.clone())
        .collect()
}

#[cfg(test)]
pub(crate) fn resolved_env(
    inherited: &[(OsString, OsString)],
    custom: &[(&str, &str)],
) -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = inherited
        .iter()
        .filter(|(k, _)| !is_stripped_env_var(&k.to_string_lossy()))
        .cloned()
        .collect();
    let set = |env: &mut Vec<(OsString, OsString)>, key: &str, value: &str| {
        env.retain(|(existing, _)| !existing.to_string_lossy().eq_ignore_ascii_case(key));
        env.push((OsString::from(key), OsString::from(value)));
    };
    set(&mut env, "AGY_CLI_DISABLE_AUTO_UPDATE", "true");
    for (k, v) in custom {
        set(&mut env, k, v);
    }
    env
}

pub(super) fn spawn_confined(
    command: &ResolvedCommand,
    args: &[OsString],
    cwd: &Path,
    env: &[(&str, &str)],
    confine: Option<&Confinement>,
) -> Result<EngineProcess> {
    let mut wrapped;
    let command = match confine {
        Some(c) => {
            wrapped = command.clone();
            c.for_program(&command.program).wrap(&mut wrapped)?;
            &wrapped
        }
        None => command,
    };
    let mut builder = engine_command(command, args, cwd);
    let inherited: Vec<(OsString, OsString)> = std::env::vars_os().collect();
    for key in stripped_inherited_keys(&inherited) {
        builder.env_remove(key);
    }
    builder.env("AGY_CLI_DISABLE_AUTO_UPDATE", "true");
    builder.envs(env.iter().copied());
    if let Some(c) = confine {
        c.scrub_env(builder.as_std_mut());
    }
    let mut child = ManagedChild::spawn(builder)
        .map_err(|e| CoreError::EngineUnavailable(format!("Could not start engine: {e}")))?;
    let h = child.child_mut();
    let missing = || CoreError::Internal("child stdio was not piped".into());
    let (stdin, stdout, mut stderr) = (
        h.stdin.take().ok_or_else(missing)?,
        h.stdout.take().ok_or_else(missing)?,
        h.stderr.take().ok_or_else(missing)?,
    );
    if let Ok(rt) = tokio::runtime::Handle::try_current() {
        rt.spawn(async move {
            use tokio::io::AsyncReadExt;
            let mut buf = [0u8; 4096];
            while matches!(stderr.read(&mut buf).await, Ok(n) if n > 0) {}
        });
    }
    Ok(EngineProcess {
        child,
        stdin,
        stdout,
        stderr: StderrTail::default(),
    })
}

#[derive(Clone, Copy, Debug)]
pub(super) struct AcpRunContext {
    pub(super) mode: PermissionMode,
    pub(super) antigravity: bool,
}

tokio::task_local! {
    static RUN_CONTEXT: AcpRunContext;
}

pub(super) fn with_run_context<F: std::future::Future>(
    family: &str,
    mode: PermissionMode,
    work: F,
) -> impl std::future::Future<Output = F::Output> + use<F> {
    RUN_CONTEXT.scope(
        AcpRunContext {
            mode,
            antigravity: is_antigravity(family),
        },
        work,
    )
}

pub(super) fn current_run_context() -> Option<AcpRunContext> {
    RUN_CONTEXT.try_with(|ctx| *ctx).ok()
}

pub(crate) fn parse_version(version: &str) -> Option<(u64, u64, u64)> {
    let trimmed = version.trim();
    let rest = trimmed
        .strip_prefix("agy_acp_server_")
        .or_else(|| trimmed.strip_prefix('v'))
        .unwrap_or(trimmed);
    let mut parts = rest.split('.');
    let num = |s: &str| {
        let digits: String = s.chars().take_while(char::is_ascii_digit).collect();
        (!digits.is_empty()).then(|| digits.parse().ok()).flatten()
    };
    Some((
        num(parts.next()?)?,
        num(parts.next()?)?,
        num(parts.next()?)?,
    ))
}

pub(crate) fn session_meta(init: &Value, has_orbyn_mcp: bool) -> Option<Value> {
    let version =
        has_orbyn_mcp.then(|| init.pointer("/agentInfo/version").and_then(Value::as_str))??;
    (parse_version(version)? >= (1, 5, 26))
        .then(|| json!({ "antigravity": { "eagerMcpServers": [MCP_SERVER_NAME] } }))
}

pub(crate) fn available_mode_ids(session: &Value) -> Vec<&str> {
    let from_modes: Vec<&str> = session
        .pointer("/modes/availableModes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|m| m.get("id").and_then(Value::as_str))
        .collect();
    if !from_modes.is_empty() {
        return from_modes;
    }
    session
        .get("configOptions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .find(|opt| opt.get("category").and_then(Value::as_str) == Some("mode"))
        .and_then(|opt| opt.get("options").and_then(Value::as_array))
        .into_iter()
        .flatten()
        .filter_map(|e| e.get("value").and_then(Value::as_str))
        .collect()
}

pub(crate) fn advertises_auto_mode(session: &Value) -> bool {
    available_mode_ids(session).contains(&"auto")
}

#[cfg(test)]
pub(crate) fn offered_permission_modes(session: &Value) -> Vec<PermissionMode> {
    crate::agents::permission_modes::offered_for_session(FAMILY, &available_mode_ids(session))
}

pub(crate) fn resolve_wire_mode(
    session: &Value,
    spec_mode: PermissionMode,
    explicit_mode: Option<&str>,
) -> Option<String> {
    let has_auto = advertises_auto_mode(session);
    if let Some(raw) = explicit_mode {
        let resolved = match raw {
            "yolo" | "auto_edit" | "full_access" | "auto_edits" | "supervised" => "default",
            "auto" => {
                if has_auto {
                    "auto"
                } else {
                    "default"
                }
            }
            other => other,
        };
        return Some(resolved.to_owned());
    }
    if spec_mode == PermissionMode::Auto && has_auto {
        return Some("auto".to_owned());
    }
    available_mode_ids(session)
        .contains(&"default")
        .then(|| "default".to_owned())
}

pub(crate) fn host_wire_mode(explicit_mode: Option<&str>, spec_mode: PermissionMode) -> String {
    match explicit_mode {
        Some("yolo" | "auto_edit" | "full_access" | "auto_edits" | "supervised") => {
            "default".into()
        }
        Some(other) => other.to_owned(),
        None if spec_mode == PermissionMode::Auto => "auto".into(),
        None => "default".into(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ErrorKind {
    AuthNoBrowser(String),
    SubscriptionRequired(String),
}

pub(crate) fn classify_rpc_error(code: Option<i64>, message: &str) -> Option<ErrorKind> {
    if message.contains(SUBSCRIPTION_MARKER) {
        Some(ErrorKind::SubscriptionRequired(
            SUBSCRIPTION_MESSAGE.to_owned(),
        ))
    } else if code == Some(-32603) && message.trim_start().starts_with(NO_BROWSER_PREFIX) {
        Some(ErrorKind::AuthNoBrowser(NO_BROWSER_MESSAGE.to_owned()))
    } else {
        None
    }
}

pub(crate) fn classify_error_message(message: &str) -> Option<String> {
    if message.contains(SUBSCRIPTION_MARKER) {
        Some(SUBSCRIPTION_MESSAGE.to_owned())
    } else if message.trim_start().starts_with(NO_BROWSER_PREFIX) {
        Some(NO_BROWSER_MESSAGE.to_owned())
    } else {
        None
    }
}

fn bound_text(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let prefix: String = text.chars().take(limit.saturating_sub(3)).collect();
    format!("{prefix}...")
}

pub(crate) fn extract_security_warning(params: &Value) -> Option<String> {
    let options = params.get("options").and_then(Value::as_array)?;
    let read = |opt: &Value| {
        let w = opt.pointer("/_meta/agy.security.warning")?;
        let text = non_empty_str(w.get("message")).or_else(|| non_empty_str(w.get("title")))?;
        Some(bound_text(text, SECURITY_WARNING_LIMIT))
    };
    options
        .iter()
        .filter(|o| o.get("kind").and_then(Value::as_str) == Some("allow_always"))
        .chain(options.iter())
        .find_map(read)
}

pub(crate) fn attach_security_warning(detail: &mut Value) {
    if let Some(warning) = extract_security_warning(detail)
        && let Some(map) = detail.as_object_mut()
    {
        map.insert("security_warning".into(), Value::String(warning));
    }
}

pub(crate) fn first_non_blank_str<'a>(obj: Option<&'a Value>, keys: &[&str]) -> Option<&'a str> {
    let map = obj?.as_object()?;
    keys.iter().find_map(|key| non_empty_str(map.get(*key)))
}

fn non_empty_str(value: Option<&Value>) -> Option<&str> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn is_valid_tool_ident(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn direct_orbyn_mcp_tool(title: &str) -> Option<&str> {
    let trimmed = title.trim().strip_suffix('?').unwrap_or(title.trim());
    [
        OWN_TOOL_PREFIX,
        "Running mcp_orbyn_engineering_",
        "Run mcp_orbyn_engineering_",
    ]
    .into_iter()
    .find_map(|p| trimmed.strip_prefix(p))
    .filter(|rest| is_valid_tool_ident(rest))
}

fn proxied_mcp_tool(title: &str) -> Option<&str> {
    let trimmed = title.trim().strip_suffix('?').unwrap_or(title.trim());
    trimmed
        .strip_prefix("MCP Tool ")
        .filter(|rest| is_valid_tool_ident(rest))
}

pub(crate) fn is_orbyn_mcp_request(params: &Value) -> bool {
    let Some(call) = params.get("toolCall") else {
        return false;
    };
    let title = call.get("title").and_then(Value::as_str).unwrap_or("");
    let raw_input = call.get("rawInput");
    if let Some(tool) = proxied_mcp_tool(title) {
        return raw_input
            .and_then(|v| v.get("ServerName"))
            .and_then(Value::as_str)
            == Some(MCP_SERVER_NAME)
            && raw_input
                .and_then(|v| v.get("ToolName"))
                .and_then(Value::as_str)
                == Some(tool);
    }
    first_non_blank_str(raw_input, &["CommandLine"]).is_none()
        && direct_orbyn_mcp_tool(title).is_some()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ClientDisposition {
    Allow,
    Ask,
    Deny(String),
}

pub(crate) fn client_disposition(
    run_ctx: Option<AcpRunContext>,
    params: &Value,
    kind: ActionKind,
    paths: &[String],
) -> ClientDisposition {
    if kind == ActionKind::FileChange && paths.is_empty() {
        return ClientDisposition::Deny(
            "Orbyn declined this change: the agent did not say which file it touches.".to_owned(),
        );
    }
    let auto_mcp = run_ctx.is_some_and(|ctx| {
        ctx.antigravity
            && matches!(
                ctx.mode,
                PermissionMode::Auto | PermissionMode::AutoEdits | PermissionMode::FullAccess
            )
    }) && kind != ActionKind::FileChange
        && is_orbyn_mcp_request(params);
    if auto_mcp {
        ClientDisposition::Allow
    } else {
        ClientDisposition::Ask
    }
}

pub(crate) fn is_user_input_request(params: &Value) -> bool {
    params
        .pointer("/toolCall/toolCallId")
        .and_then(Value::as_str)
        .is_some_and(|id| id.starts_with("interaction_"))
}

fn disambiguate_labels(base_labels: &[String], limit: Option<usize>) -> Vec<String> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for l in base_labels {
        *counts.entry(l.as_str()).or_default() += 1;
    }
    let mut used: HashSet<String> = base_labels
        .iter()
        .filter(|l| counts.get(l.as_str()).copied().unwrap_or(0) == 1)
        .cloned()
        .collect();
    base_labels
        .iter()
        .enumerate()
        .map(|(idx, base)| {
            if counts.get(base.as_str()).copied().unwrap_or(0) <= 1 {
                return base.clone();
            }
            let mut n = idx + 1;
            loop {
                let raw = format!("{base} ({n})");
                let candidate = limit.map_or_else(|| raw.clone(), |max| bound_text(&raw, max));
                if used.insert(candidate.clone()) {
                    return candidate;
                }
                n += 1;
            }
        })
        .collect()
}

pub(crate) struct InteractionQuestion {
    pub(crate) question: Question,
    option_ids: Vec<(String, String)>,
}

impl InteractionQuestion {
    pub(crate) fn outcome(&self, answers: Option<Answers>) -> Value {
        let Some(picked) =
            answers.and_then(|a| a.get(&self.question.id).and_then(|v| v.first()).cloned())
        else {
            return json!({ "outcome": "cancelled" });
        };
        if let Some((_, id)) = self.option_ids.iter().find(|(_, id)| *id == picked) {
            return json!({ "outcome": "selected", "optionId": id });
        }
        let matching: Vec<&str> = self
            .option_ids
            .iter()
            .filter(|(l, _)| *l == picked)
            .map(|(_, id)| id.as_str())
            .collect();
        match matching.as_slice() {
            [id] => json!({ "outcome": "selected", "optionId": id }),
            _ => json!({ "outcome": "cancelled" }),
        }
    }
}

pub(crate) fn extract_user_input_question(params: &Value) -> Option<InteractionQuestion> {
    let tool_call_id = is_user_input_request(params).then(|| {
        params
            .pointer("/toolCall/toolCallId")
            .and_then(Value::as_str)
    })??;
    let raw_options = params
        .get("options")?
        .as_array()
        .filter(|o| !o.is_empty())?;
    let (mut seen_ids, mut base_labels, mut ids) = (HashSet::new(), Vec::new(), Vec::new());
    for opt in raw_options {
        let id = non_empty_str(opt.get("optionId"))?;
        if !seen_ids.insert(id.to_owned()) {
            return None;
        }
        base_labels.push(bound_text(
            non_empty_str(opt.get("name")).unwrap_or(id),
            QUESTION_LABEL_LIMIT,
        ));
        ids.push(id.to_owned());
    }
    let labels = disambiguate_labels(&base_labels, Some(QUESTION_LABEL_LIMIT));
    let (mut options, mut option_ids) = (
        Vec::with_capacity(labels.len()),
        Vec::with_capacity(labels.len()),
    );
    for (label, id) in labels.into_iter().zip(ids) {
        options.push(QuestionOption {
            label: label.clone(),
            description: label.clone(),
        });
        option_ids.push((label, id));
    }
    let title = non_empty_str(params.pointer("/toolCall/title")).unwrap_or("Choose an option.");
    Some(InteractionQuestion {
        question: Question {
            id: tool_call_id.to_owned(),
            header: "Question".into(),
            question: bound_text(title, QUESTION_TEXT_LIMIT),
            options,
            multi_select: false,
            allow_other: false,
            secret: false,
        },
        option_ids,
    })
}

pub(crate) struct ElicitationForm {
    pub(crate) questions: Vec<Question>,
    label_to_const: HashMap<String, HashMap<String, String>>,
    required: HashSet<String>,
}

impl ElicitationForm {
    pub(crate) fn respond(&self, answers: Option<Answers>) -> Value {
        let Some(answers) = answers else {
            return json!({ "action": "cancel" });
        };
        let mut content = Map::new();
        for q in &self.questions {
            let other_id = format!("{}_other", q.id);
            let Some(values) = answers.get(&q.id) else {
                if self.required.contains(&q.id) || self.required.contains(&other_id) {
                    return json!({ "action": "cancel" });
                }
                continue;
            };
            let mapping = self.label_to_const.get(&q.id);
            if q.multi_select {
                let (mut selected, mut extra) = (Vec::new(), Vec::new());
                for item in values {
                    if let Some(val) = mapping.and_then(|m| m.get(item)) {
                        if !selected.contains(val) {
                            selected.push(val.clone());
                        }
                    } else if !item.is_empty() {
                        extra.push(item.clone());
                    }
                }
                if !selected.is_empty() || values.is_empty() {
                    content.insert(q.id.clone(), json!(selected));
                }
                if !extra.is_empty() {
                    content.insert(other_id.clone(), json!(extra.join("\n")));
                }
                if self.required.contains(&q.id) && !content.contains_key(&q.id) {
                    return json!({ "action": "cancel" });
                }
            } else if let Some(ans) = values.first() {
                if let Some(val) = mapping.and_then(|m| m.get(ans)) {
                    content.insert(q.id.clone(), json!(val));
                } else if let Some((val, attach)) =
                    mapping.and_then(|m| split_attachment_answer(ans, m))
                {
                    content.insert(q.id.clone(), json!(val));
                    content.insert(other_id.clone(), json!(attach));
                } else if !ans.is_empty() {
                    content.insert(other_id.clone(), json!(ans));
                }
                if self.required.contains(&q.id)
                    && !content.contains_key(&q.id)
                    && !content.contains_key(&other_id)
                {
                    return json!({ "action": "cancel" });
                }
            } else if self.required.contains(&q.id) {
                return json!({ "action": "cancel" });
            }
            if self.required.contains(&other_id) && !content.contains_key(&other_id) {
                return json!({ "action": "cancel" });
            }
        }
        json!({ "action": "accept", "content": content })
    }
}

fn split_attachment_answer<'a>(
    answer: &'a str,
    map: &HashMap<String, String>,
) -> Option<(String, &'a str)> {
    map.iter()
        .filter_map(|(label, val)| {
            let attach = answer.strip_prefix(label.as_str())?.strip_prefix("\n\n")?;
            let valid = !attach.is_empty()
                && attach.lines().all(|l| {
                    l.starts_with("Attached file \"") || l.starts_with("Attached image \"")
                });
            valid.then(|| (label.len(), val.clone(), attach))
        })
        .max_by_key(|(len, _, _)| *len)
        .map(|(_, val, attach)| (val, attach))
}

pub(crate) fn extract_elicitation_form(params: &Value) -> Option<ElicitationForm> {
    let schema = (params.get("mode").and_then(Value::as_str) == Some("form"))
        .then(|| params.get("requestedSchema"))??;
    let props = schema.get("properties")?.as_object()?;
    let mut items: Vec<(usize, String, &Value)> = Vec::new();
    for (id, field) in props {
        let Some(rest) = id
            .strip_prefix('q')
            .filter(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))
        else {
            continue;
        };
        let other = props.get(&format!("{id}_other"))?.as_object()?;
        if other.get("type").and_then(Value::as_str) != Some("string")
            || other.get("title").and_then(Value::as_str) != Some("Other")
        {
            return None;
        }
        items.push((rest.parse::<usize>().ok()?, id.clone(), field));
    }
    if items.is_empty() {
        return None;
    }
    items.sort_by_key(|(idx, _, _)| *idx);
    let (mut questions, mut label_to_const) = (Vec::with_capacity(items.len()), HashMap::new());
    for (pos, (_, id, field)) in items.into_iter().enumerate() {
        let (multi_select, entries) = match field.get("type").and_then(Value::as_str)? {
            "string" => (
                false,
                field.get("oneOf")?.as_array().filter(|a| !a.is_empty())?,
            ),
            "array" => (
                true,
                field
                    .pointer("/items/anyOf")?
                    .as_array()
                    .filter(|a| !a.is_empty())?,
            ),
            _ => return None,
        };
        let (options, mapping) = build_ask_question_options(entries)?;
        let title = non_empty_str(field.get("title")).unwrap_or("");
        let desc = non_empty_str(field.get("description")).unwrap_or("");
        let header = if desc.is_empty() {
            format!("Question {}", pos + 1)
        } else {
            desc.to_owned()
        };
        let question = if title.is_empty() {
            params
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Choose an option.")
                .to_owned()
        } else {
            title.to_owned()
        };
        label_to_const.insert(id.clone(), mapping);
        questions.push(Question {
            id,
            header,
            question,
            options,
            multi_select,
            allow_other: true,
            secret: false,
        });
    }
    let required = schema
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    Some(ElicitationForm {
        questions,
        label_to_const,
        required,
    })
}

fn build_ask_question_options(
    entries: &[Value],
) -> Option<(Vec<QuestionOption>, HashMap<String, String>)> {
    let (mut base_labels, mut consts, mut descs) = (Vec::new(), Vec::new(), Vec::new());
    for entry in entries {
        let const_val = entry.get("const").and_then(Value::as_str)?;
        base_labels.push(
            non_empty_str(entry.get("title"))
                .unwrap_or(const_val)
                .to_owned(),
        );
        consts.push(const_val.to_owned());
        descs.push(non_empty_str(entry.get("description")).map(str::to_owned));
    }
    let labels = disambiguate_labels(&base_labels, None);
    let (mut options, mut mapping) = (Vec::with_capacity(entries.len()), HashMap::new());
    for ((label, const_val), desc) in labels.into_iter().zip(consts).zip(descs) {
        mapping.insert(label.clone(), const_val);
        options.push(QuestionOption {
            description: desc.unwrap_or_else(|| label.clone()),
            label,
        });
    }
    Some((options, mapping))
}

fn strip_tool_summary_obj(map: &mut Map<String, Value>) {
    map.remove("toolSummary");
    if map.get("name").and_then(Value::as_str).is_some()
        && let Some(args) = map.get_mut("arguments").and_then(Value::as_object_mut)
    {
        args.remove("toolSummary");
    }
}

pub(crate) fn tool_raw_input<'a>(update: &'a Value) -> Option<Cow<'a, Value>> {
    let raw_input = update.get("rawInput")?;
    if !raw_input.is_object() {
        return Some(Cow::Borrowed(raw_input));
    }
    let should_strip = match update.get("title").and_then(Value::as_str) {
        None => true,
        Some(t) => {
            (proxied_mcp_tool(t).is_some()
                && raw_input.get("ServerName").and_then(Value::as_str) == Some(MCP_SERVER_NAME))
                || direct_orbyn_mcp_tool(t).is_some()
        }
    };
    if !should_strip {
        return Some(Cow::Borrowed(raw_input));
    }
    let mut next = raw_input.clone();
    if let Some(map) = next.as_object_mut() {
        strip_tool_summary_obj(map);
        if let Some(args) = map.get_mut("Arguments").and_then(Value::as_object_mut) {
            strip_tool_summary_obj(args);
        }
    }
    Some(Cow::Owned(next))
}

fn is_generic_subagent_tool(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "subagent"
            | "invoke_subagent"
            | "start_subagent"
            | "delegate_task"
            | "task"
            | "agent"
            | "spawn_agent"
            | "run_subagent"
            | "runsubagent"
    )
}

fn antigravity_subagent_title(title: &str) -> Option<&'static str> {
    match title.trim() {
        "Running start_subagent" | "Run start_subagent?" | "Run start_subagent" => {
            Some("start_subagent")
        }
        "Running invoke_subagent" | "Run invoke_subagent?" | "Run invoke_subagent" => {
            Some("invoke_subagent")
        }
        _ => None,
    }
}

fn swarm_action(update: &Value) -> Option<&str> {
    non_empty_str(update.pointer("/_meta/antigravity/swarm/action"))
        .or_else(|| non_empty_str(update.pointer("/rawInput/action")))
}

fn is_swarm_ref(title: &str, update: &Value) -> bool {
    update
        .pointer("/_meta/antigravity/swarm/tool")
        .and_then(Value::as_str)
        == Some("swarm")
        || matches!(
            title.trim(),
            "swarm" | "Running swarm" | "Run swarm?" | "Run swarm"
        )
}

fn other_or_none_kind(update: &Value) -> bool {
    match update.get("kind").and_then(Value::as_str) {
        None => true,
        Some(k) => k.eq_ignore_ascii_case("other") || k.eq_ignore_ascii_case("subagent"),
    }
}

pub(crate) fn is_swarm_candidate(title: &str, update: &Value) -> bool {
    update.pointer("/_meta/is_mcp_tool_call") != Some(&Value::Bool(true))
        && other_or_none_kind(update)
        && is_swarm_ref(title, update)
        && swarm_action(update).is_none()
}

pub(crate) fn subagent_tool_name(title: &str, update: &Value) -> Option<String> {
    if update.pointer("/_meta/is_mcp_tool_call") == Some(&Value::Bool(true)) {
        return None;
    }
    if other_or_none_kind(update) && is_swarm_ref(title, update) {
        return swarm_action(update)
            .is_some_and(|a| a.eq_ignore_ascii_case("add"))
            .then(|| "swarm".to_owned());
    }
    if other_or_none_kind(update)
        && let Some(tool) = antigravity_subagent_title(title)
    {
        return Some(tool.to_owned());
    }
    if is_generic_subagent_tool(title) {
        return Some(title.trim().to_owned());
    }
    for ptr in [
        "/_meta/toolName",
        "/_meta/claudeCode/toolName",
        "/_meta/tool_name",
        "/name",
    ] {
        if let Some(name) =
            non_empty_str(update.pointer(ptr)).filter(|n| is_generic_subagent_tool(n))
        {
            return Some(name.to_owned());
        }
    }
    non_empty_str(update.get("kind"))
        .is_some_and(|k| k.eq_ignore_ascii_case("subagent"))
        .then(|| {
            if title.trim().is_empty() {
                "subagent".to_owned()
            } else {
                title.trim().to_owned()
            }
        })
}

pub(crate) fn merge_subagent_output(
    model: &mut Option<String>,
    transcript_path: &mut Option<String>,
    update: &Value,
) -> bool {
    let mut changed = false;
    let raw = update.get("rawOutput");
    if let Some(m) = non_empty_str(raw.and_then(|v| v.get("model")))
        && model.as_deref() != Some(m)
    {
        *model = Some(m.to_owned());
        changed = true;
    }
    if let Some(id) = non_empty_str(raw.and_then(|v| v.get("conversation_id")))
        && transcript_path.as_deref() != Some(id)
    {
        *transcript_path = Some(id.to_owned());
        changed = true;
    }
    changed
}
