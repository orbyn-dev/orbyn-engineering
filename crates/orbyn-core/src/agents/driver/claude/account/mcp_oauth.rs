//! Claude MCP OAuth helpers and URL validation (`mcpAuthenticate`,
//! `mcpSubmitOAuthCallback`, `mcpReconnect`).

use serde::Serialize;
use serde_json::Value;

use crate::agents::driver::host::HostHub;
use crate::error::{CoreError, Result};

const MAX_URL_LENGTH: usize = 16_384;
const MAX_SERVER_NAME_LENGTH: usize = 128;

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct McpAuthStartResult {
    pub requires_user_action: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub auth_url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct McpAuthCallbackResult {
    pub connected: bool,
}

/// Validates an MCP server name from a route path.
pub fn validate_server_name(server: &str) -> Result<&str> {
    let trimmed = server.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_SERVER_NAME_LENGTH
        || trimmed
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '/' || c == '\\')
    {
        return Err(CoreError::Invalid("Invalid MCP server name.".into()));
    }
    Ok(trimmed)
}

/// Validates an OAuth authorization URL returned by an MCP server (`https://` only).
pub fn validate_auth_url(raw: &str) -> Option<String> {
    let text = raw.trim();
    if text.is_empty()
        || text.len() > MAX_URL_LENGTH
        || text.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let url = reqwest::Url::parse(text).ok()?;
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    url.host_str().filter(|h| !h.is_empty())?;
    Some(text.to_owned())
}

/// Validates an OAuth callback URL pasted by the user (`https://` or loopback `http://`).
pub fn validate_callback_url(raw: &str) -> Result<String> {
    let text = raw.trim();
    if text.is_empty()
        || text.len() > MAX_URL_LENGTH
        || text.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(CoreError::Invalid(
            "Enter a valid OAuth callback URL.".into(),
        ));
    }
    let url = reqwest::Url::parse(text)
        .map_err(|_| CoreError::Invalid("Enter a valid OAuth callback URL.".into()))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err(CoreError::Invalid(
            "OAuth callback URL must not include credentials.".into(),
        ));
    }
    let Some(host) = url.host_str() else {
        return Err(CoreError::Invalid(
            "Enter a valid OAuth callback URL.".into(),
        ));
    };
    let ok = match url.scheme() {
        "https" => !host.is_empty(),
        "http" => matches!(host, "localhost" | "127.0.0.1" | "[::1]" | "::1"),
        _ => false,
    };
    if !ok {
        return Err(CoreError::Invalid(
            "OAuth callback URL must use https:// or loopback http://.".into(),
        ));
    }
    Ok(text.to_owned())
}

/// Parses the host's `mcpAuthenticate` reply into [`McpAuthStartResult`].
pub fn parse_auth_start_reply(reply: &Value) -> McpAuthStartResult {
    let auth_url = reply
        .get("authUrl")
        .or_else(|| reply.get("auth_url"))
        .and_then(Value::as_str)
        .and_then(validate_auth_url);
    let requires_user_action = reply
        .get("requiresUserAction")
        .or_else(|| reply.get("requires_user_action"))
        .and_then(Value::as_bool)
        .unwrap_or(auth_url.is_some());
    McpAuthStartResult {
        requires_user_action,
        auth_url,
    }
}

/// Parses the host's `mcpSubmitOAuthCallback` reply into [`McpAuthCallbackResult`].
pub fn parse_auth_callback_reply(reply: &Value) -> McpAuthCallbackResult {
    let connected = reply
        .get("connected")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    McpAuthCallbackResult { connected }
}

/// Starts MCP server OAuth authentication through the active Claude SDK host.
pub async fn mcp_authenticate(
    host: Option<&HostHub>,
    engine_id: &str,
    server: &str,
) -> Result<McpAuthStartResult> {
    let server = validate_server_name(server)?;
    let hub = host.ok_or_else(|| {
        CoreError::Unsupported("MCP OAuth requires the Claude SDK engine host.".into())
    })?;
    let reply = hub.claude_mcp_authenticate(engine_id, server).await?;
    Ok(parse_auth_start_reply(&reply))
}

/// Completes MCP server OAuth authentication by submitting the callback URL to the Claude SDK host.
pub async fn mcp_oauth_callback_url(
    host: Option<&HostHub>,
    engine_id: &str,
    server: &str,
    callback_url: &str,
) -> Result<McpAuthCallbackResult> {
    let server = validate_server_name(server)?;
    let validated = validate_callback_url(callback_url)?;
    let hub = host.ok_or_else(|| {
        CoreError::Unsupported("MCP OAuth requires the Claude SDK engine host.".into())
    })?;
    let reply = hub
        .claude_mcp_submit_oauth_callback(engine_id, server, &validated)
        .await?;
    Ok(parse_auth_callback_reply(&reply))
}

/// Reconnects an MCP server on the active Claude SDK host session.
pub async fn mcp_reconnect(host: Option<&HostHub>, engine_id: &str, server: &str) -> Result<()> {
    let server = validate_server_name(server)?;
    let hub = host.ok_or_else(|| {
        CoreError::Unsupported("MCP reconnect requires the Claude SDK engine host.".into())
    })?;
    let _ = hub.claude_mcp_reconnect(engine_id, server).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn validates_mcp_urls_and_server_names() {
        assert_eq!(validate_server_name("linear").unwrap(), "linear");
        assert!(validate_server_name("").is_err());
        assert!(validate_server_name("a/b").is_err());
        assert!(validate_server_name("a b").is_err());

        assert_eq!(
            validate_auth_url("https://mcp.linear.app/authorize?state=1").as_deref(),
            Some("https://mcp.linear.app/authorize?state=1")
        );
        assert!(validate_auth_url("http://mcp.linear.app/authorize").is_none());
        assert!(validate_auth_url("https://user:pass@mcp.linear.app/authorize").is_none());

        assert!(validate_callback_url("http://localhost:8765/callback?code=abc").is_ok());
        assert!(validate_callback_url("http://127.0.0.1:8765/callback?code=abc").is_ok());
        assert!(validate_callback_url("https://app.example.com/callback?code=abc").is_ok());
        assert!(validate_callback_url("http://example.com/callback?code=abc").is_err());
        assert!(validate_callback_url("javascript:alert(1)").is_err());
    }

    #[test]
    fn parses_mcp_host_replies() {
        let start = parse_auth_start_reply(&json!({
            "requiresUserAction": true,
            "authUrl": "https://example.com/oauth"
        }));
        assert!(start.requires_user_action);
        assert_eq!(start.auth_url.as_deref(), Some("https://example.com/oauth"));

        let bad_url = parse_auth_start_reply(&json!({
            "authUrl": "http://insecure.example.com/oauth"
        }));
        assert!(!bad_url.requires_user_action);
        assert!(bad_url.auth_url.is_none());

        assert!(parse_auth_callback_reply(&json!({ "connected": true })).connected);
        assert!(!parse_auth_callback_reply(&json!({ "connected": false })).connected);
    }
}
