//! One-shot text generation for Claude (titles and similar reads): the selected connection's
//! account, endpoint and bound secrets, with no tools, strict MCP and hooks off.

use super::*;
use crate::agents::driver::pipes::one_shot_at;

pub(super) async fn write_text(
    driver: &ClaudeDriver,
    prompt: &str,
    model: Option<&str>,
) -> Result<String> {

        let dir = ProbeDir::new()?;
        let mcp = dir.path().join("mcp.json");
        let settings = dir.path().join("settings.json");
        write_private(&mcp, br#"{"mcpServers":{}}"#)?;
        write_private(&settings, br#"{"disableAllHooks":true}"#)?;
        let mcp = mcp
            .to_str()
            .ok_or_else(|| CoreError::Invalid("Unsupported temporary path.".into()))?;
        let settings = settings
            .to_str()
            .ok_or_else(|| CoreError::Invalid("Unsupported temporary path.".into()))?;
        let mut args = vec![
            "-p",
            "--output-format",
            "text",
            "--tools",
            "",
            "--no-session-persistence",
            "--strict-mcp-config",
            "--mcp-config",
            mcp,
            "--settings",
            settings,
            "--disable-slash-commands",
            "--permission-mode",
            "dontAsk",
        ];
        if let Some(model) = model {
            args.extend(["--model", model]);
        }
        let extra = driver.instance_env(false);
        let mut env = CAPABILITY_ENV.to_vec();
        env.extend(extra.iter().map(|(k, v)| (*k, v.as_str())));
        env.extend(
            driver.launch_env
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str())),
        );
        env.extend(
            driver.launch_secrets
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str())),
        );
        one_shot_at(&driver.program, &args, prompt, dir.path(), &env).await
}
