import { act, render, renderHook, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import * as api from "../../../api/endpoints/harness";
import { HarnessSetupForm } from "./HarnessSetupForm";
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

function setup() {
  const save = vi.fn(async (_spec: api.UpsertProfileSpec) => {});
  render(<HarnessSetupForm preset={HARNESS_PRESETS.find((p) => p.id === "ollama")} existingProfileIds={[]}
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
});

it("edits sparse model facts and saves preferred effort without granting tools", async () => {
  const { user, save } = setup();
  await user.click(screen.getByText("Model details"));
  await user.type(screen.getByLabelText("Display name"), "Local");
  await user.type(screen.getByLabelText("Input types"), "text, image");
  await user.type(screen.getByLabelText("Output types"), "text");
  await user.type(screen.getByLabelText("Effort levels"), "low, high");
  await user.click(screen.getByLabelText("Preferred effort"));
  await user.click(await screen.findByRole("option", { name: "high" }));
  await user.type(screen.getByLabelText("Context window"), "32000");
  await user.type(screen.getByLabelText("Max response"), "4096");
  await user.click(screen.getByRole("button", { name: "Save provider" }));
  const id = "qwen2.5-coder:14b";
  expect(save.mock.calls[0]?.[0].model_settings).toEqual({
    [id]: {
      overrides: {
        id, name: "Local", input_modalities: ["text", "image"], output_modalities: ["text"],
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
  await user.type(screen.getByLabelText("Context window"), "9000");
  const submit = screen.getByRole("button", { name: "Save provider" });
  await user.click(submit);
  expect(save).not.toHaveBeenCalled();
  expect(screen.getByRole("alert")).toHaveTextContent("8192");
  await user.clear(screen.getByLabelText("Context window"));
  await user.type(screen.getByLabelText("Input types"), "image");
  await user.click(submit);
  expect(save).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button", { name: "Reset to detected" }));
  await user.click(submit);
  expect(save.mock.calls[0]?.[0].model_settings).toEqual({ [id]: { detected } });
});
