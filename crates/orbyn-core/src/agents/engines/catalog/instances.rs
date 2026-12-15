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

fn valid_server_url(url: &str) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tier(id: &str) -> Option<EngineTier> {
        match id {
            "claude" => Some(EngineTier::Native),
            "kimi" | "pi" => Some(EngineTier::Acp),
            _ => None,
        }
    }

    fn list(value: Value) -> Vec<ProviderInstance> {
        parse(&value).unwrap()
    }

    #[test]
    fn a_plain_instance_is_on_unless_it_says_otherwise() {
        let parsed = list(json!([{ "id": "work", "driver": "claude" }]));
        assert!(parsed[0].enabled);
        assert!(check(&parsed, tier).is_ok());
    }

    #[test]
    fn refuses_what_could_not_launch_as_written() {
        let refused = [
            json!([{ "id": "claude", "driver": "claude" }]),
            json!([{ "id": "a", "driver": "nothing" }]),
            json!([{ "id": "a/b", "driver": "claude" }]),
            json!([{ "id": "a", "driver": "claude" }, { "id": "a", "driver": "kimi" }]),
            json!([{ "id": "a", "driver": "claude", "program": " " }]),
            json!([{ "id": "a", "driver": "kimi", "args": ["x\u{0}"] }]),
        ];
        for value in refused {
            assert!(check(&list(value.clone()), tier).is_err(), "{value}");
        }
    }

    #[test]
    fn only_an_acp_style_engine_takes_arguments() {
        let flagged = list(json!([{ "id": "a", "driver": "claude", "args": ["--bare"] }]));
        assert!(check(&flagged, tier).is_err());
        let agent = list(json!([{ "id": "a", "driver": "kimi", "args": ["--profile", "x"] }]));
        assert!(check(&agent, tier).is_ok());
    }

    #[test]
    fn local_acp_instances_keep_their_own_executable_and_literal_arguments() {
        let local = list(json!([{
            "id": "local-work", "driver": "_local_acp", "program": "agent-command",
            "args": ["--profile", "work with spaces", ""]
        }]));
        assert!(check(&local, tier).is_ok());
        assert_eq!(local[0].args, ["--profile", "work with spaces", ""]);
        assert!(
            check(&local, |id| if id == LOCAL_ACP_DRIVER {
                Some(EngineTier::Acp)
            } else {
                tier(id)
            })
            .is_err(),
            "a legacy engine must not be silently reinterpreted"
        );
        for value in [
            json!([{ "id": "work", "driver": "_local_acp" }]),
            json!([{ "id": "work", "driver": "_local_acp", "program": " " }]),
            json!([{ "id": "work", "driver": "_local_acp", "program": "a\u{0}b" }]),
        ] {
            assert!(check(&list(value.clone()), tier).is_err(), "{value}");
        }
    }

    #[test]
    fn auto_compact_window_is_claude_only_and_bounded() {
        let ok = |value: Value| check(&list(value), tier).is_ok();
        for window in ["", "100000", "300000", "999999", "1000000"] {
            assert!(
                ok(json!([{ "id": "a", "driver": "claude", "auto_compact_window": window }])),
                "{window:?}"
            );
        }
        for window in [
            "99999", "1000001", "12345a", "0123456", " 300000", "3e5", "-300000",
        ] {
            assert!(
                !ok(json!([{ "id": "a", "driver": "claude", "auto_compact_window": window }])),
                "{window:?}"
            );
        }
        assert!(!ok(
            json!([{ "id": "a", "driver": "kimi", "auto_compact_window": "300000" }])
        ));
    }

    #[test]
    fn pi_instances_validate_launch_arguments() {
        for args in [
            json!([]),
            json!([
                "--provider",
                "openrouter",
                "--model",
                "deepseek/v4",
                "--thinking=high"
            ]),
            json!(["--account", "work", "--no-extensions", "--offline"]),
        ] {
            let parsed = list(json!([{ "id": "pi-work", "driver": "pi", "args": args }]));
            assert!(check(&parsed, tier).is_ok(), "{args}");
        }

        for args in [
            json!(["--mode", "json"]),
            json!(["--session=/tmp/s.jsonl"]),
            json!(["--api-key", "secret"]),
            json!(["--approve"]),
            json!(["--extension", "/tmp/ext.mjs"]),
            json!(["-e", "/tmp/ext.mjs"]),
            json!(["--extension=/tmp/ext.mjs"]),
            json!(["--provider", "openrouter"]),
            json!(["--", "prompt"]),
            json!(["hello"]),
            json!(["-z"]),
        ] {
            let parsed = list(json!([{ "id": "pi-work", "driver": "pi", "args": args }]));
            assert!(check(&parsed, tier).is_err(), "{args}");
        }

        // Other ACP instances continue to pass their own arbitrary arguments.
        let kimi = list(
            json!([{ "id": "kimi-work", "driver": "kimi", "args": ["--mode", "json", "-e", "x"] }]),
        );
        assert!(check(&kimi, tier).is_ok());
    }

    #[test]
    fn environment_rejects_dangerous_and_secret_like_keys_and_enforces_caps() {
        let ok = list(json!([{
            "id": "work",
            "driver": "kimi",
            "environment": { "OLLAMA_HOST": "http://127.0.0.1:11434", "LOG_LEVEL": "debug" }
        }]));
        assert!(check(&ok, tier).is_ok());

        for dangerous in [
            "PATH",
            "HOME",
            "LD_PRELOAD",
            "DYLD_INSERT_LIBRARIES",
            "ORBYN_API_URL",
            "NODE_OPTIONS",
            "PYTHONPATH",
            "CURSOR_API_KEY",
        ] {
            let parsed = list(json!([{
                "id": "work",
                "driver": "kimi",
                "environment": { dangerous: "val" }
            }]));
            assert!(check(&parsed, tier).is_err(), "expected reject {dangerous}");
        }

        for secret_key in [
            "OPENAI_API_KEY",
            "ANTHROPIC_API_KEY",
            "GITHUB_TOKEN",
            "CLIENT_SECRET",
            "OPENCODE_SERVER_PASSWORD",
            "SERVER_PASSWORD",
            "MY_CREDENTIAL",
            "SSH_PRIVATE_KEY",
            "AUTHORIZATION",
            "COOKIE",
        ] {
            let parsed = list(json!([{
                "id": "work",
                "driver": "kimi",
                "environment": { secret_key: "super-secret-value" }
            }]));
            let err = check(&parsed, tier).unwrap_err();
            assert!(
                !err.to_string().contains("super-secret-value"),
                "error must never echo secret value"
            );
        }

        // Value length cap and NUL byte rejection.
        let nul_val = list(json!([{
            "id": "work",
            "driver": "kimi",
            "environment": { "CUSTOM_OPT": "a\u{0}b" }
        }]));
        assert!(check(&nul_val, tier).is_err());

        let too_many: serde_json::Map<String, Value> = (0..=MAX_ENV_VARS)
            .map(|i| (format!("OPT_{i}"), json!("v")))
            .collect();
        let capped = list(json!([{
            "id": "work",
            "driver": "kimi",
            "environment": too_many
        }]));
        assert!(check(&capped, tier).is_err());
    }

    #[test]
    fn extended_fields_validate_bounds_and_formats() {
        let valid = list(json!([{
            "id": "enterprise-oc",
            "driver": "kimi",
            "projects": ["proj-a", "proj-b"],
            "server_url": "https://opencode.internal:4096/api",
            "auth_method": "device_code",
            "gcp_project": "example.com:my-proj-1",
            "gcp_location": "us-central1",
            "launch_args": ["--verbose"]
        }]));
        assert!(check(&valid, tier).is_ok());

        for bad_url in [
            "ftp://example.com",
            "https://user:pass@example.com",
            "https://token@example.com",
            "http://@example.com",
            "http://example.com/with space",
            "",
        ] {
            let parsed = list(json!([{
                "id": "oc",
                "driver": "kimi",
                "server_url": bad_url
            }]));
            assert!(check(&parsed, tier).is_err(), "expected reject {bad_url:?}");
        }

        for bad_auth in ["", "OAuth", "api key", "a/b", &"a".repeat(33)] {
            let parsed = list(json!([{
                "id": "oc",
                "driver": "kimi",
                "auth_method": bad_auth
            }]));
            assert!(
                check(&parsed, tier).is_err(),
                "expected reject {bad_auth:?}"
            );
        }

        // Native engines reject launch_args just like args.
        let native_launch = list(json!([{
            "id": "cl",
            "driver": "claude",
            "launch_args": ["--bare"]
        }]));
        assert!(check(&native_launch, tier).is_err());

        // Projects cap.
        let too_many_projects: Vec<String> = (0..=MAX_PROJECTS).map(|i| format!("p-{i}")).collect();
        let proj_cap = list(json!([{
            "id": "oc",
            "driver": "kimi",
            "projects": too_many_projects
        }]));
        assert!(check(&proj_cap, tier).is_err());

        // GCP project and location validation.
        let bad_gcp = list(json!([{
            "id": "ag",
            "driver": "kimi",
            "gcp_project": "bad project!"
        }]));
        assert!(check(&bad_gcp, tier).is_err());

        let bad_loc = list(json!([{
            "id": "ag",
            "driver": "kimi",
            "gcp_location": "us/central1"
        }]));
        assert!(check(&bad_loc, tier).is_err());
    }
}
