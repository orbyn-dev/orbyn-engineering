/** Round-22 B2 Codex Config ownership frames (Pass 631 3715de9f): shared+lock, readonly, fallback, isolated, narrow. */
const click = (role, name, more = {}) => ({ do: "click", role, name, ...more });
const openConfig = [click("button", "Codex"), click("tab", "Config")];
// Hover the managed-key box so the capture shows the facts and the locked/disabled inputs below the alerts.
const scrollToBox = (text) => ({ do: "hover", selector: ".pw-box", text });
const withBox = (text) => [...openConfig, click("radio", "Edit supported profile"), scrollToBox(text), { do: "wait", ms: 400 }];
const readonlyBox = (text) => [...openConfig, scrollToBox(text), { do: "wait", ms: 400 }];

export const providerConfigOwnershipFrames = {
  "provider-config-ownership": { route: "#/settings/providers", scenario: "providers-codex-ownership", steps: withBox("Only Orbyn-managed keys"), wait: 1000 },
  "provider-config-ownership-readonly": { route: "#/settings/providers", scenario: "providers-codex-ownership-readonly", steps: readonlyBox("Read-only here"), wait: 1000 },
  "provider-config-ownership-fallback": { route: "#/settings/providers", scenario: "providers-codex-ownership-fallback", steps: readonlyBox("Read-only here"), wait: 1000 },
  "provider-config-ownership-isolated": { route: "#/settings/providers", scenario: "providers-codex-ownership-isolated", steps: withBox("Only Orbyn-managed keys"), wait: 1000 },
  "provider-config-ownership-narrow": { route: "#/settings/providers", scenario: "providers-codex-ownership-readonly", width: 420, steps: [...openConfig, { do: "hover", selector: ".pw-ownership-readonly" }, { do: "wait", ms: 400 }], wait: 1000 },
};
