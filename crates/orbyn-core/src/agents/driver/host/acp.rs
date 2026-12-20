//! The ACP family's side of the host mapping: the agent an `open` names, the catalog a
//! `models` reply carries, and the one place an `open` failure becomes a `CoreError`.

use std::path::Path;

use orbyn_contracts::{CustomEngine, ModelInfo, ModelOption, ModelOptionValue};
use serde_json::{Value, json};

use super::frames::ErrorKind;
use crate::agents::driver::ModelCatalog;
use crate::agents::driver::acp::resolve_agent;
use crate::agents::engines::known::KnownEngine;
use crate::error::{CoreError, Result};
use crate::host::process::ResolvedCommand;

/// An ACP engine as the host's `open.options.agent`: the core resolves the program and
/// owns the arguments and environment; the host only starts it.
#[derive(Clone)]
pub struct HostAcpAgent {
    /// The entry in the host's `acpAgents.mjs`, or `default` for an unknown engine.
    pub id: String,
    /// The program the core resolved, before its arguments.
    pub command: String,
    /// The engine's own arguments. Kiro gets none, so the host adds its launch arguments.
    pub args: Vec<String>,
    /// Environment set for this engine alone, never a credential.
    pub env: Vec<(String, String)>,
    /// The selected connection's bound keychain secrets; sent in an agent only for an
    /// unconfined run, never for a confined one.
    pub secret_env: Vec<(String, String)>,
    /// The known engine this was made from, which names a program that must not run.
    pub known: Option<&'static KnownEngine>,
}

impl HostAcpAgent {
    pub fn new(
        id: impl Into<String>,
        command: impl Into<String>,
        args: Vec<String>,
        env: Vec<(String, String)>,
        known: Option<&'static KnownEngine>,
    ) -> Self {
        Self {
            id: id.into(),
            command: command.into(),
            args,
            env,
            secret_env: Vec::new(),
            known,
        }
    }

    /// The agent for a native ACP engine. Unknown engines take the host's `default`
    /// entry; Kiro's launch arguments stay in the host, so the core sends none.
    pub fn for_engine(engine: &CustomEngine, known: Option<&'static KnownEngine>) -> Self {
        let id = known.map_or("default", |known| known.id);
        let args = if known.is_some_and(|known| known.id == "kiro") {
            Vec::new()
        } else {
            engine.args.clone()
        };
        let mut env: Vec<(String, String)> = known.map_or_else(Vec::new, |known| {
            known
                .env
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect()
        });
        if id == "antigravity"
            && !env
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("AGY_CLI_DISABLE_AUTO_UPDATE"))
        {
            env.push(("AGY_CLI_DISABLE_AUTO_UPDATE".to_owned(), "true".to_owned()));
        }
        Self {
            id: id.to_owned(),
            command: engine.target.clone(),
            args,
            env,
            secret_env: Vec::new(),
            known,
        }
    }

    /// The program to start, resolved exactly as the Rust driver resolves it.
    pub fn resolved(&self) -> Result<ResolvedCommand> {
        resolve_agent(&self.command, self.known)
    }

    /// The `agent` object of an `open` or `models` request: the resolved binary, the
    /// arguments, the environment and the host's agent id.
    pub fn json(&self) -> Result<Value> {
        self.json_for(true)
    }

    /// The agent JSON; `include_secrets` is false for a confined run, which withholds both
    /// `secret_env` and any legacy secret-like keys in `env`.
    pub fn json_for(&self, include_secrets: bool) -> Result<Value> {
        let command = self.resolved()?;
        let env: serde_json::Map<String, Value> = self
            .env
            .iter()
            .filter(|(name, _)| {
                include_secrets || !crate::agents::engines::instances::is_secret_like_env_key(name)
            })
            .chain(if include_secrets {
                self.secret_env.iter()
            } else {
                [].iter()
            })
            .map(|(name, value)| (name.clone(), json!(value)))
            .collect();
        Ok(json!({
            "command": command.program,
            "args": self.args,
            "env": env,
            "id": self.id,
        }))
    }

    /// The fields of a host-wide `models` probe: the agent and a throwaway folder.
    pub fn probe_fields(&self, cwd: &Path) -> Result<Value> {
        Ok(json!({ "agent": self.json()?, "cwd": cwd }))
    }
}

/// The sentence a person reads when the agent needs a sign-in. It is the core's own
/// wording, never what the agent or its stderr said.
pub fn auth_sentence() -> String {
    crate::agents::driver::diagnostics::failure_message("authentication required", None)
}

/// Engine-aware auth sentence: bundled engines (DeepSeek) direct the person to
/// connection settings rather than a CLI login command.
pub fn auth_sentence_for(engine_id: &str) -> String {
    crate::agents::driver::diagnostics::failure_message_for(
        "authentication required",
        None,
        Some(engine_id),
    )
}

/// Synchronizes `start_issue` after a hosted ACP `runDone`: records a signed-out issue
/// on auth failure and clears any stale start issue on a completed run.
pub(crate) fn sync_run_done_start_issue(
    engine_id: &str,
    failed: bool,
    kind: Option<ErrorKind>,
    outcome: &crate::agents::driver::EngineOutcome,
) {
    if failed {
        let sign_in_text = match outcome {
            crate::agents::driver::EngineOutcome::FailedWith(failure)
                if kind == Some(ErrorKind::Auth)
                    || crate::agents::driver::diagnostics::is_sign_in_failure(&failure.message) =>
            {
                Some(failure.message.as_str())
            }
            crate::agents::driver::EngineOutcome::Failed(message)
                if kind == Some(ErrorKind::Auth)
                    || crate::agents::driver::diagnostics::is_sign_in_failure(message) =>
            {
                Some(message.as_str())
            }
            _ if kind == Some(ErrorKind::Auth) => Some("authentication required"),
            _ => None,
        };
        if let Some(raw) = sign_in_text {
            let msg =
                crate::agents::driver::diagnostics::failure_message_for(raw, None, Some(engine_id));
            crate::agents::engines::start_issue::note_start_issue(
                engine_id,
                orbyn_contracts::EngineStartIssueKind::SignedOut,
                &msg,
            );
        }
    } else if matches!(outcome, crate::agents::driver::EngineOutcome::Completed) {
        crate::agents::engines::start_issue::clear_start_issue(engine_id);
    }
}

/// What a failed `open` becomes for the person.
///
/// This is the one place an ACP open failure is translated, including recording a
/// signed-out start issue so readiness stays aligned with failed auth attempts.
pub(crate) fn open_failed(engine_id: &str, kind: ErrorKind, message: Option<&str>) -> CoreError {
    match kind {
        ErrorKind::SessionLost => CoreError::SessionLost,
        ErrorKind::Auth => {
            let msg = auth_sentence_for(engine_id);
            crate::agents::engines::start_issue::note_start_issue(
                engine_id,
                orbyn_contracts::EngineStartIssueKind::SignedOut,
                &msg,
            );
            CoreError::EngineUnavailable(msg)
        }
        ErrorKind::Unsupported => CoreError::EngineUnavailable(
            message
                .unwrap_or("The engine host cannot start this agent.")
                .to_owned(),
        ),
        _ => CoreError::EngineUnavailable(
            message
                .unwrap_or("The engine host refused to start this agent.")
                .to_owned(),
        ),
    }
}

/// Effort choices on a host `models` entry (`efforts` + `defaultEffort`) as a single `effort` option.
pub(super) fn efforts_option(model: &Value) -> Vec<ModelOption> {
    let default_effort = model.get("defaultEffort").and_then(Value::as_str);
    let efforts = model
        .get("efforts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|effort| {
            let id = effort.get("id").and_then(Value::as_str)?.to_owned();
            let label = effort
                .get("label")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| id.clone());
            let default = effort.get("isDefault").and_then(Value::as_bool) == Some(true)
                || default_effort == Some(id.as_str());
            Some(ModelOptionValue {
                id,
                label,
                default,
                description: effort
                    .get("description")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            })
        })
        .collect::<Vec<_>>();
    if efforts.is_empty() {
        Vec::new()
    } else {
        vec![ModelOption {
            id: crate::agents::selection::EFFORT.to_owned(),
            label: "Effort".to_owned(),
            values: efforts,
        }]
    }
}

/// A host `models` reply as the core's catalog: every model keeps the efforts it
/// reported, under the generic `effort` option, with the engine's default marked.
pub fn catalog(value: &Value) -> ModelCatalog {
    let models = value
        .get("models")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|model| {
            let id = model.get("id").and_then(Value::as_str)?.to_owned();
            let options = efforts_option(model);
            let input_modalities = model
                .get("inputModalities")
                .or_else(|| model.get("input_modalities"))
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .map(str::to_owned)
                .collect();
            let context_window = model
                .get("contextWindow")
                .or_else(|| model.get("context_window"))
                .and_then(Value::as_u64)
                .filter(|window| *window > 0);
            let supports_tools = model
                .get("supportsTools")
                .or_else(|| model.get("supports_tools"))
                .and_then(Value::as_bool);
            Some(ModelInfo {
                label: model
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| id.clone()),
                description: model
                    .get("description")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                is_default: model.get("isDefault").and_then(Value::as_bool) == Some(true),
                custom: false,
                options,
                input_modalities,
                context_window,
                supports_tools,
                upgrade: None,
                id,
            })
        })
        .collect();
    ModelCatalog::engine(models)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::engines::start_issue::{clear_start_issue, start_issue};
    use orbyn_contracts::EngineStartIssueKind;

    #[test]
    fn open_failed_auth_records_signed_out_issue_and_bundled_deepseek_wording() {
        let bundled_id = "deepseek:open-failed-auth-test";
        clear_start_issue(bundled_id);
        let err = open_failed(bundled_id, ErrorKind::Auth, Some("401 Unauthorized"));
        assert_eq!(
            err.to_string(),
            crate::agents::driver::diagnostics::BUNDLED_DEEPSEEK_AUTH_MESSAGE
        );
        let issue = start_issue(bundled_id).expect("auth open_failed must record start_issue");
        assert_eq!(issue.kind, EngineStartIssueKind::SignedOut);
        assert_eq!(
            issue.message,
            crate::agents::driver::diagnostics::BUNDLED_DEEPSEEK_AUTH_MESSAGE
        );
        clear_start_issue(bundled_id);

        let external_id = "opencode-open-failed-auth-test";
        clear_start_issue(external_id);
        let ext_err = open_failed(external_id, ErrorKind::Auth, None);
        assert_eq!(
            ext_err.to_string(),
            "This engine is not signed in. Sign in through its own CLI, then try again."
        );
        let ext_issue =
            start_issue(external_id).expect("external auth open_failed must record start_issue");
        assert_eq!(ext_issue.kind, EngineStartIssueKind::SignedOut);
        clear_start_issue(external_id);
    }

    #[test]
    fn confined_host_acp_agent_drops_legacy_plain_secret_like_keys_and_secret_env() {
        let exe = std::env::current_exe().unwrap();
        let mut agent = HostAcpAgent::new(
            "deepseek:work",
            exe.to_string_lossy().into_owned(),
            Vec::new(),
            vec![
                ("PLAIN_SETTING".into(), "plain-value".into()),
                ("DEEPSEEK_API_KEY".into(), "sk-legacy-plain".into()),
            ],
            None,
        );
        agent.secret_env = vec![("DEEPSEEK_API_KEY".into(), "sk-bound".into())];
        let confined = agent.json_for(false).unwrap();
        let confined_env = confined["env"].as_object().unwrap();
        assert_eq!(
            confined_env.get("PLAIN_SETTING"),
            Some(&json!("plain-value"))
        );
        assert!(!confined_env.contains_key("DEEPSEEK_API_KEY"));

        let unconfined = agent.json_for(true).unwrap();
        let unconfined_env = unconfined["env"].as_object().unwrap();
        assert_eq!(
            unconfined_env.get("DEEPSEEK_API_KEY"),
            Some(&json!("sk-bound"))
        );
    }
}
