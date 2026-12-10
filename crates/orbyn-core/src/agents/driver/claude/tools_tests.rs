use super::mcp::{claude_tools, init_tools, parse_mcp_list};
use super::settings::rule_name;
use super::*;
use orbyn_contracts::AgUiEvent;

#[test]
fn mcp_list_names_are_read_with_their_state() {
    let text = "Checking MCP server health…\n\nclaude.ai Claude Docs: https://api.anthropic.com/v1/pages/mcp - ✔ Connected\nclaude.ai Canva: https://mcp.canva.com/mcp - ! Needs authentication\nplugin:foo:bar: npx -y thing - ✘ Failed to connect\n";
    let listed = parse_mcp_list(text);
    let names: Vec<_> = listed.iter().map(|one| one.name.as_str()).collect();
    assert_eq!(
        names,
        ["claude.ai Claude Docs", "claude.ai Canva", "plugin:foo:bar"]
    );
    assert_eq!(listed[1].state, "! Needs authentication");
    assert_eq!(rule_name("plugin:foo:bar"), "plugin_foo_bar");
}

fn group<'a>(
    tools: &'a orbyn_contracts::EngineTools,
    id: &str,
) -> Option<&'a orbyn_contracts::ToolGroup> {
    tools.groups.iter().find(|one| one.id == id)
}

const LISTED_AT: &str = "2026-11-08T10:00:00Z";

fn listed_at(text: &str) -> crate::agents::tools_report::ListedServers {
    crate::agents::tools_report::ListedServers {
        at: LISTED_AT.into(),
        servers: parse_mcp_list(text),
    }
}

#[test]
fn claude_tools_say_when_the_cli_was_asked_and_where_the_list_came_from() {
    let listed = listed_at("claude.ai Vercel: https://mcp.vercel.com - ✔ Connected\n");
    let both = claude_tools(Some(&listed), Some(&json!({ "plugins": [] })));
    assert_eq!(
        both.source, "check+run",
        "servers asked, the rest from a run's frame"
    );
    assert_eq!(
        both.checked_at.as_deref(),
        Some(LISTED_AT),
        "the time the CLI ran, not now"
    );
    let only = claude_tools(Some(&listed), None);
    assert_eq!(only.source, "check");
    let frame_only = claude_tools(None, Some(&json!({ "plugins": [] })));
    assert_eq!(frame_only.source, "run");
    assert_eq!(frame_only.checked_at, None);
}

#[test]
fn claude_tools_sort_servers_connectors_and_states() {
    use orbyn_contracts::ToolState;
    let listed = listed_at(
        "github: npx -y gh-mcp - ✔ Connected\n\
         postgres-dev: pg-mcp - ✘ Failed to connect — Command not found: pg-mcp\n\
         claude.ai Vercel: https://mcp.vercel.com - ✔ Connected\n\
         claude.ai Google Drive: https://x - ! Needs authentication\n",
    );
    let init = json!({
        "plugins": ["orbyn-skills"], "builtin": ["Bash", "Read"],
        "orbyn_tools": 5, "skills": 39,
    });
    let tools = claude_tools(Some(&listed), Some(&init));
    assert!(tools.reported);
    let mcp = group(&tools, "mcp").unwrap();
    assert_eq!(mcp.count, 2);
    assert_eq!(mcp.items[0].state, ToolState::Ready);
    assert_eq!(mcp.items[1].state, ToolState::Failed);
    assert_eq!(
        mcp.items[1].reason.as_deref(),
        Some("Command not found: pg-mcp")
    );
    let connectors = group(&tools, "connectors").unwrap();
    assert_eq!(connectors.items[0].name, "Vercel");
    assert_eq!(connectors.items[1].state, ToolState::NeedsSignIn);
    assert!(connectors.items[1].sign_in_url.is_some());
    assert_eq!(group(&tools, "plugins").unwrap().count, 1);
    assert_eq!(group(&tools, "builtin").unwrap().count, 2);
    assert_eq!(group(&tools, "orbyn").unwrap().count, 5);
    assert_eq!(group(&tools, "skills").unwrap().count, 39);
    assert!(tools.not_reported.is_empty(), "{:?}", tools.not_reported);
}

#[test]
fn claude_tools_before_any_run_leave_out_what_only_a_run_reports() {
    let listed = listed_at("claude.ai Vercel: https://mcp.vercel.com - ✔ Connected\n");
    let tools = claude_tools(Some(&listed), None);
    assert!(!tools.reported);
    assert!(group(&tools, "connectors").is_some());
    for id in ["builtin", "orbyn", "plugins", "skills"] {
        assert!(tools.not_reported.contains(&id.to_owned()), "{id}");
    }
}

#[test]
fn claude_tools_fall_back_to_the_frame_when_the_cli_cannot_list() {
    use orbyn_contracts::ToolState;
    let init = json!({ "mcp_servers": [
        { "name": "claude.ai Canva", "status": "needs-auth" },
        { "name": "claude.ai Vercel", "status": "pending" },
        { "name": MCP_SERVER_NAME, "status": "connected" },
    ] });
    let tools = claude_tools(None, Some(&init));
    let connectors = group(&tools, "connectors").unwrap();
    assert_eq!(connectors.items[0].state, ToolState::NeedsSignIn);
    assert_eq!(connectors.items[1].state, ToolState::Starting);
    assert_eq!(
        group(&tools, "mcp").unwrap().count,
        0,
        "our own server is not the person's"
    );
}

#[test]
fn the_init_frame_is_recorded_by_name_only() {
    let frame = json!({
        "type": "system", "subtype": "init",
        "mcp_servers": [
            { "name": "claude.ai Vercel", "status": "pending", "source": "claudeai",
              "url": "https://secret.example/token=abc" }
        ],
        "plugins": [{ "name": "cowork-plugin-management", "path": "/home/me/.claude/x" }],
        "tools": ["Bash", "Read"],
    });
    let Some(EngineEvent::Agui(AgUiEvent::Custom { name, value })) = init_tools(&frame) else {
        panic!("expected a custom event");
    };
    assert_eq!(name, "engine.tools");
    assert_eq!(value["mcp_servers"][0]["name"], "claude.ai Vercel");
    assert_eq!(value["plugins"], json!(["cowork-plugin-management"]));
    assert_eq!(value["tools"], 2);
    let text = value.to_string();
    assert!(
        !text.contains("secret.example") && !text.contains("/home/me"),
        "{text}"
    );
}
