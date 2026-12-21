use std::ffi::OsString;
use std::path::Path;

use orbyn_contracts::{ActionKind, PermissionMode};
use serde_json::{Value, json};

use crate::agents::driver::MCP_SERVER_NAME;
use crate::agents::driver::pipes::{EngineProcess, StderrTail};
use crate::error::{CoreError, Result};
use crate::host::confine::Confinement;
use crate::host::process::{ManagedChild, ResolvedCommand, engine_command};
use crate::tools::mcp::OWN_TOOL_PREFIX;

mod interactions;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_interactions;

#[allow(unused_imports)]
pub(crate) use interactions::{
    ElicitationForm, InteractionQuestion, answer_elicitation, answer_user_input,
    extract_elicitation_form, extract_user_input_question, is_swarm_candidate,
    is_user_input_request, merge_subagent_output, subagent_tool_name, tool_raw_input,
};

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

#[cfg(test)]
pub(in crate::agents::driver::acp) fn spawn_confined(
    command: &ResolvedCommand,
    args: &[OsString],
    cwd: &Path,
    env: &[(&str, &str)],
    confine: Option<&Confinement>,
) -> Result<EngineProcess> {
    spawn_confined_with_secret(command, args, cwd, env, confine, None)
}

pub(in crate::agents::driver::acp) fn spawn_confined_with_secret(
    command: &ResolvedCommand,
    args: &[OsString],
    cwd: &Path,
    env: &[(&str, &str)],
    confine: Option<&Confinement>,
    secret_source: Option<&crate::agents::driver::host::SecretSource>,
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
    crate::agents::driver::forge_env::strip_ambient_forge_env(builder.as_std_mut());
    builder.envs(env.iter().copied());
    if env.iter().any(|(k, _)| *k == "GH_CONFIG_DIR") {
        crate::agents::driver::forge_env::strip_ambient_forge_env(builder.as_std_mut());
    }
    if let Some(c) = confine {
        c.scrub_env(builder.as_std_mut());
    }
    let _secret = secret_source.and_then(|source| source());
    if let Some(secret) = _secret.as_ref() {
        builder.env(secret.env, secret.expose());
    }
    let mut child = ManagedChild::spawn(builder)
        .map_err(|e| CoreError::EngineUnavailable(format!("Could not start engine: {e}")))?;
    drop(_secret);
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
pub(in crate::agents::driver::acp) struct AcpRunContext {
    pub(in crate::agents::driver::acp) mode: PermissionMode,
    pub(in crate::agents::driver::acp) antigravity: bool,
}

tokio::task_local! {
    static RUN_CONTEXT: AcpRunContext;
}

pub(in crate::agents::driver::acp) fn with_run_context<F: std::future::Future>(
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

pub(in crate::agents::driver::acp) fn current_run_context() -> Option<AcpRunContext> {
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
