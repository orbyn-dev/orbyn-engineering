import { act, renderHook } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import * as api from "../../../api/endpoints/harness";
import { useHarnessDiscovery } from "./useHarnessDiscovery";

afterEach(() => { vi.restoreAllMocks(); });

const id = "shared-model";
const route: api.DiscoverHarnessModelsPayload = {
  endpoint_url: "https://example.com", auth_mode: "bearer_key", protocol: "open_ai_chat_completions",
  url_mode: "base_url", explicit_local_trust: false, profile_id: "a",
};
const profileB = { ...route, profile_id: "b" };
const bFacts = { id, context_window: 8192, max_output_tokens: 512, input_modalities: ["text"], effort_levels: ["low"] };
const bListing: api.DiscoverHarnessModelsResult = {
  discovered_models: [id, "optional"],
  model_details: [bFacts, { id: "optional", supports_tools: true }],
  models_probe_url: "https://example.com/models", error: null,
};

function deferredDiscovery() {
  let finish!: (value: api.DiscoverHarnessModelsResult) => void;
  const promise = new Promise<api.DiscoverHarnessModelsResult>((resolve) => { finish = resolve; });
  return { promise, finish };
}

function startBoth() {
  // Simulate a transport that can still deliver a response after the caller cancels.
  const a = deferredDiscovery();
  const b = deferredDiscovery();
  const discover = vi.spyOn(api, "discoverHarnessModels").mockReturnValueOnce(a.promise).mockReturnValueOnce(b.promise);
  const enabled = [id];
  const hook = renderHook(({ endpoint, selected }) => useHarnessDiscovery(endpoint, id, selected),
    { initialProps: { endpoint: route, selected: enabled } });
  act(() => { void hook.result.current.checklist.onFetchModels(); });
  hook.rerender({ endpoint: profileB, selected: enabled });
  act(() => { void hook.result.current.checklist.onFetchModels(); });
  expect(discover.mock.calls.map(([payload]) => payload.profile_id)).toEqual(["a", "b"]);
  expect(discover.mock.calls[0]?.[1]?.aborted).toBe(true);
  expect(discover.mock.calls[1]?.[1]?.aborted).toBe(false);
  return { a, b, hook, enabled };
}

it("keeps the second profile's selected models and limits when the same ID returns late from the first", async () => {
  const { a, b, hook, enabled } = startBoth();
  await act(async () => { b.finish(bListing); });
  expect(hook.result.current.settingsFor(enabled)).toEqual({ [id]: { detected: bFacts } });
  const selected = [...enabled, "optional"];
  hook.rerender({ endpoint: profileB, selected });
  await act(async () => {
    a.finish({
      discovered_models: [id, "only-a"],
      model_details: [{ id, context_window: 65536, max_output_tokens: 4096, input_modalities: ["text", "image"], effort_levels: ["high"] }],
      models_probe_url: null, error: null,
    });
  });
  expect(hook.result.current.checklist).toMatchObject({
    discoveredModels: [id, "optional"], discoverUrl: bListing.models_probe_url, discoverError: null, discovering: false,
  });
  expect(hook.result.current.settingsFor(selected)).toEqual({
    [id]: { detected: bFacts }, optional: { detected: { id: "optional", supports_tools: true } },
  });
});

it("keeps the second profile busy and error-free when the first reports a late failure", async () => {
  const { a, b, hook, enabled } = startBoth();
  await act(async () => { a.finish({ discovered_models: [], models_probe_url: null, error: "First profile failed" }); });
  expect(hook.result.current.checklist).toMatchObject({ discovering: true, discoverError: null, discoveredModels: [] });
  expect(hook.result.current.settingsFor(enabled)).toEqual({});
  await act(async () => { b.finish(bListing); });
  expect(hook.result.current.checklist).toMatchObject({ discovering: false, discoverError: null });
  expect(hook.result.current.settingsFor(enabled)).toEqual({ [id]: { detected: bFacts } });
});
