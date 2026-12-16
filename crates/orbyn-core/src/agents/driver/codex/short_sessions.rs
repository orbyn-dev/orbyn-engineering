use std::collections::HashSet;
use std::ffi::OsString;
use std::path::Path;

use serde_json::{Value, json};

use super::catalog::{
    apply_configured_tier, apply_cyber_access_config, apply_preferred_default, parse_model,
    read_daybreak_config_toml,
};
use super::protocol::{is_invalid_encrypted_content, is_missing_thread};
use super::runtime::{
    codex_home_launch_args, materialize_shadow_home, resolve_codex_executable,
    resolve_shared_codex_home,
};
use super::tools::{codex_tools, listed_pages};
use super::{CALL_TIMEOUT, CodexDriver, MODEL_PAGES, TOOLS_DEADLINE, text};
use crate::agents::driver::ModelCatalog;
use crate::agents::driver::pipes::spawn_engine_with;
use crate::agents::driver::rpc::RpcClient;
use crate::error::{CoreError, Result};

/// An app-server kept alive only for a read. Dropping it ends the process.
pub(super) struct ShortSession {
    pub(super) rpc: RpcClient,
    _process: crate::host::process::ManagedChild,
}

impl CodexDriver {
    pub(super) async fn short_session(&self) -> Result<ShortSession> {
        self.short_session_in(&std::env::temp_dir()).await
    }

    /// The three status lists of a short app-server, reduced to names and states. Each is
    /// read on its own: one that does not answer leaves its group out rather than hiding
    /// the rest. The app and plugin lists are very large, so they never leave this function whole.
    pub(super) async fn read_tools(
        &self,
        cwd: &std::path::Path,
    ) -> Option<orbyn_contracts::EngineTools> {
        let deadline = std::time::Instant::now() + TOOLS_DEADLINE;
        let left = || deadline.saturating_duration_since(std::time::Instant::now());
        let session = self.short_session_experimental(cwd).await.ok()?;
        let (servers, servers_cut) =
            listed_pages(&session.rpc, "mcpServerStatus/list", deadline).await;
        let (apps, apps_cut) = listed_pages(&session.rpc, "app/list", deadline).await;
        let plugins = if left().is_zero() {
            None
        } else {
            session
                .rpc
                .call("plugin/list", json!({}), left())
                .await
                .ok()
        };
        if servers.is_none() && apps.is_none() && plugins.is_none() {
            return None;
        }
        let mut tools = codex_tools(servers.as_ref(), apps.as_ref(), plugins.as_ref());
        tools.incomplete = servers_cut || apps_cut;
        Some(tools)
    }

    /// One tool's descriptor from the app's own server: `mcpServerStatus/list` limited
    /// to that server. A server the engine no longer has, one that failed or needs a
    /// sign-in, or a list that answered with an error is an error rather than an
    /// unknown tool, so a caller never reports empty metadata as fact.
    pub(super) async fn app_tool_info(
        &self,
        cwd: &std::path::Path,
        server: &str,
        tool: &str,
    ) -> Result<Option<Value>> {
        let unreachable = || {
            CoreError::EngineUnavailable(
                "The app's server could not be asked for its tool list.".into(),
            )
        };
        let session = self
            .short_session_experimental(cwd)
            .await
            .map_err(|_| unreachable())?;
        let reply = session
            .rpc
            .call(
                "mcpServerStatus/list",
                json!({ "serverName": server, "detail": "toolsAndAuthOnly" }),
                CALL_TIMEOUT,
            )
            .await
            .map_err(|_| unreachable())?;
        tool_in_reply(&reply, server, tool)
    }

    /// Forks a Codex thread at an optional kept turn, unarchiving or reverting after fork if needed.
    pub(super) async fn fork_thread(
        &self,
        cwd: &Path,
        session: &str,
        at_turn: Option<&str>,
    ) -> Result<Option<String>> {
        let short = self.short_session_with(cwd, true).await?;
        let mut used_fallback = false;
        let reply = match call_fork(&short.rpc, cwd, session, at_turn).await {
            Ok(v) => v,
            Err((_code, msg)) if is_archived_error(&msg) => {
                short
                    .rpc
                    .call(
                        "thread/unarchive",
                        json!({ "threadId": session }),
                        CALL_TIMEOUT,
                    )
                    .await?;
                match call_fork(&short.rpc, cwd, session, at_turn).await {
                    Ok(v) => v,
                    Err((code, msg))
                        if at_turn.is_some() && is_last_turn_unsupported(code, &msg) =>
                    {
                        used_fallback = true;
                        call_fork(&short.rpc, cwd, session, None)
                            .await
                            .map_err(|(_, e)| map_fork_error(&e))?
                    }
                    Err((_, e)) => return Err(map_fork_error(&e)),
                }
            }
            Err((code, msg)) if at_turn.is_some() && is_last_turn_unsupported(code, &msg) => {
                used_fallback = true;
                call_fork(&short.rpc, cwd, session, None)
                    .await
                    .map_err(|(_, e)| map_fork_error(&e))?
            }
            Err((_, e)) => return Err(map_fork_error(&e)),
        };
        let forked_id = reply
            .pointer("/thread/id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| {
                CoreError::EngineUnavailable("Codex did not return a forked thread id.".into())
            })?
            .to_owned();
        if used_fallback && let Some(kept) = at_turn {
            revert_after_turn(&short.rpc, &forked_id, kept).await?;
        }
        Ok(Some(forked_id))
    }

    async fn short_session_experimental(&self, cwd: &Path) -> Result<ShortSession> {
        self.short_session_with(cwd, true).await
    }

    pub(super) async fn short_session_in(&self, cwd: &Path) -> Result<ShortSession> {
        self.short_session_with(cwd, false).await
    }

    async fn short_session_with(&self, cwd: &Path, experimental: bool) -> Result<ShortSession> {
        let command = resolve_codex_executable(&self.program, self.data_dir.as_deref())?;
        let mut args = vec![OsString::from("app-server")];
        let mut env_home = None;
        if let Some(sh) = self.shadow_home.as_deref() {
            materialize_shadow_home(&resolve_shared_codex_home(), sh)?;
            args.extend(codex_home_launch_args(sh));
            env_home = Some(sh.to_string_lossy().into_owned());
        }
        args.extend(
            super::one_shot::codex_endpoint_args(self.base_url.as_deref())
                .into_iter()
                .map(OsString::from),
        );
        let mut owned: Vec<(String, String)> = Vec::new();
        if let Some(h) = &env_home {
            owned.push(("CODEX_HOME".into(), h.clone()));
        }
        owned.extend(self.instance_spawn_env(false));
        let env: Vec<(&str, &str)> = owned
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let process = spawn_engine_with(&command, &args, cwd, &env)?;
        let (rpc, _inbound) = RpcClient::start(process.stdin, process.stdout, false);
        let init = if experimental {
            json!({
                "clientInfo": { "name": "orbyn", "version": env!("CARGO_PKG_VERSION") },
                "capabilities": { "experimentalApi": true },
            })
        } else {
            json!({ "clientInfo": { "name": "orbyn", "version": env!("CARGO_PKG_VERSION") } })
        };
        rpc.call("initialize", init, CALL_TIMEOUT).await?;
        rpc.notify("initialized", None).await?;
        Ok(ShortSession {
            rpc,
            _process: process.child,
        })
    }

    pub(super) async fn read_models(&self) -> Result<Option<ModelCatalog>> {
        let session = self.short_session().await?;
        let mut models = Vec::new();
        let mut cursor = Value::Null;
        for _ in 0..MODEL_PAGES {
            let p = json!({ "cursor": cursor, "limit": 100, "includeHidden": false });
            let page = session.rpc.call("model/list", p, CALL_TIMEOUT).await?;
            let items = page.get("data").and_then(Value::as_array);
            models.extend(items.into_iter().flatten().filter_map(parse_model));
            let next = page.get("nextCursor").cloned().unwrap_or(Value::Null);
            if next.is_null() || next == cursor {
                break;
            }
            cursor = next;
        }
        let cfg = session
            .rpc
            .call(
                "config/read",
                json!({ "includeLayers": false }),
                CALL_TIMEOUT,
            )
            .await
            .ok();
        let cfg_obj = cfg.as_ref().and_then(|r| r.get("config"));
        if let Some(tier) = cfg_obj.and_then(|c| text(c, "service_tier")) {
            apply_configured_tier(&mut models, &tier);
        }
        let acc = session
            .rpc
            .call(
                "account/read",
                json!({ "refreshToken": false }),
                CALL_TIMEOUT,
            )
            .await
            .ok();
        let is_api_key = acc
            .as_ref()
            .and_then(|r| r.pointer("/account/type"))
            .and_then(Value::as_str)
            == Some("apiKey");
        let programs_on = cfg_obj
            .and_then(|c| c.pointer("/features/api_key_cyber_access_programs"))
            .and_then(Value::as_bool)
            == Some(true);
        let daybreak = cfg_obj
            .and_then(|c| c.get("daybreak"))
            .and_then(Value::as_bool)
            .or_else(|| read_daybreak_config_toml(self.shadow_home.as_deref()));
        apply_cyber_access_config(&mut models, daybreak, is_api_key && !programs_on);
        apply_preferred_default(&mut models);
        Ok(Some(ModelCatalog::engine(models)))
    }

    pub(super) async fn call_mcp_app_tool(
        &self,
        cwd: &Path,
        server: &str,
        tool: &str,
        arguments: &Value,
    ) -> Result<Value> {
        let session = self.short_session_in(cwd).await?;
        let thread = session
            .rpc
            .call(
                "thread/start",
                json!({ "cwd": cwd, "sandbox": "read-only", "approvalPolicy": "never", "ephemeral": true }),
                CALL_TIMEOUT,
            )
            .await?;
        let tid = thread
            .pointer("/thread/id")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                CoreError::EngineUnavailable("Codex started no thread for the app's call.".into())
            })?;
        session
            .rpc
            .call(
                "mcpServer/tool/call",
                json!({ "server": server, "threadId": tid, "tool": tool, "arguments": arguments }),
                CALL_TIMEOUT,
            )
            .await
    }

    pub(super) async fn revert_thread(
        &self,
        cwd: &Path,
        session: &str,
        before_turn: &str,
    ) -> Result<Option<String>> {
        let short = self.short_session_in(cwd).await?;
        match short
            .rpc
            .call(
                "thread/resume",
                json!({ "threadId": session, "cwd": cwd }),
                CALL_TIMEOUT,
            )
            .await
        {
            Ok(_) => {}
            Err(error)
                if is_missing_thread(&error.to_string())
                    || is_invalid_encrypted_content(&error.to_string()) =>
            {
                return Err(CoreError::SessionLost);
            }
            Err(error) => return Err(error),
        }
        short
            .rpc
            .call(
                "thread/revert",
                json!({ "threadId": session, "beforeTurnId": before_turn }),
                CALL_TIMEOUT,
            )
            .await?;
        Ok(None)
    }
}

async fn call_fork(
    rpc: &RpcClient,
    cwd: &Path,
    session: &str,
    at_turn: Option<&str>,
) -> std::result::Result<Value, (Option<i64>, String)> {
    let mut body = json!({
        "threadId": session,
        "cwd": cwd,
        "excludeTurns": true,
    });
    if let Some(turn_id) = at_turn {
        body["lastTurnId"] = json!(turn_id);
    }
    rpc.call_detailed("thread/fork", body, CALL_TIMEOUT)
        .await
        .map_err(|e| (e.code, e.error.to_string()))
}

fn is_archived_error(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("is archived") || lower.contains("codex unarchive")
}

fn is_last_turn_unsupported(code: Option<i64>, msg: &str) -> bool {
    code == Some(-32602) || msg.to_ascii_lowercase().contains("lastturnid")
}

fn map_fork_error(msg: &str) -> CoreError {
    if is_missing_thread(msg) || is_invalid_encrypted_content(msg) {
        CoreError::SessionLost
    } else {
        CoreError::EngineUnavailable(msg.to_owned())
    }
}

async fn revert_after_turn(rpc: &RpcClient, forked_id: &str, kept_turn: &str) -> Result<()> {
    let mut cursor: Option<String> = None;
    let mut seen = HashSet::new();
    let mut oldest_reverted: Option<String> = None;
    let mut found_kept = false;
    for _ in 0..1000 {
        let mut params = json!({
            "threadId": forked_id,
            "sortDirection": "desc",
            "itemsView": "summary",
            "limit": 100,
        });
        if let Some(c) = cursor.as_deref() {
            params["cursor"] = json!(c);
        }
        let page = rpc.call("thread/turns/list", params, CALL_TIMEOUT).await?;
        let turns = page
            .get("data")
            .or_else(|| page.get("turns"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten();
        for t in turns {
            let Some(tid) = t.get("id").and_then(Value::as_str) else {
                continue;
            };
            if tid == kept_turn {
                found_kept = true;
                break;
            }
            oldest_reverted = Some(tid.to_owned());
        }
        if found_kept {
            break;
        }
        let next = page
            .get("nextCursor")
            .and_then(Value::as_str)
            .filter(|c| !c.is_empty())
            .map(str::to_owned);
        let Some(next) = next else { break };
        if !seen.insert(next.clone()) {
            break;
        }
        cursor = Some(next);
    }
    if !found_kept {
        return Err(CoreError::EngineUnavailable(format!(
            "Codex thread {forked_id} did not contain turn {kept_turn}."
        )));
    }
    if let Some(before) = oldest_reverted {
        rpc.call(
            "thread/revert",
            json!({ "threadId": forked_id, "beforeTurnId": before }),
            CALL_TIMEOUT,
        )
        .await?;
    }
    Ok(())
}

/// One tool's descriptor from a `mcpServerStatus/list` reply that was asked for one server.
/// The entry is picked by exact name, so an engine that ignores `serverName` and lists
/// other servers (or only another one) can never give this server another's tool: that is
/// "not available", an error. An entry with no `tools` object says nothing about its
/// tools, so that state is unknown (an error), not "not advertised" (`None`).
fn tool_in_reply(reply: &Value, server: &str, tool: &str) -> Result<Option<Value>> {
    let entry = reply
        .get("data")
        .and_then(Value::as_array)
        .and_then(|servers| {
            servers
                .iter()
                .find(|entry| entry.get("name").and_then(Value::as_str) == Some(server))
        })
        .ok_or_else(|| CoreError::EngineUnavailable("The app's server is not available.".into()))?;
    let broken = entry
        .get("toolsError")
        .and_then(Value::as_str)
        .is_some_and(|why| !why.trim().is_empty())
        || entry.get("authStatus").and_then(Value::as_str) == Some("notLoggedIn")
        || matches!(
            entry.get("runtimeStatus").and_then(Value::as_str),
            Some("failed" | "authenticationRequired" | "disabled" | "cancelled")
        );
    if broken {
        return Err(CoreError::EngineUnavailable(
            "The app's server cannot list its tools.".into(),
        ));
    }
    let Some(tools) = entry.get("tools").and_then(Value::as_object) else {
        return Err(CoreError::EngineUnavailable(
            "The app's server did not say which tools it has.".into(),
        ));
    };
    if let Some(found) = tools.get(tool) {
        return Ok(Some(found.clone()));
    }
    if matches!(
        entry.get("runtimeStatus").and_then(Value::as_str),
        Some("notStarted" | "starting")
    ) {
        return Err(CoreError::EngineUnavailable(
            "The app's server is still starting, so it listed no tools.".into(),
        ));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, description: &str) -> Value {
        json!({
            "name": name, "authStatus": "unsupported", "runtimeStatus": "connected",
            "tools": { "show_widget": { "name": "show_widget", "description": description } },
        })
    }

    fn unavailable(result: Result<Option<Value>>) -> bool {
        matches!(result, Err(CoreError::EngineUnavailable(_)))
    }

    #[test]
    fn mcp_app_a_reply_without_a_tools_object_is_unknown_not_unadvertised() {
        let base = |extra: Value| {
            let mut entry = json!({ "name": "demo", "authStatus": "unsupported", "runtimeStatus": "connected" });
            entry
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            json!({ "data": [entry] })
        };
        for reply in [
            base(json!({})),
            base(json!({ "tools": null })),
            base(json!({ "tools": [{ "name": "show_widget" }] })),
            base(json!({ "tools": "show_widget" })),
        ] {
            assert!(
                unavailable(tool_in_reply(&reply, "demo", "show_widget")),
                "{reply}"
            );
        }
        // An object that does not list the tool is still the honest "not advertised".
        let empty = base(json!({ "tools": {} }));
        assert!(matches!(
            tool_in_reply(&empty, "demo", "show_widget"),
            Ok(None)
        ));
    }

    #[test]
    fn mcp_app_the_exact_server_name_picks_the_entry_in_a_multi_entry_reply() {
        let reply = json!({ "data": [
            entry("other", "OTHER"), entry("demo", "DEMO"), entry("demo-two", "TWO"),
            entry("Demo", "CASE"), entry(" demo", "SPACE"),
        ] });
        let found = tool_in_reply(&reply, "demo", "show_widget")
            .unwrap()
            .unwrap();
        assert_eq!(found["description"], "DEMO");
        let found = tool_in_reply(&reply, "demo-two", "show_widget")
            .unwrap()
            .unwrap();
        assert_eq!(found["description"], "TWO");
    }

    #[test]
    fn mcp_app_a_reply_that_ignores_the_server_name_cannot_yield_another_servers_tool() {
        // An engine that ignored `serverName` and answered with other servers only.
        let reply = json!({ "data": [entry("other", "OTHER"), entry("third", "THIRD")] });
        assert!(unavailable(tool_in_reply(&reply, "demo", "show_widget")));
        // Nor does a near name, or a tool whose own name matches but whose server does not.
        let reply = json!({ "data": [entry("demo2", "NEAR"), entry("DEMO", "UPPER")] });
        assert!(unavailable(tool_in_reply(&reply, "demo", "show_widget")));
        let empty = json!({ "data": [] });
        assert!(unavailable(tool_in_reply(&empty, "demo", "show_widget")));
        assert!(unavailable(tool_in_reply(
            &json!({}),
            "demo",
            "show_widget"
        )));
    }

    #[test]
    fn mcp_app_a_broken_or_starting_entry_is_never_none() {
        for entry in [
            json!({ "name": "demo", "tools": {}, "toolsError": "x" }),
            json!({ "name": "demo", "tools": {}, "authStatus": "notLoggedIn" }),
            json!({ "name": "demo", "tools": {}, "runtimeStatus": "failed" }),
            json!({ "name": "demo", "tools": {}, "runtimeStatus": "starting" }),
        ] {
            let reply = json!({ "data": [entry] });
            assert!(
                unavailable(tool_in_reply(&reply, "demo", "show_widget")),
                "{reply}"
            );
        }
    }

    /// A real `mcpServerStatus/list` reply asked for one server, captured from a
    /// 0.166.0 app-server with two stdio servers configured. In the same session the
    /// call without `serverName` listed both servers and started both, while this one
    /// listed and started only `alpha`; `runtimeStatus` is null on the live entry.
    const RECORDED: &str = include_str!("../fixtures/codex-0.166.0-mcp-server-status.json");

    #[test]
    fn mcp_app_a_recorded_server_status_reply_reads_as_advertised() {
        let reply: Value = serde_json::from_str(RECORDED).unwrap();
        let found = tool_in_reply(&reply, "alpha", "alpha_tool")
            .unwrap()
            .unwrap();
        assert_eq!(found["name"], "alpha_tool");
        assert_eq!(found["description"], "alpha_tool from alpha");
        assert_eq!(found["inputSchema"]["properties"]["text"]["type"], "string");
        // The reply names this one server only, so the other configured server is an error.
        assert!(unavailable(tool_in_reply(&reply, "beta", "beta_tool")));
        // The live entry's null `runtimeStatus` is neither broken nor still starting, so a
        // tool it does not advertise is the honest "not advertised".
        assert!(matches!(
            tool_in_reply(&reply, "alpha", "missing"),
            Ok(None)
        ));
    }
}
