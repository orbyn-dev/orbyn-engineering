//! Named setups of an engine. One is stored in the `provider_instances` preference and
//! works as its own engine: threads pick it, and it keeps its own models and sessions.

use orbyn_contracts::{EngineTier, ProviderInstance};
use serde_json::Value;

use crate::credentials::{KeyProblem, check_key_name};
use crate::error::{CoreError, Result};

const MAX_INSTANCES: usize = 32;
const MAX_ARGS: usize = 32;
const MAX_ARG: usize = 1024;
const MAX_ENV_VARS: usize = 32;
const MAX_ENV_VALUE: usize = 2048;
const MAX_PROJECTS: usize = 64;
const MAX_PROJECT_ID: usize = 128;
const MAX_SERVER_URL: usize = 512;
const MAX_AUTH_METHOD: usize = 32;
const MAX_GCP_PROJECT: usize = 128;
const MAX_GCP_LOCATION: usize = 64;

/// Exact environment variable names that look like secrets and must never be stored in plain
/// `provider_instances` SQLite preferences.
const SECRET_EXACT_NAMES: &[&str] = &[
    "API_KEY",
    "TOKEN",
    "SECRET",
    "PASSWORD",
    "CREDENTIAL",
    "CREDENTIALS",
    "PRIVATE_KEY",
    "AUTHORIZATION",
    "COOKIE",
    "SERVER_PASSWORD",
    "ACCESS_TOKEN",
    "REFRESH_TOKEN",
    "AUTH_TOKEN",
    "BEARER_TOKEN",
    "CLIENT_SECRET",
    "SIGNING_KEY",
    "ENCRYPTION_KEY",
];

/// Suffixes that mark an environment variable name as secret-like.
const SECRET_SUFFIXES: &[&str] = &[
    "_API_KEY",
    "_TOKEN",
    "_SECRET",
    "_PASSWORD",
    "_CREDENTIAL",
    "_CREDENTIALS",
    "_PRIVATE_KEY",
    "_ACCESS_KEY",
    "_SECRET_KEY",
    "_AUTH_TOKEN",
    "_BEARER",
    "_PASSWD",
    "_COOKIE",
];

/// Returns `true` when an environment variable name looks like a credential or secret that must
/// be stored in the OS keychain rather than in plain SQLite preferences.
pub fn is_secret_like_env_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    SECRET_EXACT_NAMES.contains(&upper.as_str())
        || SECRET_SUFFIXES.iter().any(|suffix| upper.ends_with(suffix))
}

/// Endpoint-selecting environment variables a native CLI honours. A connection declares its
/// endpoint as `base_url`/`server_url` so the credential binding covers it; these names cannot
/// appear in plain `environment`, and any legacy occurrence is stripped before spawning.
const ENDPOINT_ENV_KEYS: &[&str] = &[
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_API_URL",
    "OPENAI_BASE_URL",
    "OPENAI_API_BASE",
    "OPENCODE_SERVER_URL",
    "CURSOR_BACKEND_URL",
];

/// Returns `true` when an environment variable name would choose the endpoint a provider
/// talks to, bypassing the connection's declared endpoint and credential binding.
pub(crate) fn is_endpoint_env_key(key: &str) -> bool {
    let upper = key.to_ascii_uppercase();
    ENDPOINT_ENV_KEYS.contains(&upper.as_str())
        || ["_BASE_URL", "_API_URL", "_API_BASE", "_ENDPOINT"]
            .iter()
            .any(|suffix| upper.ends_with(suffix))
}

pub const PREFERENCE: &str = "provider_instances";
/// An instance supplies its command directly, without creating a second engine.
pub const LOCAL_ACP_DRIVER: &str = "_local_acp";

/// The stored list. A value that no longer parses starts nothing.
pub fn parse(value: &Value) -> Result<Vec<ProviderInstance>> {
    serde_json::from_value(value.clone())
        .map_err(|error| CoreError::Invalid(format!("That is not a provider instance: {error}.")))
}

/// Returns `true` when `id` is a valid provider instance identifier (`[A-Za-z0-9][A-Za-z0-9_-]{0,63}`).
pub fn valid_instance_id(id: &str) -> bool {
    let mut chars = id.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphanumeric())
        && id.len() <= 64
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Refuses a list that could not launch as written. `tier_of` gives a driver's tier,
/// or `None` for anything that is not an engine, which includes another instance.
pub fn check(
    list: &[ProviderInstance],
    tier_of: impl Fn(&str) -> Option<EngineTier>,
) -> Result<()> {
    if list.len() > MAX_INSTANCES {
        return Err(CoreError::Invalid(format!(
            "At most {MAX_INSTANCES} provider instances."
        )));
    }
    for (index, instance) in list.iter().enumerate() {
        let id = &instance.id;
        if !valid_instance_id(id) {
            return Err(CoreError::Invalid(format!(
                "{id:?} is not a usable instance id: letters, digits, - and _ only."
            )));
        }
        if list[..index].iter().any(|earlier| earlier.id == *id) {
            return Err(CoreError::Invalid(format!("{id} is listed twice.")));
        }
        if tier_of(id).is_some() {
            return Err(CoreError::Invalid(format!("{id} is already an engine.")));
        }
        let base_tier = tier_of(&instance.driver);
        let local_acp = instance.driver == LOCAL_ACP_DRIVER && base_tier.is_none();
        // Old custom engines allowed arbitrary IDs. Do not reinterpret an existing
        // engine under this reserved name as the new command-only instance kind.
        if instance.driver == LOCAL_ACP_DRIVER && !local_acp {
            return Err(CoreError::Invalid(
                "The local ACP instance kind conflicts with an existing engine.".into(),
            ));
        }
        let tier = base_tier
            .or(local_acp.then_some(EngineTier::Acp))
            .ok_or_else(|| {
                CoreError::Invalid(format!(
                    "{id} runs {}, which is no engine.",
                    instance.driver
                ))
            })?;
        // A flag can switch off the gate, which rules 2, 3 and 8 depend on, and only
        // the native drivers are started with such flags. An ACP agent asks whatever
        // its arguments.
        if tier == EngineTier::Native
            && (!instance.args.is_empty() || !instance.launch_args.is_empty())
        {
            return Err(CoreError::Invalid(
                "Claude and Codex instances take a program, not arguments.".into(),
            ));
        }
        if (local_acp && instance.program.is_none())
            || instance
                .program
                .as_deref()
                .is_some_and(|p| p.trim().is_empty() || p.contains('\0') || p.len() > 4096)
        {
            return Err(CoreError::Invalid(format!("{id} names an empty program.")));
        }
        if let Some(window) = instance.auto_compact_window.as_deref() {
            if instance.driver != "claude" {
                return Err(CoreError::Invalid(format!(
                    "{id} is not a Claude instance, so it has no auto-compact window."
                )));
            }
            if !window.is_empty() && !valid_compact_window(window) {
                return Err(CoreError::Invalid(format!(
                    "{id} needs an auto-compact window from 100000 to 1000000 tokens."
                )));
            }
        }
        if let Some(dir) = instance.config_dir.as_deref() {
            if instance.driver != "claude" {
                return Err(CoreError::Invalid(format!(
                    "{id} is not a Claude instance, so it has no config_dir."
                )));
            }
            if dir.trim().is_empty() || dir.contains('\0') || dir.len() > 4096 {
                return Err(CoreError::Invalid(format!(
                    "{id} needs a non-empty config_dir without NUL bytes."
                )));
            }
        }
        if let Some(base_url) = instance.base_url.as_deref() {
            if instance.driver != "claude" {
                return Err(CoreError::Invalid(format!(
                    "{id} is not a Claude instance, so it has no base_url."
                )));
            }
            if !valid_claude_base_url(base_url) {
                return Err(CoreError::Invalid(format!(
                    "{id} needs an https:// or loopback http:// base_url."
                )));
            }
        }
        if instance.args.len() > MAX_ARGS
            || instance
                .args
                .iter()
                .any(|arg| arg.len() > MAX_ARG || arg.contains('\0'))
            || instance.launch_args.len() > MAX_ARGS
            || instance
                .launch_args
                .iter()
                .any(|arg| arg.len() > MAX_ARG || arg.contains('\0'))
        {
            return Err(CoreError::Invalid(format!(
                "{id} has too many arguments, or one too long."
            )));
        }
        if instance.driver == "pi" {
            super::pi_args::check(&instance.args)?;
            if !instance.launch_args.is_empty() {
                super::pi_args::check(&instance.launch_args)?;
            }
        }
        check_extended_fields(id, instance)?;
    }
    Ok(())
}

fn check_extended_fields(id: &str, instance: &ProviderInstance) -> Result<()> {
    if instance.environment.len() > MAX_ENV_VARS {
        return Err(CoreError::Invalid(format!(
            "{id} has at most {MAX_ENV_VARS} environment variables."
        )));
    }
    for (key, value) in &instance.environment {
        match check_key_name(key) {
            Ok(()) => {}
            Err(KeyProblem::Malformed) => {
                return Err(CoreError::Invalid(format!(
                    "{id} has an invalid environment variable name {key:?}."
                )));
            }
            Err(KeyProblem::Refused) => {
                return Err(CoreError::Invalid(format!(
                    "{id} cannot set system or reserved environment variable {key}."
                )));
            }
        }
        if is_secret_like_env_key(key) {
            return Err(CoreError::Invalid(format!(
                "{id} cannot store secret-like variable {key} in plain configuration; use instance secrets."
            )));
        }
        if is_endpoint_env_key(key) {
            return Err(CoreError::Invalid(format!(
                "{id} cannot set endpoint variable {key} in plain configuration; set the connection's base URL or server URL instead so its credential binding covers the endpoint."
            )));
        }
        if value.len() > MAX_ENV_VALUE || value.contains('\0') {
            return Err(CoreError::Invalid(format!(
                "{id} has an invalid value for environment variable {key}."
            )));
        }
    }
    if instance.projects.len() > MAX_PROJECTS
        || instance.projects.iter().any(|project| {
            project.trim().is_empty()
                || project.len() > MAX_PROJECT_ID
                || project.chars().any(|c| c.is_control())
        })
    {
        return Err(CoreError::Invalid(format!(
            "{id} has an invalid project allowlist."
        )));
    }
    if let Some(url) = instance.server_url.as_deref()
        && !valid_server_url(url)
    {
        return Err(CoreError::Invalid(format!(
            "{id} needs an http:// or https:// server URL without embedded credentials."
        )));
    }
    if let Some(method) = instance.auth_method.as_deref()
        && !valid_auth_method(method)
    {
        return Err(CoreError::Invalid(format!(
            "{id} has an invalid auth_method (use lowercase letters, digits, - or _)."
        )));
    }
    if let Some(project) = instance.gcp_project.as_deref()
        && !valid_gcp_project(project)
    {
        return Err(CoreError::Invalid(format!(
            "{id} has an invalid gcp_project."
        )));
    }
    if let Some(location) = instance.gcp_location.as_deref()
        && !valid_gcp_location(location)
    {
        return Err(CoreError::Invalid(format!(
            "{id} has an invalid gcp_location."
        )));
    }
    Ok(())
}

pub(crate) fn valid_server_url(url: &str) -> bool {
    if url.is_empty()
        || url.len() > MAX_SERVER_URL
        || url.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return false;
    }
    // Reject any userinfo syntax in the authority segment (including empty `http://@host`).
    let Some((_, rest)) = url.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.contains('@') {
        return false;
    }
    let Ok(parsed) = reqwest::Url::parse(url) else {
        return false;
    };
    matches!(parsed.scheme(), "http" | "https")
        && parsed.host_str().is_some()
        && parsed.username().is_empty()
        && parsed.password().is_none()
}

fn valid_auth_method(method: &str) -> bool {
    !method.is_empty()
        && method.len() <= MAX_AUTH_METHOD
        && method
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

fn valid_gcp_project(project: &str) -> bool {
    !project.is_empty()
        && project.len() <= MAX_GCP_PROJECT
        && project
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b':' | b'.'))
}

fn valid_gcp_location(location: &str) -> bool {
    !location.is_empty()
        && location.len() <= MAX_GCP_LOCATION
        && location
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

/// Six digits from 100000, or exactly 1000000.
fn valid_compact_window(window: &str) -> bool {
    window == "1000000"
        || (window.len() == 6
            && window.bytes().all(|b| b.is_ascii_digit())
            && !window.starts_with('0'))
}

fn valid_claude_base_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 2048
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return false;
    }
    let Ok(url) = reqwest::Url::parse(trimmed) else {
        return false;
    };
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    match url.scheme() {
        "https" => !host.is_empty(),
        "http" => matches!(host, "localhost" | "127.0.0.1" | "[::1]" | "::1"),
        _ => false,
    }
}

#[cfg(test)]
#[path = "instances_tests.rs"]
mod tests;
