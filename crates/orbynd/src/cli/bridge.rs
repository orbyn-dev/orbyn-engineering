//! The `acp-mcp-bridge`, `acp-mcp-call` and Claude history commands: no service connection.
use serde_json::Value;

use super::{Failure, Outcome, usage};

fn bridge_endpoint(command: &str) -> Outcome<String> {
    use orbyn_core::agents::acp_mcp_bridge::{ENDPOINT_FILE_ENV, read_endpoint};
    std::env::var_os(ENDPOINT_FILE_ENV)
        .filter(|file| !file.is_empty())
        .and_then(|file| read_endpoint(std::path::Path::new(&file)))
        .ok_or_else(|| {
            usage(format!(
                "{command} needs {ENDPOINT_FILE_ENV} to name the endpoint file an Orbyn run leaves."
            ))
        })
}

pub async fn acp_mcp_bridge() -> Outcome<()> {
    let endpoint = bridge_endpoint("acp-mcp-bridge")?;
    let input = tokio::io::BufReader::new(tokio::io::stdin());
    orbyn_core::agents::acp_mcp_bridge::run_bridge(&endpoint, input, tokio::io::stdout())
        .await
        .map_err(|error| Failure::new(error.to_string()))
}

pub async fn acp_mcp_call(tool: &str, arguments_json: &str) -> Outcome<()> {
    let endpoint = bridge_endpoint("acp-mcp-call")?;
    let arguments: Value = serde_json::from_str(arguments_json)
        .map_err(|_| usage("acp-mcp-call arguments must be valid JSON."))?;
    if !arguments.is_object() {
        return Err(usage("acp-mcp-call arguments must be a JSON object."));
    }
    let result = orbyn_core::agents::acp_mcp_bridge::call_tool(&endpoint, tool, arguments)
        .await
        .map_err(|error| Failure::new(error.to_string()))?;
    println!("{result}");
    Ok(())
}

pub fn claude_history(method: &str, session: &str, options: Option<&str>) -> Outcome<()> {
    use orbyn_core::agents::claude_history::{HistoryOptions, session_messages};
    match method {
        "getSessionMessages" => {}
        "forkSession" => {
            return Err(usage(
                "Forking writes into Claude's own history, which Orbyn only reads. \
                 Use `claude --resume <session-id> --fork-session` instead.",
            ));
        }
        other => return Err(usage(format!("Unknown Claude history method {other}."))),
    }
    let options: HistoryOptions = match options {
        Some(text) => serde_json::from_str(text)
            .map_err(|error| usage(format!("Claude history options are not valid: {error}")))?,
        None => HistoryOptions::default(),
    };
    let messages =
        session_messages(session, &options).map_err(|error| Failure::new(error.to_string()))?;
    println!("{}", Value::from(messages));
    Ok(())
}
