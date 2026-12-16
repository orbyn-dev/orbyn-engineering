use std::collections::HashSet;
use std::time::Duration;

use orbyn_contracts::{AgUiEvent, PermissionMode};
use serde_json::{Value, json};

use super::efforts::delete_probe_session;
use super::events::UpdateMapper;
use super::handshake::open_raw;
use super::models::{enforce_kiro_autopilot, select_model};
use super::permissions;
use super::run::about_session;
use super::sessions;
use super::{AcpDriver, METHOD_NOT_FOUND, spawn_confined_for};
use crate::agents::driver::rpc::{Inbound, RpcCallError, RpcClient};
use crate::agents::driver::{EngineDriver, EngineEvent, ProbeDir};
use crate::error::{CoreError, Result};
use crate::governance::approvals::Verdict;

const ONE_SHOT_TIMEOUT: Duration = Duration::from_secs(30);
const ONE_SHOT_CLEANUP_TIMEOUT: Duration = Duration::from_secs(2);
const ONE_SHOT_MAX_BYTES: usize = 64 * 1024;

pub(super) fn supports_text_generation(asks: bool, family: &str) -> bool {
    asks && !matches!(family, "fx" | "kiro")
}

/// Runs a single bounded, tool-free ACP prompt inside a fresh empty temp folder and
/// deletes/closes the temporary session when done. Any permission request is denied
/// immediately so a one-shot call never reads, writes or executes tools.
pub(super) async fn run_one_shot(
    driver: &AcpDriver,
    prompt: &str,
    model: Option<&str>,
) -> Result<String> {
    let command = driver.resolve()?;
    let args = driver.launch_args(PermissionMode::Supervised, None);
    let dir = ProbeDir::new()?;
    let owned = driver.base_env();
    let env: Vec<(&str, &str)> = owned
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    let family = driver.family();
    let _process = spawn_confined_for(
        &family,
        &command,
        &args,
        dir.path(),
        &env,
        None,
        driver.secret_source.as_ref(),
    )?;
    let (rpc, mut inbound) = RpcClient::start(_process.stdin, _process.stdout, true);
    let slot = driver.sign_in_slot();
    tokio::time::timeout(ONE_SHOT_TIMEOUT, async move {
        let (session_id, session, init) = open_raw(&rpc, dir.path(), None, dir.path(), &slot)
            .await
            .map_err(|failure| *failure.error)?;
        let result = async {
            enforce_kiro_autopilot(&rpc, &session_id, &session, &family).await?;
            if let Some(model) = crate::agents::selection::explicit_model(model) {
                let _ = select_model(&rpc, &session_id, &session, model).await?;
            }
            let async_turns = sessions::is_v2_wire(&init);
            let prompt_call = rpc.call_detailed(
                "session/prompt",
                json!({
                    "sessionId": session_id,
                    "prompt": [{ "type": "text", "text": prompt }],
                }),
                ONE_SHOT_TIMEOUT,
            );
            tokio::pin!(prompt_call);
            let mut mapper = UpdateMapper::default();
            let mut assistant_ids: HashSet<String> = HashSet::new();
            let mut reply_text = String::new();
            let mut accepted = false;
            let mut overflow = false;
            let handle_message = |message: Inbound,
                                  rpc: &RpcClient,
                                  mapper: &mut UpdateMapper,
                                  assistant_ids: &mut HashSet<String>,
                                  reply_text: &mut String,
                                  overflow: &mut bool|
             -> Option<Value> {
                match message {
                    Inbound::Notification { method, params }
                        if method == "session/update" && about_session(&params, &session_id) =>
                    {
                        let update = params.get("update").unwrap_or(&Value::Null);
                        for event in mapper.on_update(update) {
                            match event {
                                EngineEvent::Agui(AgUiEvent::TextMessageStart {
                                    message_id,
                                    role,
                                }) if role == "assistant" => {
                                    assistant_ids.insert(message_id);
                                }
                                EngineEvent::Agui(AgUiEvent::TextMessageContent {
                                    message_id,
                                    delta,
                                }) if assistant_ids.contains(&message_id) => {
                                    if reply_text.len().saturating_add(delta.len())
                                        > ONE_SHOT_MAX_BYTES
                                    {
                                        *overflow = true;
                                    } else {
                                        reply_text.push_str(&delta);
                                    }
                                }
                                _ => {}
                            }
                        }
                        if async_turns && sessions::is_idle_update(update) {
                            return Some(update.clone());
                        }
                    }
                    Inbound::Notification { .. } => {}
                    Inbound::Request { id, method, params } => {
                        let rpc = rpc.clone();
                        tokio::spawn(async move {
                            if method == "session/request_permission" {
                                let verdict =
                                    Verdict::Deny("One-shot requests cannot use tools.".to_owned());
                                let outcome =
                                    permissions::permission_outcome(&params, &verdict, false);
                                let _ = rpc.respond(id, json!({ "outcome": outcome })).await;
                            } else {
                                let text = format!("Orbyn does not serve {method}.");
                                let _ = rpc.respond_error(id, METHOD_NOT_FOUND, &text).await;
                            }
                        });
                    }
                }
                None
            };

            let mut idle: Option<Value> = None;
            let final_reply: std::result::Result<Value, RpcCallError> = loop {
                if overflow {
                    return Err(CoreError::EngineUnavailable(
                        "The engine returned too much text.".into(),
                    ));
                }
                if accepted && let Some(idle_update) = idle.take() {
                    break Ok(idle_update);
                }
                tokio::select! {
                    biased;
                    message = inbound.recv() => match message {
                        Some(message) => {
                            if let Some(idle_update) = handle_message(
                                message,
                                &rpc,
                                &mut mapper,
                                &mut assistant_ids,
                                &mut reply_text,
                                &mut overflow,
                            ) {
                                idle = Some(idle_update);
                            }
                        }
                        None => {
                            return Err(CoreError::EngineUnavailable(
                                "The engine closed before answering.".into(),
                            ));
                        }
                    },
                    result = &mut prompt_call, if !accepted => {
                        while let Ok(message) = inbound.try_recv() {
                            if let Some(idle_update) = handle_message(
                                message,
                                &rpc,
                                &mut mapper,
                                &mut assistant_ids,
                                &mut reply_text,
                                &mut overflow,
                            ) {
                                idle = Some(idle_update);
                            }
                        }
                        if overflow {
                            return Err(CoreError::EngineUnavailable(
                                "The engine returned too much text.".into(),
                            ));
                        }
                        if async_turns
                            && result
                                .as_ref()
                                .is_ok_and(|reply| reply.get("stopReason").is_none())
                        {
                            accepted = true;
                            continue;
                        }
                        break result;
                    }
                }
            };
            match final_reply {
                Ok(reply) => match reply.get("stopReason").and_then(Value::as_str) {
                    Some("end_turn") => Ok(reply_text),
                    Some("max_tokens") if !reply_text.trim().is_empty() => Ok(reply_text),
                    Some(other) => Err(CoreError::EngineUnavailable(format!(
                        "The agent stopped before finishing ({other})."
                    ))),
                    None => Err(CoreError::EngineUnavailable(
                        "The agent ended the turn without a stop reason.".into(),
                    )),
                },
                Err(error) => Err(error.error),
            }
        }
        .await;
        let _ = tokio::time::timeout(
            ONE_SHOT_CLEANUP_TIMEOUT,
            delete_probe_session(&rpc, &init, &session_id),
        )
        .await;
        result
    })
    .await
    .map_err(|_| CoreError::EngineUnavailable("The engine did not answer in time.".into()))?
}

#[cfg(test)]
mod tests {
    use orbyn_contracts::{CustomEngine, EngineTier};

    use super::*;
    use crate::agents::driver::claude::ClaudeDriver;
    use crate::agents::driver::codex::CodexDriver;
    use crate::agents::engines::known::known_engine;

    #[test]
    fn text_generation_support_matrix_across_providers() {
        let claude = ClaudeDriver::new("claude".into(), Duration::from_secs(60));
        assert!(claude.supports_one_shot());
        assert!(claude.supports_writing());

        let codex = CodexDriver::new("codex".into(), "workspace-write".into());
        assert!(codex.supports_one_shot());
        assert!(codex.supports_writing());

        for id in ["antigravity", "opencode", "pi", "muse", "cursor"] {
            let known = known_engine(id).unwrap_or_else(|| panic!("known engine {id}"));
            let driver = AcpDriver::known(known.as_custom(), known);
            assert!(driver.supports_one_shot(), "{id} should support one_shot");
            assert!(driver.supports_writing(), "{id} should support writing");
        }

        let custom = AcpDriver::new(CustomEngine {
            id: "registry-agent".into(),
            name: "Registry Agent".into(),
            tier: EngineTier::Acp,
            target: "registry-agent".into(),
            args: vec!["acp".into()],
        });
        assert!(custom.supports_one_shot());
        assert!(custom.supports_writing());

        for id in ["fx", "kiro"] {
            let known = known_engine(id).unwrap_or_else(|| panic!("known engine {id}"));
            let driver = AcpDriver::known(known.as_custom(), known);
            assert!(
                !driver.supports_one_shot(),
                "{id} must not support one_shot"
            );
            assert!(!driver.supports_writing(), "{id} must not support writing");
        }
    }
}
