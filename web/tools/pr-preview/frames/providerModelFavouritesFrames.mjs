/** Round-23 model favourites frames (Pass 632 c45ca1f4): Settings → Providers → Models only. */
const click = (role, name, more = {}) => ({ do: "click", role, name, ...more });
const openCodexModels = [click("button", "Codex"), click("tab", "Models")];

export const providerModelFavouritesFrames = {
  "provider-models-favourites": { route: "#/settings/providers", scenario: "providers-models-favourites", steps: [...openCodexModels, { do: "hover", selector: ".pw-models-table", text: "Favourite" }, { do: "wait", ms: 500 }], wait: 1000 },
  "provider-models-favourites-narrow": { route: "#/settings/providers", scenario: "providers-models-favourites", width: 420, steps: [...openCodexModels, { do: "hover", selector: ".pw-models-table", text: "Favourite" }, { do: "wait", ms: 500 }], wait: 1000 },
  "provider-models-favourites-empty": { route: "#/settings/providers", scenario: "providers-models-favourites-empty", steps: [...openCodexModels, { do: "hover", selector: ".pw-favourites-empty" }, { do: "wait", ms: 500 }], wait: 1000 },
  "provider-models-favourites-error": { route: "#/settings/providers", scenario: "providers-models-favourites-error", steps: [...openCodexModels, click("button", "Favourite gpt-6-mini"), { do: "wait", ms: 900 }], wait: 1000 },
  "provider-models-favourites-accounts": { route: "#/settings/providers", scenario: "providers-models-favourites-accounts", steps: [click("button", "OpenCode"), click("tab", "Models"), { do: "wait", ms: 900 }], wait: 1000 },
};
