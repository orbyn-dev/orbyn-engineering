/** Round-23 PR-B model capabilities (Pass 632 4ae6070f): Context/Tools/Input only where reported; Pi + OpenCode native. */
const click = (role, name, more = {}) => ({ do: "click", role, name, ...more });
const openModels = (provider) => [click("button", provider), click("tab", "Models")];
const toTable = { do: "hover", selector: ".pw-models-table", text: "Context" };

export const providerModelCapabilitiesFrames = {
  "provider-models-capabilities": { route: "#/settings/providers", scenario: "providers-models-capabilities", steps: [...openModels("OpenCode"), toTable, { do: "wait", ms: 500 }], wait: 1000 },
  "provider-models-capabilities-pi": { route: "#/settings/providers", scenario: "providers-models-capabilities", steps: [...openModels("Pi"), toTable, { do: "wait", ms: 500 }], wait: 1000 },
  "provider-models-capabilities-absent": { route: "#/settings/providers", scenario: "providers-models-capabilities", steps: [...openModels("Codex"), toTable, { do: "wait", ms: 500 }], wait: 1000 },
  "provider-models-capabilities-narrow": { route: "#/settings/providers", scenario: "providers-models-capabilities", width: 420, steps: [...openModels("OpenCode"), toTable, { do: "wait", ms: 500 }], wait: 1000 },
};
