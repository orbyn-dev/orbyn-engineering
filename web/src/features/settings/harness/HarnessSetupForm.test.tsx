import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, renderHook, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import * as api from "../../../api/endpoints/harness";
import { ApiFailure } from "../../../api/client";
import { applyModelEdits } from "./HarnessModelDetails";
import { HarnessSetupForm } from "./HarnessSetupForm";
import { HarnessProfileCard } from "./HarnessProfileCard";
import { useHarnessDiscovery } from "./useHarnessDiscovery";
import { HARNESS_PRESETS } from "./harnessPresets";

afterEach(() => { vi.restoreAllMocks(); });

const facts = { id: "vendor/model:8b", input_modalities: ["text", "image"], effort_levels: ["high"] };
const result = {
  discovered_models: [facts.id, "disabled"],
  model_details: [facts, { id: "disabled" }],
  models_probe_url: null,
  error: null,
};

function setup(preset = "ollama") {
  const save = vi.fn(async (_spec: api.UpsertProfileSpec) => {});
  render(<HarnessSetupForm localStore preset={HARNESS_PRESETS.find((p) => p.id === preset)} existingProfileIds={[]}
    saving={false} offline={false} onSubmit={save} onCancel={vi.fn()} />);
  return { save, user: userEvent.setup() };
}

it("keeps manual IDs and saves facts only for enabled models after a refresh failure", async () => {
  vi.spyOn(api, "discoverHarnessModels").mockResolvedValueOnce(result).mockRejectedValueOnce(new Error("offline"));
  const { save, user } = setup();
  const manual = screen.getByLabelText("Additional model ID");
  await user.type(manual, "local:1{Enter}");
  expect(save).not.toHaveBeenCalled();
  await user.type(manual, facts.id);
  await user.click(screen.getByRole("button", { name: "Add model" }));
  const refresh = screen.getByRole("button", { name: "Fetch models" });
  await user.click(refresh);
  expect(screen.getByRole("checkbox", { name: "disabled" })).not.toBeChecked();
  await user.click(refresh);
  expect(await screen.findByRole("alert")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Save provider" }));
  expect(save.mock.calls[0]?.[0]).toMatchObject({
    allowed_models: ["qwen2.5-coder:14b", "local:1", facts.id],
  });
  expect(save.mock.calls[0]?.[0].model_settings).toEqual({ [facts.id]: { detected: facts } });
});

it.each(["Endpoint URL", "Default model ID"])("ignores late discovery after editing %s", async (field) => {
  let finish!: (value: typeof result) => void;
  const pending = new Promise<typeof result>((resolve) => { finish = resolve; });
  const discover = vi.spyOn(api, "discoverHarnessModels").mockReturnValue(pending);
  const { user } = setup();
  await user.click(screen.getByRole("button", { name: "Fetch models" }));
  await user.type(screen.getByLabelText(field), "/edited");
  expect(discover.mock.calls[0]?.[1]?.aborted).toBe(true);
  await act(async () => { finish(result); await pending; });
  expect(screen.queryByText("disabled")).toBeNull();
});

it("refreshes detected limits without erasing the user's preferences or carrying old facts to a new endpoint", async () => {
  vi.spyOn(api, "discoverHarnessModels").mockResolvedValue(result);
  const route: api.DiscoverHarnessModelsPayload = {
    endpoint_url: "https://example.com", auth_mode: "bearer_key", protocol: "open_ai_chat_completions",
    url_mode: "base_url", explicit_local_trust: false,
  };
  const enabled = [facts.id];
  const preferences = { overrides: { id: facts.id, max_output_tokens: 1500 }, preferred_effort: "high" };
  const saved = { [facts.id]: { ...preferences, detected: { id: facts.id, name: "Old" } } };
  const hook = renderHook((endpoint) => useHarnessDiscovery(endpoint, facts.id, enabled, saved), { initialProps: route });
  expect(hook.result.current.settingsFor(enabled)).toEqual(saved);
  await act(() => hook.result.current.checklist.onFetchModels());
  expect(hook.result.current.settingsFor(enabled)).toEqual({ [facts.id]: { ...preferences, detected: facts } });
  hook.rerender({ ...route, endpoint_url: "https://new.example.com" });
  expect(hook.result.current.settingsFor(enabled)[facts.id]?.detected).toBeUndefined();
  expect(hook.result.current.checklist.discoveredModels).toEqual([]);
  hook.rerender({ ...route, extra_headers: {} });
  expect(hook.result.current.settingsFor(enabled)[facts.id]?.detected).toEqual(facts);
});

it("edits sparse model facts and saves preferred effort without granting tools", async () => {
  const { user, save } = setup();
  await user.click(screen.getByText("Model details"));
  await user.type(screen.getByLabelText("Display name"), "Local");
  for (const group of ["Input types", "Output types"]) {
    const text = within(screen.getByRole("group", { name: group })).getByLabelText("Text");
    expect(text).toBeChecked();
    expect(text).toBeDisabled();
  }
  for (const [group, values] of [["Input types", ["image"]], ["Effort levels", ["low", "high"]]] as const) {
    const choices = within(screen.getByRole("group", { name: group }));
    for (const value of values) await user.click(choices.getByRole("checkbox", { name: new RegExp("^" + value + "$", "i") }));
  }
  await user.click(screen.getByLabelText("Preferred effort"));
  await user.click(await screen.findByRole("option", { name: "High" }));
  await user.type(screen.getByLabelText("Context window"), "32000");
  await user.type(screen.getByLabelText("Max response"), "4096");
  await user.click(screen.getByRole("button", { name: "Save provider" }));
  const id = "qwen2.5-coder:14b";
  expect(save.mock.calls[0]?.[0].model_settings).toEqual({
    [id]: {
      overrides: {
        id, name: "Local", input_modalities: ["text", "image"],
        context_window: 32000, max_output_tokens: 4096, effort_levels: ["low", "high"],
      },
      preferred_effort: "high",
    },
  });
});

it("blocks increases over detected limits and resets only the selected model", async () => {
  const id = "qwen2.5-coder:14b";
  const detected = { id, context_window: 8192, input_modalities: ["text"] };
  vi.spyOn(api, "discoverHarnessModels").mockResolvedValue({ ...result, discovered_models: [id], model_details: [detected] });
  const { user, save } = setup();
  await user.click(screen.getByRole("button", { name: "Fetch models" }));
  await user.click(screen.getByText("Model details"));
  await user.click(screen.getByText("Advanced"));
  await user.type(screen.getByLabelText("Max context window (tokens)"), "4096");
  expect(screen.getByText("Profile limits context to 4096 tokens.")).toBeVisible();
  await user.type(screen.getByLabelText("Context window"), "2048");
  expect(screen.queryByText(/Profile limits context/)).toBeNull();
  await user.clear(screen.getByLabelText("Context window"));
  await user.type(screen.getByLabelText("Context window"), "9000");
  const submit = screen.getByRole("button", { name: "Save provider" });
  await user.click(submit);
  expect(save).not.toHaveBeenCalled();
  expect(screen.getByRole("alert")).toHaveTextContent("8192");
  await user.clear(screen.getByLabelText("Context window"));
  expect(within(screen.getByRole("group", { name: "Input types" })).queryByLabelText("Image")).toBeNull();
  await user.click(screen.getByRole("button", { name: "Reset to detected" }));
  await user.click(submit);
  expect(save.mock.calls[0]?.[0].model_settings).toEqual({ [id]: { detected } });
});

it("opens details for the last keyboard addition without switching the default", async () => {
  const { user, save } = setup();
  await user.type(screen.getByLabelText("Additional model ID"), "vendor/model:8b{Enter}");
  await user.click(screen.getByText("Model details"));
  expect(screen.getByLabelText("Model to edit")).toHaveTextContent("vendor/model:8b");
  await user.type(screen.getByLabelText("Display name"), "Vendor");
  await user.click(screen.getByRole("button", { name: "Save provider" }));
  expect(save.mock.calls[0]?.[0]).toMatchObject({
    model_id: "qwen2.5-coder:14b",
    model_settings: { "vendor/model:8b": { overrides: { name: "Vendor" } } },
  });
});

it("limits direct DeepSeek preferences to supported choices and clears a deselected level", async () => {
  const id = "deepseek-flash";
  vi.spyOn(api, "discoverHarnessModels").mockResolvedValue({
    ...result, discovered_models: [id], model_details: [{ id, effort_levels: ["low", "turbo", "max"] }],
  });
  const { user } = setup("deepseek");
  await user.click(screen.getByRole("button", { name: "Fetch models" }));
  await user.click(screen.getByText("Model details"));
  const preferred = screen.getByLabelText("Preferred effort");
  await user.click(preferred);
  expect(screen.queryByRole("option", { name: /turbo/i })).toBeNull();
  expect(screen.getByRole("option", { name: "Off" })).toBeVisible();
  await user.click(screen.getByRole("option", { name: "Max" }));
  await user.click(screen.getByLabelText("Max"));
  expect(preferred).toHaveTextContent("Provider default");
});

it("discards discovered facts after replacing a key or invalidating the saved credential", async () => {
  vi.spyOn(api, "discoverHarnessModels").mockResolvedValue(result);
  const route: api.DiscoverHarnessModelsPayload = {
    endpoint_url: "https://example.com", auth_mode: "bearer_key", protocol: "open_ai_chat_completions",
    url_mode: "base_url", explicit_local_trust: false,
  };
  const enabled = [facts.id];
  const saved = { [facts.id]: { detected: facts } };
  const hook = renderHook(({ endpoint, revision }) => useHarnessDiscovery(endpoint, facts.id, enabled, saved, revision),
    { initialProps: { endpoint: route, revision: "1" } });
  hook.rerender({ endpoint: { ...route, api_key: "test" }, revision: "1" });
  await act(() => hook.result.current.checklist.onFetchModels());
  expect(hook.result.current.checklist.discoveredModels).toEqual(result.discovered_models);
  act(() => hook.result.current.invalidateCredential());
  hook.rerender({ endpoint: route, revision: "1" });
  expect(hook.result.current.settingsFor(enabled)[facts.id]?.detected).toBeUndefined();
  await act(() => hook.result.current.checklist.onFetchModels());
  hook.rerender({ endpoint: route, revision: "2" });
  expect(hook.result.current.checklist.discoveredModels).toEqual([]);
  expect(hook.result.current.settingsFor(enabled)[facts.id]?.detected).toBeUndefined();
});

it("refuses a default without text output", async () => {
  const id = "qwen2.5-coder:14b";
  vi.spyOn(api, "discoverHarnessModels").mockResolvedValue({
    ...result, discovered_models: [id], model_details: [{ id, output_modalities: ["image"] }],
  });
  const { user, save } = setup();
  await user.click(screen.getByRole("button", { name: "Fetch models" }));
  await user.click(screen.getByRole("button", { name: "Save provider" }));
  expect(save).not.toHaveBeenCalled();
  expect(screen.getByRole("alert")).toHaveTextContent("accepts and returns text");
});

it("offers Anthropic thinking modes only for supported routes, IDs and facts", async () => {
  const { user } = setup("anthropic");
  await user.click(screen.getByText("Model details"));
  const preferred = screen.getByLabelText("Preferred effort");
  const options = async () => {
    await user.click(preferred);
    const labels = within(screen.getByRole("listbox")).getAllByRole("option").map((option) => option.textContent);
    await user.keyboard("{Escape}");
    return labels;
  };
  expect(await options()).toEqual(["Provider default", "Off", "On", "Low", "Medium", "High", "Max"]);
  const id = "claude-opus-4-7";
  await user.type(screen.getByLabelText("Additional model ID"), id + "{Enter}");
  expect(await options()).toContain("Extra high");
  vi.spyOn(api, "discoverHarnessModels").mockResolvedValue({
    ...result, discovered_models: [id], model_details: [{ id, effort_levels: ["low", "turbo"], supports_adaptive_thinking: false }],
  });
  await user.click(screen.getByRole("button", { name: "Fetch models" }));
  expect(await options()).toEqual(["Provider default", "Off", "Low"]);
  const endpoint = screen.getByLabelText("Endpoint URL");
  await user.clear(endpoint);
  await user.type(endpoint, "https://api.anthropic.com.example.org");
  expect(await options()).toEqual(["Provider default"]);
  vi.mocked(api.discoverHarnessModels).mockResolvedValue({
    ...result, discovered_models: [id], model_details: [{ id, effort_levels: [], supports_manual_thinking: true }],
  });
  await user.click(screen.getByRole("button", { name: "Fetch models" }));
  expect(await options()).toEqual(["Provider default", "On"]);
});

it("shows only transport options while retaining provider metadata", async () => {
  const id = "qwen2.5-coder:14b";
  const detected = { id, input_modalities: ["text", "image", "file", "audio", "video", "custom"], output_modalities: ["text", "image"] };
  vi.spyOn(api, "discoverHarnessModels").mockResolvedValue({ ...result, discovered_models: [id], model_details: [detected] });
  const { user, save } = setup();
  await user.click(screen.getByRole("button", { name: "Fetch models" }));
  await user.click(screen.getByText("Model details"));
  const group = (name: string) => within(screen.getByRole("group", { name }));
  expect(group("Input types").getAllByRole("checkbox")).toHaveLength(2);
  expect(group("Input types").getByLabelText("Image")).toBeChecked();
  expect(group("Output types").getAllByRole("checkbox")).toHaveLength(1);
  expect(group("Output types").getByText(/Unavailable in Orbyn · image/)).toBeVisible();
  await user.click(group("Input types").getByLabelText("Image"));
  await user.click(screen.getByRole("button", { name: "Save provider" }));
  expect(save.mock.calls[0]?.[0].model_settings?.[id]).toMatchObject({
    detected, overrides: { input_modalities: ["text"] },
  });
});

it("enables image input only for direct Flash IDs unless a gateway declares it", async () => {
  const { user } = setup("deepseek");
  await user.click(screen.getByText("Model details"));
  const input = within(screen.getByRole("group", { name: "Input types" }));
  expect(input.getByLabelText("Image")).toBeChecked();
  for (const id of ["deepseek-v4-pro", "deepseek-v4-flash", "deepseek-v4-flash-vision-exp"]) {
    await user.type(screen.getByLabelText("Additional model ID"), id + "{Enter}");
    if (id === "deepseek-v4-pro") expect(input.queryByLabelText("Image")).toBeNull();
    else expect(input.getByLabelText("Image")).toBeChecked();
  }
  const endpoint = screen.getByLabelText("Endpoint URL");
  await user.clear(endpoint);
  await user.type(endpoint, "https://api.deepseek.com.example.org");
  expect(input.getByLabelText("Image")).not.toBeChecked();
});

it("sends an explicit reset for one manual model and preserves the sibling's reply limit", () => {
  const route: api.DiscoverHarnessModelsPayload = {
    endpoint_url: "https://example.com", auth_mode: "bearer_key", protocol: "open_ai_chat_completions",
    url_mode: "base_url", explicit_local_trust: false,
  };
  const a = { overrides: { id: "a", max_output_tokens: 512 } };
  const b = { overrides: { id: "b", max_output_tokens: 128 } };
  const result = applyModelEdits(["a", "b"], { a, b }, new Map([["b", {}]]), route);
  expect(result).toEqual({ a, b: {} });
});

it("uses Responses effort IDs only on the official DeepSeek endpoint", async () => {
  const { user, save } = setup("deepseek");
  await user.type(screen.getByLabelText("API key"), "test-key");
  await user.click(screen.getByText("Advanced"));
  await user.click(screen.getByLabelText("Protocol"));
  await user.click(screen.getByRole("option", { name: "OpenAI Responses" }));
  await user.click(screen.getByText("Model details"));
  expect(screen.getByLabelText("Model to edit")).toHaveTextContent("deepseek-flash");
  expect(screen.getByLabelText("Image")).toBeChecked();
  await user.click(screen.getByLabelText("Preferred effort"));
  expect(within(screen.getByRole("listbox")).getAllByRole("option").map((opt) => opt.textContent))
    .toEqual(["Provider default", "Off", "Low", "High", "Max"]);
  await user.click(screen.getByRole("option", { name: "Off" }));
  await user.click(screen.getByRole("button", { name: "Save provider" }));
  expect(save.mock.calls[0]?.[0]).toMatchObject({
    endpoint_url: "https://api.deepseek.com", protocol: "open_ai_responses",
    model_settings: { "deepseek-flash": { preferred_effort: "none" } },
  });
});

it("disables the custom header remove button when the form is offline", async () => {
  const user = userEvent.setup();
  const preset = HARNESS_PRESETS.find((p) => p.id === "ollama");
  const { rerender } = render(
    <HarnessSetupForm localStore preset={preset} existingProfileIds={[]} saving={false} offline={false} onSubmit={vi.fn()} onCancel={vi.fn()} />,
  );
  await user.click(screen.getByText("Advanced"));
  await user.click(screen.getByRole("button", { name: "Add header" }));
  expect(screen.getByRole("button", { name: "Remove header 1" })).toBeEnabled();

  rerender(
    <HarnessSetupForm localStore preset={preset} existingProfileIds={[]} saving={false} offline={true} onSubmit={vi.fn()} onCancel={vi.fn()} />,
  );
  expect(screen.getByRole("button", { name: "Add header" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Remove header 1" })).toBeDisabled();
});

it("labels Set default buttons with the model ID and moves focus to that row's checkbox after promotion", async () => {
  vi.spyOn(api, "discoverHarnessModels").mockResolvedValueOnce(result);
  const { user } = setup();
  await user.click(screen.getByRole("button", { name: "Fetch models" }));

  const promote = screen.getByRole("button", { name: `Set default model ${facts.id}` });
  expect(promote).toHaveTextContent("Set default");
  await user.click(promote);

  expect(screen.getByRole("checkbox", { name: facts.id })).toHaveFocus();
  expect(screen.getByRole("button", { name: "Set default model qwen2.5-coder:14b" })).toBeVisible();
});

const deepseekProfile: api.ManagedProviderProfile = {
    profile_id: "deepseek", name: "DeepSeek", protocol: "open_ai_chat_completions", url_mode: "base_url",
    endpoint_url: "https://api.deepseek.com", normalized_route: "https://api.deepseek.com/chat/completions",
    is_local_loopback: false, explicit_local_trust: false, auth_mode: "bearer_key", credential_ref: null,
    credential_revoked: false, has_credential: true, model_id: "deepseek-chat", allowed_models: ["deepseek-chat"],
    model_settings: {}, extra_headers: {},
    capabilities: { declared_tools: true, observed_tools: true, declared_streaming: true, observed_streaming: true, max_context_tokens: null, version: 1 },
    verification: "tools_verified", endpoint_capabilities: { streaming: "verified", tools: "verified", model_listing: "verified" },
    tools_permitted: true, revision: 1, probe_generation: "pg-1",
  };

it("blocks managed key writes without the storage capability", async () => {
  const save = vi.fn();
  const { rerender } = render(<HarnessSetupForm preset={HARNESS_PRESETS.find((p) => p.id === "deepseek")}
    existingProfileIds={[]} saving={false} offline={false} onSubmit={save} onCancel={vi.fn()} />);
  expect(screen.getByLabelText("API key")).toBeDisabled();
  expect(screen.getByRole("button", { name: "Save provider" })).toBeDisabled();
  expect(screen.queryByText(/auth.json/)).toBeNull();
  rerender(<HarnessSetupForm localStore preset={HARNESS_PRESETS.find((p) => p.id === "deepseek")}
    existingProfileIds={[]} saving={false} offline={false} onSubmit={save} onCancel={vi.fn()} />);
  await userEvent.type(screen.getByLabelText("API key"), "fixture");
  await userEvent.click(screen.getByRole("button", { name: "Save provider" }));
  expect(save).toHaveBeenCalledWith(expect.objectContaining({ expected_revision: 0 }));
});

it("only imports a legacy key after confirmation on the original route", async () => {
  const user = userEvent.setup();
  const replace = vi.fn().mockRejectedValue(new Error("private detail"));
  const initial = { ...deepseekProfile, credential_status: "legacy" as const, has_credential: false };
  render(<HarnessSetupForm localStore initial={initial} existingProfileIds={[]} saving={false} offline={false}
    onSubmit={vi.fn()} onReplaceSecret={replace} onCancel={vi.fn()} />);
  const key = screen.getByLabelText("API key");
  expect(key).toHaveFocus();
  expect(screen.getByText(/Saved as plain text/)).toBeVisible();
  const importer = () => screen.queryByRole("button", { name: "Import from Keychain for DeepSeek" });
  await user.type(key, "test-draft");
  expect(importer()).toBeNull();
  await user.clear(key);
  const endpoint = screen.getByLabelText("Endpoint URL");
  await user.type(endpoint, "x");
  expect(importer()).toBeNull();
  await user.keyboard("{Backspace}");
  await user.click(importer()!);
  expect(replace).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button", { name: "Import key" }));
  expect(replace).toHaveBeenCalledWith("deepseek", { action: "import_legacy", expected_revision: 1 });
  expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t import");
  expect(document.body.textContent).not.toContain("private detail");
});

it("surfaces distinct keychain_access_denied vs keychain_blocked recovery in Edit DeepSeek without echoing the API key", async () => {
  const secret = "sk-ds-test-ACL+secret/9876";
  const onReplaceSecret = vi.fn<(_profileId: string, _key: api.HarnessSecretUpdate) => Promise<void>>();
  const onSubmit = vi.fn<(_spec: api.UpsertProfileSpec) => Promise<void>>();
  const user = userEvent.setup();
  render(<HarnessSetupForm localStore initial={deepseekProfile} existingProfileIds={["deepseek"]} saving={false} offline={false} onSubmit={onSubmit} onReplaceSecret={onReplaceSecret} onCancel={vi.fn()} />);

  await user.click(screen.getByRole("button", { name: "Replace key" }));
  await user.type(screen.getByLabelText("API key"), secret);
  onReplaceSecret.mockRejectedValueOnce(new ApiFailure("keychain_access_denied", `denied ${secret}`, 409));
  await user.click(screen.getByRole("button", { name: "Save key" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("macOS refused this build access to the saved keychain item. Re-enter and save the key, or allow Orbyn in Keychain Access.");
  expect(screen.getByRole("alert").textContent).not.toContain(secret);

  onReplaceSecret.mockRejectedValueOnce(new ApiFailure("keychain_blocked", `locked ${encodeURIComponent(secret)}`, 409));
  await user.click(screen.getByRole("button", { name: "Save key" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("The OS keychain is locked or refused access. Unlock it, then try again.");
  expect(screen.getByRole("alert").textContent).not.toContain(encodeURIComponent(secret));

  onSubmit.mockRejectedValueOnce(new ApiFailure("keychain_failed", `Failed saving ${btoa(secret)}`, 503));
  await user.click(screen.getByRole("button", { name: "Save changes" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Failed saving [removed]");
  expect(screen.getByRole("alert").textContent).not.toContain(btoa(secret));
});

it("scrubs the typed API key and distinguishes keychain errors on Fetch models", async () => {
  const secret = "sk-fetch-ACL+secret/π";
  const b64NoPad = btoa(String.fromCharCode(...new TextEncoder().encode(secret))).replace(/=+$/, "");
  const discover = vi.spyOn(api, "discoverHarnessModels");
  const { user } = setup("deepseek");
  await user.type(screen.getByLabelText("API key"), secret);
  const fetchBtn = screen.getByRole("button", { name: "Fetch models" });

  discover.mockRejectedValueOnce(new ApiFailure("keychain_access_denied", `denied ${secret}`, 409));
  await user.click(fetchBtn);
  expect(await screen.findByRole("alert")).toHaveTextContent("macOS refused this build access to the saved keychain item.");
  expect(screen.getByRole("alert").textContent).not.toContain(secret);

  discover.mockRejectedValueOnce(new ApiFailure("keychain_blocked", `locked ${secret}`, 409));
  await user.click(fetchBtn);
  expect(await screen.findByRole("alert")).toHaveTextContent("The OS keychain is locked or refused access. Unlock it, then try again.");

  discover.mockResolvedValueOnce({ ...result, error: `Upstream rejected ${secret} and ${b64NoPad}` });
  await user.click(fetchBtn);
  expect(await screen.findByRole("alert")).toHaveTextContent("Upstream rejected [removed] and [removed]");
  expect(screen.getByRole("alert").textContent).not.toContain(b64NoPad);

  discover.mockRejectedValueOnce(new ApiFailure("unavailable", `Probe failed for ${encodeURIComponent(secret)}`, 503));
  await user.click(fetchBtn);
  expect(await screen.findByRole("alert")).toHaveTextContent("Probe failed for [removed]");
  expect(screen.getByRole("alert").textContent).not.toContain(encodeURIComponent(secret));
});

it.each([
  ["legacy", "Enter key", null], ["revoked", "Replace key", "Key revoked"], ["revoked", "Replace key", "Key rejected"], ["missing", "Add API key", null],
  ["unavailable", "Retry", null], ["damaged", "Retry", null], ["binding_mismatch", "Review destination", null],
] as const)("offers one recovery action for %s without probes", async (status, action, label) => {
  const retry = vi.fn();
  const start = vi.fn();
  const profile: api.ManagedProviderProfile = { ...deepseekProfile, credential_status: status, has_credential: false,
    credential_revoked: label === "Key revoked", verification: label ? "restricted" : "configured", legacy_key_possible: true };
  render(<HarnessProfileCard localStore profile={profile} existingProfileIds={[]} isEditing={false} isProbing={false}
    anyProbing={false} isBusy={false} saving={false} offline={false} onStartEdit={start} onRetry={retry}
    onCancelEdit={vi.fn()} onSaveEdit={vi.fn()} onReplaceSecret={vi.fn()} onProbe={vi.fn()} onStopProbe={vi.fn()}
    onInlineRevokeKey={vi.fn()} onRequestDelete={vi.fn()} />);
  await userEvent.click(screen.getByText("Details"));
  expect(screen.queryByText(/Test connection|Test text|Test coding tools|Not tested|Remove Keychain copy/)).toBeNull();
  if (label) expect(screen.getByText(label)).toBeVisible();
  if (status === "damaged") expect(screen.getByText(/Damaged auth.json/)).toBeVisible();
  if (status === "unavailable") expect(screen.getByText(/Can’t read auth.json/)).toBeVisible();
  await userEvent.click(screen.getByRole("button", { name: action + " for DeepSeek" }));
  expect(action === "Retry" ? retry : start).toHaveBeenCalledOnce();
});

it("requires separate confirmation to remove only a legacy copy", async () => {
  const update = vi.fn();
  const profile = { ...deepseekProfile, credential_status: "available" as const, legacy_key_possible: true,
    credential_ref: "harness:deepseek/API_KEY" };
  render(<HarnessProfileCard localStore profile={profile} existingProfileIds={[]} isEditing={false} isProbing={false}
    anyProbing={false} isBusy={false} saving={false} offline={false} onStartEdit={vi.fn()} onRetry={vi.fn()}
    onCancelEdit={vi.fn()} onSaveEdit={vi.fn()} onReplaceSecret={update} onProbe={vi.fn()} onStopProbe={vi.fn()}
    onInlineRevokeKey={vi.fn()} onRequestDelete={vi.fn()} />);
  await userEvent.click(screen.getByText("Details"));
  await userEvent.click(screen.getByRole("button", { name: "Remove Keychain copy for DeepSeek" }));
  expect(update).not.toHaveBeenCalled();
  await userEvent.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Remove Keychain copy" }));
  expect(update).toHaveBeenCalledWith("deepseek", { action: "remove_legacy", expected_revision: 1 });
});

it("uses container queries, minmax(0, 1fr), and non-breaking choice labels in harnessForm.css", () => {
  const css = readFileSync(join(import.meta.dirname, "harnessForm.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

  expect(css).toMatch(/\.oh-form\s*\{[^}]*container-type:\s*inline-size;/);
  expect(css).toMatch(/\.oh-form-grid\s*\{[^}]*grid-template-columns:\s*repeat\(2,\s*minmax\(0,\s*1fr\)\);/);
  expect(css).toMatch(/\.oh-field-label\s*\{[^}]*min-width:\s*0;[^}]*overflow-wrap:\s*break-word;/);
  expect(css).toMatch(/\.oh-field-hint\s*\{[^}]*min-width:\s*0;[^}]*overflow-wrap:\s*break-word;/);
  expect(css).toMatch(/\.oh-form\s+\.native-select-trigger[\s\S]*?\{[^}]*width:\s*100%;[^}]*min-width:\s*0;/);
  expect(css).toMatch(/\.oh-headers-head\s*\{[^}]*flex-wrap:\s*wrap;/);
  expect(css).toMatch(/\.oh-model-choices\s*\{[^}]*display:\s*flex;[^}]*flex-wrap:\s*wrap;/);
  expect(css).toMatch(/\.oh-model-choices span\s*\{[^}]*white-space:\s*nowrap;[^}]*overflow-wrap:\s*normal;[^}]*word-break:\s*normal;/);
  expect(css).not.toMatch(/\.oh-model-choices span\s*\{[^}]*overflow-wrap:\s*anywhere;/);

  expect(css).toMatch(/@container\s*\(max-width:\s*520px\)\s*\{[\s\S]*?\.oh-form-grid,\s*\.oh-header-row\s*\{\s*grid-template-columns:\s*minmax\(0,\s*1fr\);/);
  expect(css).toMatch(/@media\s*\(max-width:\s*640px\)\s*\{[\s\S]*?\.oh-form-grid,\s*\.oh-header-row\s*\{\s*grid-template-columns:\s*minmax\(0,\s*1fr\);/);
});

it("keeps Model details and Advanced fields, hints, and tab order intact across disclosure toggles", async () => {
  const { user } = setup("deepseek");
  expect(screen.getByLabelText("Default model ID")).toHaveValue("deepseek-flash");
  expect(screen.getByLabelText("Additional model ID")).toBeVisible();

  const modelToggle = screen.getByRole("button", { name: "Model details" });
  const advancedToggle = screen.getByRole("button", { name: "Advanced" });
  expect(modelToggle).toHaveAttribute("aria-expanded", "false");
  expect(advancedToggle).toHaveAttribute("aria-expanded", "false");

  await user.click(modelToggle);
  await user.click(advancedToggle);
  expect(modelToggle).toHaveAttribute("aria-expanded", "true");
  expect(advancedToggle).toHaveAttribute("aria-expanded", "true");

  // Toggle closed and reopen to verify controls stay accessible and non-inert.
  await user.click(modelToggle);
  await user.click(advancedToggle);
  expect(modelToggle).toHaveAttribute("aria-expanded", "false");
  expect(advancedToggle).toHaveAttribute("aria-expanded", "false");

  await user.click(modelToggle);
  await user.click(advancedToggle);
  expect(modelToggle).toHaveAttribute("aria-expanded", "true");
  expect(advancedToggle).toHaveAttribute("aria-expanded", "true");

  const modelToEdit = screen.getByLabelText("Model to edit");
  const displayName = screen.getByLabelText("Display name");
  expect(modelToEdit).toHaveTextContent("deepseek-flash");

  const inputGroup = within(screen.getByRole("group", { name: "Input types" }));
  expect(inputGroup.getByText("Inherited")).toBeVisible();
  expect(inputGroup.getByRole("checkbox", { name: "Text" })).toBeChecked();
  expect(inputGroup.getByRole("checkbox", { name: "Image" })).toBeChecked();

  const outputGroup = within(screen.getByRole("group", { name: "Output types" }));
  expect(outputGroup.getByText("Inherited")).toBeVisible();
  expect(outputGroup.getByRole("checkbox", { name: "Text" })).toBeChecked();

  modelToEdit.focus();
  expect(modelToEdit).toHaveFocus();
  await user.tab();
  expect(displayName).toHaveFocus();

  const protocol = screen.getByLabelText("Protocol");
  const urlMode = screen.getByLabelText("URL mode");
  const auth = screen.getByLabelText("Authentication");
  const maxCtx = screen.getByLabelText("Max context window (tokens)");

  protocol.focus();
  expect(protocol).toHaveFocus();
  await user.tab();
  expect(urlMode).toHaveFocus();
  await user.tab();
  expect(auth).toHaveFocus();
  await user.tab();
  expect(maxCtx).toHaveFocus();
});
