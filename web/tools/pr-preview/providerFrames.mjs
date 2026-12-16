/** Settings → Providers provider frames (Pass 618), kept out of catalog.mjs so its file stays under the structure cap. */
const click = (role, name, more = {}) => ({ do: "click", role, name, ...more });

export const providerFrames = {
  "providers-index": { route: "#/settings/providers", scenario: "providers" },
  "provider-deepseek": { route: "#/settings/providers", scenario: "providers", steps: [click("button", "DeepSeek Harness")] },
  "provider-deepseek-repair": { route: "#/settings/providers", scenario: "providers-repair", steps: [click("button", "DeepSeek Harness")] },
  "provider-antigravity": { route: "#/settings/providers", scenario: "providers", steps: [click("button", "Antigravity")] },
  "provider-codex": { route: "#/settings/providers", scenario: "providers", steps: [click("button", "Codex"), click("tab", "Models")] },
  "provider-claude": { route: "#/settings/providers", scenario: "providers", steps: [click("button", "Claude Code"), click("tab", "Behavior")] },
  "provider-pi": { route: "#/settings/providers", scenario: "providers", steps: [click("button", "Pi"), click("tab", "Behavior")] },
  "provider-opencode": { route: "#/settings/providers", scenario: "providers-binding", steps: [click("button", "OpenCode"), click("tab", "Connections")] },
  "provider-connection-binding": {
  route: "#/settings/providers",
  scenario: "providers-binding",
  steps: [
    click("button", "OpenCode"), click("tab", "Connections"), click("button", "Edit OpenCode · Work"),
    { do: "fill", label: "Server URL", value: "https://gateway.example.com/v1" },
    click("button", "Save"), { do: "wait", ms: 600 },
  ],
},
  "provider-behavior": { route: "#/settings/providers", scenario: "providers-behavior", steps: [click("button", "DeepSeek Harness"), click("tab", "Behavior")] },
  "provider-behavior-variant": { route: "#/settings/providers", scenario: "providers-variant", steps: [click("button", "OpenCode"), click("tab", "Behavior"), { do: "wait", ms: 600 }] },
  "provider-antigravity-behavior": { route: "#/settings/providers", scenario: "providers-antigravity-behavior", steps: [click("button", "Antigravity"), click("tab", "Behavior")] },
  "provider-config": { route: "#/settings/providers", scenario: "providers", steps: [click("button", "OpenCode"), click("tab", "Config")] },
  "provider-usage": { route: "#/settings/providers", scenario: "limits", steps: [click("button", "Codex"), click("tab", "Usage"), { do: "wait", ms: 900 }] },
  "provider-unknown": { route: "#/settings/providers", scenario: "providers", steps: [click("button", "Custom adapter")] },
  "provider-readiness-states": { route: "#/settings/providers", scenario: "providers", steps: [click("button", "Readiness states")] },
  "provider-readiness-shared": { route: "#/settings/providers", scenario: "providers", steps: [click("button", "See the shared record")] },
  "provider-narrow": { route: "#/settings/providers", scenario: "providers", width: 420, steps: [click("button", "Antigravity"), { do: "wait", ms: 600 }] },
};
