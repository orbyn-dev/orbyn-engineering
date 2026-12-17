/** Round-25: read-only Permissions & MCP section in Behavior (Codex/Claude full; other providers absent copy); host Behavior frames refreshed. */
const click = (role, name, more = {}) => ({ do: "click", role, name, ...more });
const openBehavior = (provider, more = {}) => [click("button", provider), click("tab", "Behavior"), ...(more.after ?? [])];
const toPolicy = { do: "hover", selector: "[data-policy-section]", text: "Permissions & MCP" };
const toPolicyHeading = { do: "hover", selector: "[data-policy-section] h3", text: "Permissions & MCP" };
const wait = { do: "wait", ms: 700 };

export const providerMcpPermissionsFrames = {
  "provider-mcp-permissions": { route: "#/settings/providers", scenario: "providers-mcp-permissions", steps: [...openBehavior("Codex"), toPolicy, wait], wait: 1100 },
  "provider-mcp-permissions-claude": { route: "#/settings/providers", scenario: "providers-mcp-permissions", steps: [...openBehavior("Claude Code"), toPolicy, wait], wait: 1100 },
  "provider-mcp-permissions-locked": { route: "#/settings/providers", scenario: "providers-mcp-permissions-locked", steps: [...openBehavior("Codex"), toPolicy, wait], wait: 1100 },
  "provider-mcp-permissions-unknown": { route: "#/settings/providers", scenario: "providers-mcp-permissions-unknown", steps: [...openBehavior("Codex"), toPolicy, wait], wait: 1100 },
  "provider-mcp-permissions-absent": { route: "#/settings/providers", scenario: "providers-mcp-permissions-absent", steps: [...openBehavior("Pi"), toPolicy, wait], wait: 1100 },
  "provider-mcp-permissions-empty": { route: "#/settings/providers", scenario: "providers-mcp-permissions-empty", steps: [...openBehavior("Codex"), toPolicy, wait], wait: 1100 },
  "provider-mcp-permissions-narrow": { route: "#/settings/providers", scenario: "providers-mcp-permissions", width: 420, steps: [...openBehavior("Codex"), toPolicyHeading, wait], wait: 1100 },
};
