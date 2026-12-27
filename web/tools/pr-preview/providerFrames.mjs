/** Settings → Providers provider frames (Pass 618), kept out of catalog.mjs so its file stays under the structure cap. */
import { click } from "./crewSessionFrames.mjs";

const openConfig = [click("button", "Codex"), click("tab", "Config")];
const scrollToBox = (text) => ({ do: "hover", selector: ".pw-box", text });
const withBox = (text) => [...openConfig, click("radio", "Edit supported profile"), scrollToBox(text), { do: "wait", ms: 400 }];
const readonlyBox = (text) => [...openConfig, scrollToBox(text), { do: "wait", ms: 400 }];
const openModels = (provider) => [click("button", provider), click("tab", "Models")];
const toCapabilitiesTable = { do: "hover", selector: ".pw-models-table", text: "Context" };
const openCodexModels = openModels("Codex");

export const providerFrames = {
  "providers-index": { route: "#/settings/providers", scenario: "providers" },
  "provider-setup-card": { route: "#/settings/providers", scenario: "providers-setup-recovery", steps: [{ do: "wait", ms: 900 }] },
  "provider-setup-card-rechecked": { route: "#/settings/providers", scenario: "providers-setup-recovery", steps: [{ do: "wait", ms: 900 }, click("button", "Recheck", { exact: true }), { do: "wait", ms: 1400 }] },
  "provider-deepseek": { route: "#/settings/providers", scenario: "providers", steps: [click("button", "DeepSeek Harness")] },
  "provider-deepseek-missing": { route: "#/settings/providers", scenario: "providers-deepseek-missing", steps: [click("button", "DeepSeek Harness")] },
  "provider-antigravity": { route: "#/settings/providers", scenario: "providers", steps: [click("button", "Antigravity")] },
  "provider-codex": { route: "#/settings/providers", scenario: "providers", steps: [click("button", "Codex"), click("tab", "Models")] },
  "provider-claude": { route: "#/settings/providers", scenario: "providers", steps: [click("button", "Claude Code"), click("tab", "Behavior")] },
  "provider-pi": { route: "#/settings/providers", scenario: "providers", steps: [click("button", "Pi"), click("tab", "Behavior")] },
  "provider-opencode": { route: "#/settings/providers", scenario: "providers-binding", steps: [click("button", "OpenCode"), click("tab", "Connections")] },
  "provider-connection-binding": {
  route: "#/settings/providers",
  scenario: "providers-binding",
  steps: [
    click("button", "OpenCode"), click("tab", "Connections"), click("button", "Change endpoint: OpenCode · Work"),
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
  "provider-config": { route: "#/settings/providers", scenario: "providers-config-previous", steps: [click("button", "Codex"), click("tab", "Config"), click("radio", "Edit supported profile"), { do: "fill", label: "Model value", value: "gpt-6-max" }, click("button", "Preview changes"), { do: "wait", ms: 600 }, { do: "hover", selector: ".pw-box", text: "Previous version · snapshot available" }] },
  "provider-config-conflict": { route: "#/settings/providers", scenario: "providers-config-conflict", steps: [click("button", "Codex"), click("tab", "Config"), click("radio", "Edit supported profile"), { do: "fill", label: "Model value", value: "gpt-6-max" }, click("button", "Preview changes"), click("button", "Apply changes"), { do: "wait", ms: 900 }, { do: "hover", role: "button", name: "Restore previous version", exact: true }] },
  "provider-config-recovered": { route: "#/settings/providers", scenario: "providers-config-conflict", steps: [click("button", "Codex"), click("tab", "Config"), click("radio", "Edit supported profile"), { do: "fill", label: "Model value", value: "gpt-6-max" }, click("button", "Preview changes"), click("button", "Apply changes"), { do: "wait", ms: 900 }, click("button", "Keep my version"), { do: "wait", ms: 900 }] },
  "provider-config-restore-confirm": { route: "#/settings/providers", scenario: "providers-config-previous", steps: [click("button", "Codex"), click("tab", "Config"), click("radio", "Edit supported profile"), click("button", "Restore previous version"), { do: "wait", ms: 500 }] },
  "provider-config-restored": { route: "#/settings/providers", scenario: "providers-config-previous", steps: [click("button", "Codex"), click("tab", "Config"), click("radio", "Edit supported profile"), click("button", "Restore previous version"), click("button", "Restore version"), { do: "wait", ms: 900 }, { do: "hover", selector: ".pw-callout", text: "The previous profile version was restored atomically" }] },
  "provider-config-unsupported": { route: "#/settings/providers", scenario: "providers", steps: [click("button", "OpenCode"), click("tab", "Config"), { do: "wait", ms: 400 }] },
  "provider-usage": { route: "#/settings/providers", scenario: "limits", steps: [click("button", "Codex"), click("tab", "Usage"), { do: "wait", ms: 900 }] },
  "provider-unknown": { route: "#/settings/providers", scenario: "providers", steps: [click("button", "Custom adapter")] },
  "provider-readiness-states": { route: "#/settings/providers", scenario: "providers", steps: [click("button", "Readiness states")] },
  "provider-readiness-shared": { route: "#/settings/providers", scenario: "providers", steps: [click("button", "See the shared record")] },
  "provider-narrow": { route: "#/settings/providers", scenario: "providers", width: 420, steps: [click("button", "Antigravity"), { do: "wait", ms: 600 }] },
  // Round-22 B2 Codex Config ownership frames (Pass 631 3715de9f): shared+lock, readonly, fallback, isolated, narrow.
  "provider-config-ownership": { route: "#/settings/providers", scenario: "providers-codex-ownership", steps: withBox("Only Orbyn-managed keys"), wait: 1000 },
  "provider-config-ownership-readonly": { route: "#/settings/providers", scenario: "providers-codex-ownership-readonly", steps: readonlyBox("Read-only here"), wait: 1000 },
  "provider-config-ownership-fallback": { route: "#/settings/providers", scenario: "providers-codex-ownership-fallback", steps: readonlyBox("Read-only here"), wait: 1000 },
  "provider-config-ownership-isolated": { route: "#/settings/providers", scenario: "providers-codex-ownership-isolated", steps: withBox("Only Orbyn-managed keys"), wait: 1000 },
  "provider-config-ownership-narrow": { route: "#/settings/providers", scenario: "providers-codex-ownership-readonly", width: 420, steps: [...openConfig, { do: "hover", selector: ".pw-ownership-readonly" }, { do: "wait", ms: 400 }], wait: 1000 },
  // Round-23 model favourites frames (Pass 632 c45ca1f4): Settings → Providers → Models only.
  "provider-models-favourites": { route: "#/settings/providers", scenario: "providers-models-favourites", steps: [...openCodexModels, { do: "hover", selector: ".pw-models-table", text: "Favourite" }, { do: "wait", ms: 500 }], wait: 1000 },
  "provider-models-favourites-narrow": { route: "#/settings/providers", scenario: "providers-models-favourites", width: 420, steps: [...openCodexModels, { do: "hover", selector: ".pw-models-table", text: "Favourite" }, { do: "wait", ms: 500 }], wait: 1000 },
  "provider-models-favourites-empty": { route: "#/settings/providers", scenario: "providers-models-favourites-empty", steps: [...openCodexModels, { do: "hover", selector: ".pw-favourites-empty" }, { do: "wait", ms: 500 }], wait: 1000 },
  "provider-models-favourites-error": { route: "#/settings/providers", scenario: "providers-models-favourites-error", steps: [...openCodexModels, click("button", "Favourite gpt-6-mini"), { do: "wait", ms: 900 }], wait: 1000 },
  "provider-models-favourites-accounts": { route: "#/settings/providers", scenario: "providers-models-favourites-accounts", steps: [...openModels("OpenCode"), { do: "wait", ms: 900 }], wait: 1000 },
  // Round-23 PR-B model capabilities (Pass 632 4ae6070f): Context/Tools/Input only where reported; Pi + OpenCode native.
  "provider-models-capabilities": { route: "#/settings/providers", scenario: "providers-models-capabilities", steps: [...openModels("OpenCode"), toCapabilitiesTable, { do: "wait", ms: 500 }], wait: 1000 },
  "provider-models-capabilities-pi": { route: "#/settings/providers", scenario: "providers-models-capabilities", steps: [...openModels("Pi"), toCapabilitiesTable, { do: "wait", ms: 500 }], wait: 1000 },
  "provider-models-capabilities-absent": { route: "#/settings/providers", scenario: "providers-models-capabilities", steps: [...openModels("Codex"), toCapabilitiesTable, { do: "wait", ms: 500 }], wait: 1000 },
  "provider-models-capabilities-narrow": { route: "#/settings/providers", scenario: "providers-models-capabilities", width: 420, steps: [...openModels("OpenCode"), toCapabilitiesTable, { do: "wait", ms: 500 }], wait: 1000 },
};
