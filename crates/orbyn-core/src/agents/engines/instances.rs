//! Named setups of an engine. One is stored in the `provider_instances` preference and
//! works as its own engine: threads pick it, and it keeps its own models and sessions.

use orbyn_contracts::{EngineTier, ProviderInstance};
use serde_json::Value;

use crate::error::{CoreError, Result};

const MAX_INSTANCES: usize = 32;
const MAX_ARGS: usize = 32;
const MAX_ARG: usize = 1024;

pub const PREFERENCE: &str = "provider_instances";
/// An instance supplies its command directly, without creating a second engine.
pub const LOCAL_ACP_DRIVER: &str = "_local_acp";

/// The stored list. A value that no longer parses starts nothing.
pub fn parse(value: &Value) -> Result<Vec<ProviderInstance>> {
    serde_json::from_value(value.clone())
        .map_err(|error| CoreError::Invalid(format!("That is not a provider instance: {error}.")))
}

fn plain_id(id: &str) -> bool {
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
        if !plain_id(id) {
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
        if tier == EngineTier::Native && !instance.args.is_empty() {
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
        {
            return Err(CoreError::Invalid(format!(
                "{id} has too many arguments, or one too long."
            )));
        }
        if instance.driver == "pi" {
            super::pi_args::check(&instance.args)?;
        }
    }
    Ok(())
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
}
