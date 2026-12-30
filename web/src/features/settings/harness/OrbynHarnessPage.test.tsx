import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as harnessApi from "../../../api/endpoints/harness";
import { ApiFailure, NETWORK_ERROR } from "../../../api/client";
import { ORBYN_HARNESS_ENGINE_ID } from "../../../product/engines/harnessModel";
import { useModelStore } from "../../../product/state/modelStore";
import { useRoute } from "../../../product/state/route";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { wire } from "../../../wire.test-support";
import { SettingsPage } from "../SettingsPage";
import { ScopeSentence } from "../rows/ScopeSentence";
import { SettingsScopeProvider } from "../rows/SettingsScopeContext";
import { OrbynHarnessPage } from "./OrbynHarnessPage";
import { searchSettings } from "../settingsSearch";
import { MAX_PROFILE_ID_LEN, formatHarnessError, slugifyProfileId, uniqueProfileId } from "./harnessPresets";

async function removeAnthropicKey(user: ReturnType<typeof userEvent.setup>, card: HTMLElement) {
  await user.click(within(card).getByRole("button", { name: "Edit Anthropic" }));
  await user.click(within(card).getByRole("button", { name: "Remove key for Anthropic" }));
  await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Remove key" }));
  await user.click(within(card).getByRole("button", { name: "Close edit for Anthropic" }));
}

function RoutedSettings() {
  const route = useRoute();
  return (
    <SettingsPage
      section={route.name === "settings" ? route.section : "providers"}
      row={route.name === "settings" ? route.row : undefined}
      onClose={() => undefined}
    />
  );
}

function StandaloneHarness() {
  return (
    <SettingsScopeProvider section="providers">
      <h1 data-page-title>Providers &amp; Models</h1>
      <ScopeSentence />
      <OrbynHarnessPage />
    </SettingsScopeProvider>
  );
}

beforeEach(() => {
  installMockFetch();
  window.location.hash = "#/settings/harness";
  Element.prototype.scrollIntoView = vi.fn();
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("Orbyn Harness folded into Providers & Models (#/settings/providers)", () => {
  it("folds Orbyn Harness into Providers & Models, preserves legacy #/settings/harness alias, and indexes all harness search terms to real DOM ids", async () => {
    const user = userEvent.setup();
    window.location.hash = "#/settings/general";
    render(<RoutedSettings />);

    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    const navLinks = within(nav).getAllByRole("link").map((link) => link.textContent);
    expect(navLinks).not.toContain("Orbyn Harness");
    expect(navLinks).toContain("Providers & Models");

    const searchQueries = [
      "Orbyn Harness",
      "API key",
      "OpenAI",
      "Anthropic",
      "DeepSeek API",
      "Gemini API",
      "OpenRouter",
      "Ollama",
      "Local model",
      "Custom endpoint",
      "Coding tools verification",
    ];
    for (const query of searchQueries) {
      const hits = searchSettings(query, false);
      expect(hits.some((item) => item.section === "providers"), `expected providers match for "${query}"`).toBe(true);
    }

    const searchBox = screen.getByRole("combobox", { name: "Search settings" });
    await user.type(searchBox, "Coding tools verification");
    await user.click(screen.getByRole("option", { name: "Coding tools verification · Providers & Models" }));

    expect(await screen.findByRole("heading", { level: 1, name: "Providers & Models" })).toBeInTheDocument();
    await waitFor(() => {
      const anchor = document.getElementById("harness-coding-tools");
      expect(anchor).not.toBeNull();
      expect(anchor).toHaveFocus();
    });
    expect(document.getElementById("harness-status")).not.toBeNull();
    expect(document.getElementById("harness-providers")).not.toBeNull();
    // Single Default model control across Providers & Models (no duplicate inside embedded Harness status card).
    expect(screen.queryByRole("combobox", { name: /Default model for/ })).toBeNull();
  });

  it("shows honest Not configured empty state and 7 quick-connect presets with official ProviderLogo marks", async () => {
    render(<StandaloneHarness />);

    expect(await screen.findByRole("heading", { level: 1, name: "Providers & Models" })).toBeInTheDocument();
    expect(screen.getAllByText("Not configured").length).toBeGreaterThanOrEqual(1);
    expect(screen.queryByText(/Ready · Coding tools enabled/i)).toBeNull();

    const defaultSelect = screen.getByRole("combobox", { name: "Default model for All projects" });
    expect(defaultSelect).not.toHaveAttribute("aria-label");
    expect(defaultSelect).toBeDisabled();

    const presetGroup = screen.getByRole("group", { name: "Quick-connect API provider presets" });
    const buttons = within(presetGroup).getAllByRole("button");
    expect(buttons).toHaveLength(7);
    const brands = buttons.map((btn) => btn.querySelector("svg.provider-logo")?.getAttribute("data-provider"));
    expect(brands).toEqual(["claude", "codex", "deepseek", "gemini", "openrouter", "ollama", "custom"]);
  });

  it("completes the full <30s setup, multi-model discovery, tool verification, default model scope, inline edit, revoke, and confirmed delete flow", async () => {
    const user = userEvent.setup();
    render(<StandaloneHarness />);

    // 1. Click Anthropic preset -> enter write-only API key -> Fetch models -> select multiple models -> Save.
    const presetGroup = await screen.findByRole("group", { name: "Quick-connect API provider presets" });
    await user.click(within(presetGroup).getByRole("button", { name: /^Anthropic\b/i }));

    const keyInput = screen.getByLabelText("API key");
    expect(keyInput).toHaveAttribute("type", "password");
    expect(keyInput).toHaveAttribute("autocomplete", "off");
    await user.type(keyInput, "sk-ant-test-secret-value");

    await user.click(screen.getByRole("button", { name: "Fetch models" }));
    const checklist = await screen.findByRole("group", { name: "Enabled models" });
    const opusCheckbox = within(checklist).getByRole("checkbox", { name: "claude-opus-4-6" });
    const haikuCheckbox = within(checklist).getByRole("checkbox", { name: "claude-haiku-4-5-20251001" });
    await user.click(opusCheckbox);
    await user.click(haikuCheckbox);
    expect(opusCheckbox).toBeChecked();
    expect(haikuCheckbox).toBeChecked();

    await user.click(screen.getByRole("button", { name: "Save provider" }));

    // 2. Profile card appears; readiness is honest Text-only until tools are verified; secret is never echoed.
    const card = await screen.findByRole("article", { name: "API provider Anthropic" });
    expect(card.querySelector('svg.provider-logo[data-provider="claude"]')).not.toBeNull();
    expect(within(card).getByText("Key saved")).toBeVisible();
    await user.click(within(card).getByText("Details"));
    expect(within(card).getByText("Not tested")).toBeVisible();
    expect(within(card).getByText(/Default · claude-sonnet-4-6 · 3 models/)).toBeVisible();
    expect(document.body.textContent).not.toContain("sk-ant-test-secret-value");
    expect(screen.getByText("Text-only · Verify coding tools")).toBeVisible();

    const probe = vi.spyOn(harnessApi, "testHarnessProfile");
    // 3. Explicit Verify coding tools upgrades readiness to Ready · Coding tools enabled.
    await user.click(within(card).getByRole("button", { name: "Test coding tools for Anthropic" }));
    await user.click(screen.getByRole("button", { name: "Run verification" }));
    await waitFor(() => expect(screen.getByText("Ready · Coding tools enabled")).toBeVisible());
    expect(probe.mock.calls[0]?.[1]).toMatchObject({
      model_id: "claude-sonnet-4-6",
      expected: { revision: 1, capability_version: 1, probe_generation: "" },
      allow_metered_tool_probe: true,
    });
    probe.mockRestore();
    expect(within(card).getByText("Tools verified")).toBeVisible();
    expect(within(card).getByText(/3 models listed/)).toBeVisible();
    expect(card.textContent).not.toContain("model(s)");

    // 4. Select default model for All projects, then override for a specific project and reset back.
    const defaultSelect = screen.getByRole("combobox", { name: "Default model for All projects" });
    expect(defaultSelect).toBeEnabled();
    await user.selectOptions(defaultSelect, "anthropic:claude-opus-4-6");
    await waitFor(() => expect(defaultSelect).toHaveValue("anthropic:claude-opus-4-6"));

    // Verify dynamic mock catalog for orbyn-harness updated with enabled models.
    const catalogRes = await fetch("/api/engines/orbyn-harness/models");
    const catalog = (await catalogRes.json()) as { models: { id: string; supports_tools: boolean }[] };
    expect(catalog.models.map((m) => m.id)).toContain("anthropic:claude-opus-4-6");
    expect(catalog.models.filter((m) => m.supports_tools).map((m) => m.id)).toEqual(["anthropic:claude-sonnet-4-6"]);
    expect(screen.getByText("Text-only · Verify coding tools")).toBeVisible();
    const testModel = within(card).getByRole("button", { name: "Test model for Anthropic" });
    await user.click(testModel);
    await user.click(within(screen.getByRole("listbox")).getByRole("option", { name: "claude-opus-4-6" }));
    expect(within(card).getByText("Not tested")).toBeVisible();
    expect(within(card).queryByText(/3 models listed/)).toBeNull();
    await user.click(within(card).getByRole("button", { name: "Test text for Anthropic" }));
    expect(screen.getByText(/may charge/)).toHaveTextContent("claude-opus-4-6");
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(within(card).getByText("Not tested")).toBeVisible();
    await user.click(within(card).getByRole("button", { name: "Test text for Anthropic" }));
    await user.click(screen.getByRole("button", { name: "Run verification" }));
    expect(await within(card).findByText("Text only")).toBeVisible();
    await user.click(testModel);
    await user.click(within(screen.getByRole("listbox")).getByRole("option", { name: "claude-sonnet-4-6" }));
    expect(within(card).getByText("Tools verified")).toBeVisible();
    expect(defaultSelect).toHaveValue("anthropic:claude-opus-4-6");

    // Switch scope to a project via ScopeSentence, override model, then Reset to All projects.
    await user.click(await screen.findByRole("button", { name: "Project scope: All projects" }));
    const projectItems = screen.getAllByRole("menuitemradio");
    const projectChoice = projectItems.find((item) => item.textContent && item.textContent !== "All projects");
    expect(projectChoice).toBeDefined();
    await user.click(projectChoice!);
    await waitFor(() => expect(screen.getByText("Inheriting from All projects.")).toBeVisible());

    await user.selectOptions(defaultSelect, "anthropic:claude-haiku-4-5-20251001");
    const resetBtn = await screen.findByRole("button", { name: "Reset to All projects" });
    expect(resetBtn).toBeVisible();
    await user.click(resetBtn);
    await waitFor(() => expect(defaultSelect).toHaveValue("anthropic:claude-opus-4-6"));

    // 5. Inline Edit directly inside this card (never jumping to top of list).
    await user.click(within(card).getByRole("button", { name: "Edit Anthropic" }));
    const inlineForm = within(card).getByRole("form", { name: "Edit Anthropic" });
    expect(within(inlineForm).getByText("Key saved in this profile")).toBeVisible();

    // A probe advances the saved capability version and would invalidate the open editor's detected facts.
    for (const name of ["Test connection for Anthropic", "Test coding tools for Anthropic"]) {
      expect(within(card).getByRole("button", { name })).toBeDisabled();
    }

    // HARNESS-007: Editing model_id does NOT warn about revision bump; changing endpoint URL DOES.
    const modelInput = within(inlineForm).getByLabelText("Default model ID");
    await user.clear(modelInput);
    await user.type(modelInput, "claude-opus-4-6");
    expect(within(inlineForm).queryByText(/bumps the profile revision/i)).toBeNull();

    const urlInput = within(inlineForm).getByLabelText("Endpoint URL");
    await user.type(urlInput, "/proxy");
    expect(within(inlineForm).getByText(/bumps the profile revision/i)).toBeVisible();
    // Revert URL back so we don't clear the key during this edit check.
    await user.clear(urlInput);
    await user.type(urlInput, "https://api.anthropic.com");
    expect(within(inlineForm).queryByText(/bumps the profile revision/i)).toBeNull();

    // Replace key inline via PUT /api/harness/profiles/{id}/secret.
    await user.click(within(inlineForm).getByRole("button", { name: "Replace key" }));
    await user.type(within(inlineForm).getByLabelText("API key"), "sk-ant-rotated-key");
    await user.click(within(inlineForm).getByRole("button", { name: "Save key" }));
    expect(await within(inlineForm).findByText("API key saved.")).toBeVisible();

    // Expand Advanced disclosure and add a custom HTTP header.
    await user.click(within(inlineForm).getByRole("button", { name: "Advanced" }));
    await user.click(within(inlineForm).getByRole("button", { name: "Add header" }));
    await user.type(within(inlineForm).getByRole("textbox", { name: "Header name 1" }), "x-team");
    await user.type(within(inlineForm).getByRole("textbox", { name: "Header value 1" }), "core");
    await user.click(within(inlineForm).getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(within(card).queryByRole("form", { name: "Edit Anthropic" })).toBeNull());

    for (const name of ["Test connection for Anthropic", "Test coding tools for Anthropic"]) {
      expect(within(card).getByRole("button", { name })).toBeEnabled();
    }

    // 6. Revoke key -> card shows Revoked & Restricted, top readiness reverts to Not configured.
    await removeAnthropicKey(user, card);
    await waitFor(() => expect(within(card).getByText("Key revoked")).toBeVisible());
    expect(within(card).queryByText("Restricted")).toBeNull();
    expect(screen.getAllByText("Not configured").length).toBeGreaterThanOrEqual(1);

    // 7. Delete opens ConfirmDialog -> Cancel preserves card -> Confirm removes profile.
    await user.click(within(card).getByRole("button", { name: "More actions for Anthropic" }));
    await user.click(screen.getByRole("menuitem", { name: "Delete provider Anthropic" }));
    const confirmDialog = await screen.findByRole("dialog", { name: "Delete Anthropic?" });
    await user.click(within(confirmDialog).getByRole("button", { name: "Cancel" }));
    expect(screen.getByRole("article", { name: "API provider Anthropic" })).toBeVisible();

    await user.click(within(card).getByRole("button", { name: "More actions for Anthropic" }));
    await user.click(screen.getByRole("menuitem", { name: "Delete provider Anthropic" }));
    const confirmAgain = await screen.findByRole("dialog", { name: "Delete Anthropic?" });
    await user.click(within(confirmAgain).getByRole("button", { name: "Delete provider" }));
    await waitFor(() => expect(screen.queryByRole("article", { name: "API provider Anthropic" })).toBeNull());
    expect(screen.getByRole("group", { name: "Quick-connect API provider presets" })).toBeVisible();
  });

  it("blocks all probes when the service cannot target individual models", async () => {
    const profile = await harnessApi.upsertHarnessProfile({
      profile_id: "old", name: "Legacy", model_id: "first", allowed_models: ["first", "second"],
      protocol: "open_ai_chat_completions", url_mode: "base_url", endpoint_url: "http://127.0.0.1:11434/v1",
      explicit_local_trust: true, auth_mode: "none_local_trusted",
    });
    delete profile.probe_generation;
    vi.spyOn(harnessApi, "listHarnessProfiles").mockResolvedValue({ profiles: [profile] });
    const probe = vi.spyOn(harnessApi, "testHarnessProfile");
    render(<StandaloneHarness />);
    const card = within(await screen.findByRole("article", { name: "API provider Legacy" }));
    expect(card.getByText(/Update the Orbyn service/)).toBeVisible();
    for (const name of ["Test connection for Legacy", "Test text for Legacy", "Test coding tools for Legacy"]) {
      expect(card.queryByRole("button", { name })).toBeNull();
    }
    expect(probe).not.toHaveBeenCalled();
    expect(card.getByRole("button", { name: "Edit Legacy" })).toBeEnabled();
  });

  it("supports Ollama / Local loopback preset with no API key and free Test connection", async () => {
    const user = userEvent.setup();
    render(<RoutedSettings />);

    const presetGroup = await screen.findByRole("group", { name: "Quick-connect API provider presets" });
    await user.click(within(presetGroup).getByRole("button", { name: /Ollama \/ Local/i }));

    expect(screen.queryByLabelText("API key")).toBeNull();
    expect(screen.getByLabelText("Endpoint URL")).toHaveValue("http://127.0.0.1:11434/v1");

    await user.click(screen.getByRole("button", { name: "Fetch models" }));
    expect(await screen.findByRole("checkbox", { name: "qwen2.5-coder:14b" })).toBeVisible();

    await user.click(screen.getByRole("button", { name: "Save provider" }));
    const card = await screen.findByRole("article", { name: "API provider Ollama Local" });
    expect(within(card).getByText("No key required")).toBeVisible();
    expect(within(card).queryByRole("button", { name: "Revoke key for Ollama Local" })).toBeNull();

    await user.click(within(card).getByText("Details"));
    // Free Test connection transitions Not tested -> Reachable without falsely enabling coding tools.
    await user.click(within(card).getByRole("button", { name: "Test connection for Ollama Local" }));
    await waitFor(() => expect(within(card).getByText("Reachable", { exact: true })).toBeVisible());
    expect(screen.getByText("Text-only · Verify coding tools")).toBeVisible();
  });

  it("preserves HTTP 503 OS Keychain errors, caps generated profile_id slugs at 64 chars, and binds new key atomically on endpoint change", async () => {
    // 1. HTTP 503 keychain errors surface actionable message instead of generic offline notice.
    const keychainErr = new ApiFailure("keychain_unavailable", "OS Keychain is locked. Unlock Keychain Access and retry.", 503);
    expect(formatHarnessError(keychainErr)).toBe("OS Keychain is locked. Unlock Keychain Access and retry.");
    const keychainFailed = new ApiFailure("keychain_failed", "Could not store secret in OS Keychain.", 503);
    expect(formatHarnessError(keychainFailed)).toBe("Could not store secret in OS Keychain.");
    expect(formatHarnessError(new ApiFailure(NETWORK_ERROR, "offline", 0))).toMatch(/offline/i);

    // 2. Generated slugs and collision suffixes stay strictly <= 64 chars with no trailing hyphen.
    const longName = `${"Enterprise Production Anthropic Gateway ".repeat(3)}Primary`;
    const baseSlug = slugifyProfileId(longName);
    expect(baseSlug.length).toBeLessThanOrEqual(MAX_PROFILE_ID_LEN);
    expect(baseSlug.endsWith("-")).toBe(false);
    const colliding = uniqueProfileId(longName, [baseSlug, `${baseSlug.slice(0, 62).replace(/-+$/, "")}-2`]);
    expect(colliding.length).toBeLessThanOrEqual(MAX_PROFILE_ID_LEN);
    expect(colliding).toMatch(/-3$/);

    // 3. Disables standalone Save key when endpoint URL changed so Save changes binds key atomically.
    const user = userEvent.setup();
    render(<RoutedSettings />);
    const presetGroup = await screen.findByRole("group", { name: "Quick-connect API provider presets" });
    await user.click(within(presetGroup).getByRole("button", { name: /^Anthropic —/ }));
    await user.type(screen.getByLabelText("API key"), "sk-ant-initial");
    await user.click(screen.getByRole("button", { name: "Save provider" }));

    const card = await screen.findByRole("article", { name: "API provider Anthropic" });
    await user.click(within(card).getByRole("button", { name: "Edit Anthropic" }));
    const inlineForm = within(card).getByRole("form", { name: "Edit Anthropic" });

    await user.click(within(inlineForm).getByRole("button", { name: "Replace key" }));
    const newKeyInput = within(inlineForm).getByLabelText("API key");
    expect(newKeyInput).toHaveFocus();
    await user.type(newKeyInput, "sk-ant-new-gateway-key");

    const urlInput = within(inlineForm).getByLabelText("Endpoint URL");
    await user.clear(urlInput);
    await user.type(urlInput, "https://proxy.example.com/anthropic");

    expect(within(inlineForm).getByRole("button", { name: "Save key" })).toBeDisabled();
    expect(within(inlineForm).getByText("Click Save changes below to bind this new key to the updated endpoint.")).toBeVisible();

    await user.click(within(inlineForm).getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(within(card).queryByRole("form", { name: "Edit Anthropic" })).toBeNull());
    expect(within(card).getByText("Key saved")).toBeVisible();
  });

  it("shows honest readiness when active default provider is revoked while another verified provider exists", async () => {
    const user = userEvent.setup();
    render(<StandaloneHarness />);

    // Add Anthropic, verify tools, set as default.
    const presetGroup = await screen.findByRole("group", { name: "Quick-connect API provider presets" });
    await user.click(within(presetGroup).getByRole("button", { name: /^Anthropic —/ }));
    await user.type(screen.getByLabelText("API key"), "sk-ant-default");
    await user.click(screen.getByRole("button", { name: "Save provider" }));
    const anthropicCard = await screen.findByRole("article", { name: "API provider Anthropic" });
    await user.click(within(anthropicCard).getByText("Details"));
    await user.click(within(anthropicCard).getByRole("button", { name: "Test coding tools for Anthropic" }));
    await user.click(screen.getByRole("button", { name: "Run verification" }));
    await waitFor(() => expect(screen.getByText("Ready · Coding tools enabled")).toBeVisible());
    await user.selectOptions(screen.getByRole("combobox", { name: "Default model for All projects" }), "anthropic:claude-sonnet-4-6");

    // Add Ollama Local and verify tools on it too.
    await user.click(screen.getByRole("button", { name: "Add API provider" }));
    await user.click(screen.getByRole("button", { name: /^Ollama \/ Local —/ }));
    await user.click(screen.getByRole("button", { name: "Save provider" }));
    const ollamaCard = await screen.findByRole("article", { name: "API provider Ollama Local" });
    await user.click(within(ollamaCard).getByText("Details"));
    await user.click(within(ollamaCard).getByRole("button", { name: "Test coding tools for Ollama Local" }));
    await user.click(screen.getByRole("button", { name: "Run verification" }));
    await waitFor(() => expect(within(ollamaCard).getByText("Tools verified")).toBeVisible());

    // Revoke Anthropic (still the selected effective default) -> status MUST NOT stay "Ready · Coding tools enabled".
    await removeAnthropicKey(user, anthropicCard);
    await waitFor(() => expect(screen.getByText("Select an active default model")).toBeVisible());
    expect(screen.queryByText("Ready · Coding tools enabled")).toBeNull();
  });

  it("displays the formatted backend error inside ConfirmDialog when provider deletion fails", async () => {
    const user = userEvent.setup();
    render(<RoutedSettings />);

    const presetGroup = await screen.findByRole("group", { name: "Quick-connect API provider presets" });
    await user.click(within(presetGroup).getByRole("button", { name: /^Anthropic —/ }));
    await user.type(screen.getByLabelText("API key"), "sk-ant-del-test");
    await user.click(screen.getByRole("button", { name: "Save provider" }));

    const card = await screen.findByRole("article", { name: "API provider Anthropic" });
    const baseFetch = globalThis.fetch;
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      if ((init?.method ?? "GET").toUpperCase() === "DELETE" && url.includes("/api/harness/profiles/anthropic")) {
        return new Response(
          JSON.stringify({ code: "keychain_failed", message: "OS Keychain refused to delete secret." }),
          { status: 503, headers: { "Content-Type": "application/json" } },
        );
      }
      return baseFetch(input, init);
    });

    await user.click(within(card).getByRole("button", { name: "More actions for Anthropic" }));
    await user.click(screen.getByRole("menuitem", { name: "Delete provider Anthropic" }));
    const dialog = await screen.findByRole("dialog", { name: "Delete Anthropic?" });
    await user.click(within(dialog).getByRole("button", { name: "Delete provider" }));

    expect(await within(dialog).findByRole("alert")).toHaveTextContent("OS Keychain refused to delete secret.");
    expect(within(dialog).queryByText("Something went wrong.")).toBeNull();
  });

  it("reloads useModelStore, refreshes useWorkspace engines, and refreshes readiness on every profile mutation without a page reload", async () => {
    const user = userEvent.setup();
    useModelStore.setState({ byEngine: {}, labels: {}, loading: {}, errors: {} });
    await useWorkspace.getState().refreshEngines();
    // Simulate Composer ModelPicker loading orbyn-harness while empty (populates started set with []).
    await useModelStore.getState().reload(ORBYN_HARNESS_ENGINE_ID);
    expect(useModelStore.getState().byEngine[ORBYN_HARNESS_ENGINE_ID]?.models).toEqual([]);
    expect(useWorkspace.getState().engines.data?.find((e) => e.id === ORBYN_HARNESS_ENGINE_ID)?.auth).toBe("logged_out");

    const syncCounts = () => {
      const calls = wire().filter((c) => c.method === "GET");
      return {
        models: calls.filter((c) => c.path.startsWith(`/api/engines/${ORBYN_HARNESS_ENGINE_ID}/models`)).length,
        engines: calls.filter((c) => /^\/api\/engines(?:\?|$)/.test(c.path)).length,
        readiness: calls.filter((c) => c.path.startsWith(`/api/engines/${ORBYN_HARNESS_ENGINE_ID}/readiness`)).length,
      };
    };

    render(<StandaloneHarness />);

    // 1. Save Anthropic with two enabled models -> live store sync populates models and flips engine auth to logged_in.
    const presetGroup = await screen.findByRole("group", { name: "Quick-connect API provider presets" });
    await user.click(within(presetGroup).getByRole("button", { name: /^Anthropic —/ }));
    await user.type(screen.getByLabelText("API key"), "sk-ant-sync-key");
    await user.click(screen.getByRole("button", { name: "Fetch models" }));
    const checklist = await screen.findByRole("group", { name: "Enabled models" });
    await user.click(within(checklist).getByRole("checkbox", { name: "claude-opus-4-6" }));
    await user.click(screen.getByRole("button", { name: "Save provider" }));

    const card = await screen.findByRole("article", { name: "API provider Anthropic" });
    await waitFor(() => {
      const models = useModelStore.getState().byEngine[ORBYN_HARNESS_ENGINE_ID]?.models ?? [];
      expect(models.map((m) => m.id)).toEqual(expect.arrayContaining(["anthropic:claude-sonnet-4-6", "anthropic:claude-opus-4-6"]));
      expect(models.find((m) => m.id === "anthropic:claude-sonnet-4-6")?.supports_tools).toBe(false);
      expect(useWorkspace.getState().engines.data?.find((e) => e.id === ORBYN_HARNESS_ENGINE_ID)?.auth).toBe("logged_in");
      expect(syncCounts().readiness).toBeGreaterThanOrEqual(1);
    });

    // 2. Verify coding tools -> store reflects supports_tools: true immediately.
    await user.click(within(card).getByText("Details"));
    await user.click(within(card).getByRole("button", { name: "Test coding tools for Anthropic" }));
    await user.click(screen.getByRole("button", { name: "Run verification" }));
    await waitFor(() => {
      const model = useModelStore.getState().byEngine[ORBYN_HARNESS_ENGINE_ID]?.models.find(
        (m) => m.id === "anthropic:claude-sonnet-4-6",
      );
      expect(model?.supports_tools).toBe(true);
    });

    // 3. Select default model -> updates is_default in useModelStore and triggers readiness refresh.
    const beforeDefault = syncCounts();
    const defaultSelect = screen.getByRole("combobox", { name: "Default model for All projects" });
    await user.selectOptions(defaultSelect, "anthropic:claude-opus-4-6");
    await waitFor(() => {
      const models = useModelStore.getState().byEngine[ORBYN_HARNESS_ENGINE_ID]?.models ?? [];
      expect(models.find((m) => m.id === "anthropic:claude-opus-4-6")?.is_default).toBe(true);
      expect(models.find((m) => m.id === "anthropic:claude-sonnet-4-6")?.is_default).toBe(false);
      const after = syncCounts();
      expect(after.models).toBeGreaterThan(beforeDefault.models);
      expect(after.engines).toBeGreaterThan(beforeDefault.engines);
      expect(after.readiness).toBeGreaterThan(beforeDefault.readiness);
    });

    // 4. Replace key inline -> non-tautologically verifies reload, engines refresh, and readiness refresh all fire.
    await user.click(within(card).getByRole("button", { name: "Edit Anthropic" }));
    const inlineForm = within(card).getByRole("form", { name: "Edit Anthropic" });
    await user.click(within(inlineForm).getByRole("button", { name: "Replace key" }));
    await user.type(within(inlineForm).getByLabelText("API key"), "sk-ant-rotated-sync");
    const beforeReplace = syncCounts();
    await user.click(within(inlineForm).getByRole("button", { name: "Save key" }));
    expect(await within(inlineForm).findByText("API key saved.")).toBeVisible();
    await waitFor(() => {
      const after = syncCounts();
      expect(after.models).toBeGreaterThan(beforeReplace.models);
      expect(after.engines).toBeGreaterThan(beforeReplace.engines);
      expect(after.readiness).toBeGreaterThan(beforeReplace.readiness);
      expect(useWorkspace.getState().engines.data?.find((e) => e.id === ORBYN_HARNESS_ENGINE_ID)?.auth).toBe("logged_in");
    });
    await user.click(within(inlineForm).getByRole("button", { name: "Cancel" }));

    // 5. Revoke key -> store immediately empties models and flips engine auth back to logged_out.
    await removeAnthropicKey(user, card);
    await waitFor(() => {
      expect(useModelStore.getState().byEngine[ORBYN_HARNESS_ENGINE_ID]?.models).toEqual([]);
      expect(useWorkspace.getState().engines.data?.find((e) => e.id === ORBYN_HARNESS_ENGINE_ID)?.auth).toBe("logged_out");
    });

    // 6. Re-save key via Edit -> Save changes -> store restores models and logged_in.
    await user.click(within(card).getByRole("button", { name: "Edit Anthropic" }));
    const editForm = within(card).getByRole("form", { name: "Edit Anthropic" });
    await user.type(within(editForm).getByLabelText("API key"), "sk-ant-restored-sync");
    await user.click(within(editForm).getByRole("button", { name: "Save changes" }));
    await waitFor(() => {
      const models = useModelStore.getState().byEngine[ORBYN_HARNESS_ENGINE_ID]?.models ?? [];
      expect(models.map((m) => m.id)).toContain("anthropic:claude-sonnet-4-6");
      expect(useWorkspace.getState().engines.data?.find((e) => e.id === ORBYN_HARNESS_ENGINE_ID)?.auth).toBe("logged_in");
    });

    // 7. Delete profile -> store clears models and flips engine auth back to logged_out.
    await user.click(within(card).getByRole("button", { name: "More actions for Anthropic" }));
    await user.click(screen.getByRole("menuitem", { name: "Delete provider Anthropic" }));
    const dialog = await screen.findByRole("dialog", { name: "Delete Anthropic?" });
    await user.click(within(dialog).getByRole("button", { name: "Delete provider" }));
    await waitFor(() => {
      expect(useModelStore.getState().byEngine[ORBYN_HARNESS_ENGINE_ID]?.models).toEqual([]);
      expect(useWorkspace.getState().engines.data?.find((e) => e.id === ORBYN_HARNESS_ENGINE_ID)?.auth).toBe("logged_out");
    });
  });

  it("returns focus to preset, Add API provider, or profile Edit triggers when HarnessSetupForm closes", async () => {
    const user = userEvent.setup();
    render(<StandaloneHarness />);

    // Empty state: opening a preset and cancelling via Cancel or Close X returns focus to that preset button.
    const presetGroup = await screen.findByRole("group", { name: "Quick-connect API provider presets" });
    const ollamaPreset = within(presetGroup).getByRole("button", { name: /^Ollama\b/i });
    await user.click(ollamaPreset);
    const addForm = await screen.findByRole("form", { name: "Connect Ollama / Local" });
    await user.click(within(addForm).getByRole("button", { name: "Cancel" }));
    expect(ollamaPreset).toHaveFocus();

    await user.click(ollamaPreset);
    const addFormAgain = await screen.findByRole("form", { name: "Connect Ollama / Local" });
    await user.click(within(addFormAgain).getByRole("button", { name: "Close form" }));
    expect(ollamaPreset).toHaveFocus();

    // Saving the first profile unmounts the empty preset grid and focuses "Add API provider".
    await user.click(ollamaPreset);
    const saveForm = await screen.findByRole("form", { name: "Connect Ollama / Local" });
    await user.click(within(saveForm).getByRole("button", { name: "Save provider" }));
    const addBtn = await screen.findByRole("button", { name: "Add API provider" });
    expect(addBtn).toHaveFocus();

    // Non-empty state: opening Add API provider -> preset -> Cancel returns focus to "Add API provider".
    await user.click(addBtn);
    const drawerPresets = screen.getByRole("group", { name: "Quick-connect API provider presets" });
    await user.click(within(drawerPresets).getByRole("button", { name: /^Anthropic\b/i }));
    const drawerForm = await screen.findByRole("form", { name: "Connect Anthropic" });
    await user.click(within(drawerForm).getByRole("button", { name: "Cancel" }));
    expect(screen.getByRole("button", { name: "Add API provider" })).toHaveFocus();

    // Inline edit: Cancel, Close X, and Save changes return focus to the profile's Edit button.
    const card = screen.getByRole("article", { name: "API provider Ollama Local" });
    const editBtn = within(card).getByRole("button", { name: "Edit Ollama Local" });
    await user.click(editBtn);
    const editForm = await within(card).findByRole("form", { name: "Edit Ollama Local" });
    await user.click(within(editForm).getByRole("button", { name: "Cancel" }));
    expect(editBtn).toHaveFocus();

    await user.click(editBtn);
    const editFormX = await within(card).findByRole("form", { name: "Edit Ollama Local" });
    await user.click(within(editFormX).getByRole("button", { name: "Close form" }));
    expect(editBtn).toHaveFocus();

    await user.click(editBtn);
    const editFormSave = await within(card).findByRole("form", { name: "Edit Ollama Local" });
    await user.click(within(editFormSave).getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(within(card).queryByRole("form", { name: "Edit Ollama Local" })).toBeNull());
    expect(editBtn).toHaveFocus();

    // Clicking "Add API provider" while editing must not steal focus back to Edit.
    await user.click(editBtn);
    await within(card).findByRole("form", { name: "Edit Ollama Local" });
    const addTrigger = screen.getByRole("button", { name: "Add API provider" });
    await user.click(addTrigger);
    expect(addTrigger).toHaveFocus();
  });
});
