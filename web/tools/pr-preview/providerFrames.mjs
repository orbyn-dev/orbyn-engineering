/** Settings → Providers provider frames (Pass 618), kept out of catalog.mjs so its file stays under the structure cap. */
const click = (role, name, more = {}) => ({ do: "click", role, name, ...more });

export const providerFrames = {
  "providers-index": { route: "#/settings/providers", scenario: "providers" },
  "provider-setup-card": { route: "#/settings/providers", scenario: "providers-setup-recovery", steps: [{ do: "wait", ms: 900 }] },
  "provider-setup-card-rechecked": { route: "#/settings/providers", scenario: "providers-setup-recovery", steps: [{ do: "wait", ms: 900 }, click("button", "Recheck", { exact: true }), { do: "wait", ms: 1400 }] },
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
  "provider-role-defaults": { route: "#/settings/providers", scenario: "providers-role-defaults", steps: [click("button", "Pi"), click("tab", "Behavior"), { do: "select", label: "Layer preview role", value: "builder" }, { do: "wait", ms: 800 }, { do: "fill", label: "Role slug", value: "builder" }, { do: "wait", ms: 500 }] },
  "provider-behavior-stale": { route: "#/settings/providers", scenario: "providers-behavior-stale", steps: [click("button", "DeepSeek Harness"), click("tab", "Behavior"), { do: "select", label: "Account default reasoning effort", value: "low" }, click("button", "Save account default"), { do: "wait", ms: 900 }] },
  "provider-executable": { route: "#/settings/providers", scenario: "providers", steps: [click("button", "Antigravity"), click("button", "Locate executable"), { do: "wait", ms: 600 }] },
  "provider-executable-missing": { route: "#/settings/providers", scenario: "providers-executable-missing", steps: [click("button", "Codex"), { do: "wait", ms: 900 }] },
  "provider-config": { route: "#/settings/providers", scenario: "providers", steps: [click("button", "Codex"), click("tab", "Config"), click("radio", "Edit supported profile"), { do: "fill", label: "Model value", value: "gpt-6-max" }, click("button", "Preview changes"), { do: "wait", ms: 600 }] },
  "provider-config-conflict": { route: "#/settings/providers", scenario: "providers-config-conflict", steps: [click("button", "Codex"), click("tab", "Config"), click("radio", "Edit supported profile"), { do: "fill", label: "Model value", value: "gpt-6-max" }, click("button", "Preview changes"), click("button", "Apply changes"), { do: "wait", ms: 900 }] },
  "provider-config-unsupported": { route: "#/settings/providers", scenario: "providers", steps: [click("button", "OpenCode"), click("tab", "Config"), { do: "wait", ms: 400 }] },
  "provider-usage": { route: "#/settings/providers", scenario: "limits", steps: [click("button", "Codex"), click("tab", "Usage"), { do: "wait", ms: 900 }] },
  "provider-unknown": { route: "#/settings/providers", scenario: "providers", steps: [click("button", "Custom adapter")] },
  "provider-readiness-states": { route: "#/settings/providers", scenario: "providers", steps: [click("button", "Readiness states")] },
  "provider-readiness-shared": { route: "#/settings/providers", scenario: "providers", steps: [click("button", "See the shared record")] },
  "provider-narrow": { route: "#/settings/providers", scenario: "providers", width: 420, steps: [click("button", "Antigravity"), { do: "wait", ms: 600 }] },
};
