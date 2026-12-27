import { beforeEach, describe, expect, it } from "vitest";
import type { EngineModels, ModelInfo } from "../../api/types";
import type { MockApi } from "../../../mock/api";
import { installMockFetch } from "../../test-support";
import { holdFetch, wire } from "../../wire.test-support";
import { useModelStore, arrangeModels, effortOption, effortSelectedValue, effortValue, migrateLegacyModelPrefs, resolveModel, searchRows, shortModelName } from "./modelStore";
import { PREFS_KEY } from "./ui/defaults";
import { LEGACY_MODEL_PREFS_KEY, pendingLegacyModelPrefs, savedPrefs } from "./ui/savedPrefs";

const model = (id: string, over: Partial<ModelInfo> = {}): ModelInfo => ({
  id,
  label: id,
  description: null,
  is_default: false,
  custom: false,
  options: [],
  ...over,
});

const effort = {
  id: "effort",
  label: "Reasoning",
  values: [
    { id: "low", label: "Low", default: false },
    { id: "medium", label: "Medium", default: true },
  ],
};

describe("model lists", () => {
  it("drops hidden models and honours the saved order", () => {
    const list = [model("a"), model("b"), model("c")];
    const arranged = arrangeModels("e", list, ["e:b"], ["e:c", "e:a"]);
    expect(arranged.map((entry) => entry.id)).toEqual(["c", "a"]);
  });

  it("falls back to the engine's default model and effort", () => {
    const listed = { favorites: [], engine: "e", source: "engine", error: null, fallback: false, checked_at: "", models: [model("a"), model("b", { is_default: true, options: [effort] })] };
    const picked = resolveModel(listed, null);
    expect(picked?.id).toBe("b");
    expect(effortValue(picked, null)?.id).toBe("medium");
    expect(effortValue(picked, "low")?.label).toBe("Low");
    expect(effortValue(model("x"), "low")).toBeNull();
  });

  it("never borrows default or catalog effort for a saved ID missing from the list", () => {
    const listed = { favorites: [], engine: "e", source: "engine", error: null, fallback: false, checked_at: "",
      models: [model("sonnet", { is_default: true, options: [effort] })], options: [effort] };
    const saved = resolveModel(listed, "claude-opus-5-5");
    expect(saved).toBeNull();
    expect(effortSelectedValue(saved, "low")).toBeNull();
    expect(resolveModel(listed, null)?.id).toBe("sonnet");
  });

  it("resolves listed catalog aliases such as opus-5-5 with their Effort option while returning null for unlisted custom IDs", () => {
    const listed: EngineModels = {
      favorites: [],
      engine: "claude",
      source: "engine",
      error: null,
      fallback: false,
      checked_at: "",
      models: [
        model("sonnet", { label: "Claude Sonnet", is_default: true, options: [effort] }),
        model("opus", { label: "Claude Opus", options: [effort] }),
      ],
      options: [],
      agents: [],
      output_styles: [],
    };
    const alias = resolveModel(listed, "opus-5-5");
    expect(alias?.id).toBe("opus");
    expect(alias?.label).toBe("Claude Opus");
    expect(effortOption(alias)?.values.map((v) => v.id)).toEqual(["low", "medium"]);
    expect(effortSelectedValue(alias, "low")?.label).toBe("Low");

    const prefixedAlias = resolveModel(listed, "claude-opus-5-5");
    expect(prefixedAlias?.id).toBe("opus");
    expect(effortOption(prefixedAlias)).not.toBeNull();

    const custom = resolveModel(listed, "custom-unlisted-model-9");
    expect(custom).toBeNull();
    expect(effortSelectedValue(custom, "low")).toBeNull();
  });

  it("reads config:reasoning_effort as the effort option and prefers effort when both exist", () => {
    const reasoningEffort = {
      id: "config:reasoning_effort",
      label: "Reasoning",
      values: [
        { id: "low", label: "Low", default: false },
        { id: "medium", label: "Medium", default: true },
        { id: "high", label: "High", default: false },
        { id: "max", label: "Max", default: false },
      ],
    };
    const deepseek = model("deepseek-reasoner", { is_default: true, options: [reasoningEffort] });
    expect(effortOption(deepseek)?.id).toBe("config:reasoning_effort");
    expect(effortValue(deepseek, null)?.id).toBe("medium");
    expect(effortValue(deepseek, "max")?.label).toBe("Max");

    const both = model("both", { options: [reasoningEffort, effort] });
    expect(effortOption(both)?.id).toBe("effort");

    // effortSelectedValue reads from effort when option.id === "effort" and from extras[option.id] otherwise.
    expect(effortSelectedValue(deepseek, "low", { "config:reasoning_effort": "high" })?.id).toBe("high");
    expect(effortSelectedValue(deepseek, "low", {})?.id).toBe("medium");
    expect(effortSelectedValue(both, null, { "config:reasoning_effort": "low" })?.id).toBe("low");
    expect(effortSelectedValue(both, "low", { "config:reasoning_effort": "high" })?.id).toBe("low");
    expect(effortSelectedValue(model("none"), "low", { "config:reasoning_effort": "high" })).toBeNull();
  });

  it("matches every word and shortens vendor prefixes", () => {
    const rows = [
      { engine: "codex", model: model("gpt-6-luna", { label: "GPT-6-Luna" }) },
      { engine: "claude", model: model("opus", { label: "Claude Opus" }) },
    ];
    expect(searchRows(rows, "6 luna").map((row) => row.engine)).toEqual(["codex"]);
    expect(shortModelName("GPT-6-Luna")).toBe("6-Luna");
    expect(shortModelName("Claude Opus 5.5")).toBe("Opus 5.5");
  });
});

describe("the lists the service answers", () => {
  let mock: MockApi;
  /** A listing as a read that already landed left it. */
  const listed = (label: string, engine = "e"): EngineModels => ({
    favorites: [],
    engine, source: "engine", error: null, fallback: false, checked_at: "", models: [model(label)],
  });
  /** The model-list reads the page sent for one engine, in order. */
  const reads = (engine: string) => wire().filter((call) => call.path.startsWith(`/api/engines/${engine}/models`)).map((call) => call.path);

  beforeEach(() => {
    mock = installMockFetch();
    useModelStore.setState({ byEngine: {}, loading: {}, errors: {} });
  });

  it("reads a list once per engine, loading until it arrives", async () => {
    const engine = "load-once";
    mock.setEngineModels(engine, [model("only")]);
    const slow = holdFetch("GET", `/api/engines/${engine}/models`);
    const first = useModelStore.getState().load(engine);
    expect(useModelStore.getState().loading[engine]).toBe(true);
    await Promise.resolve();
    await Promise.resolve();
    expect(reads(engine)).toEqual([`/api/engines/${engine}/models`]);

    slow.release();
    await first;
    expect(useModelStore.getState().loading[engine]).toBe(false);
    expect(useModelStore.getState().byEngine[engine]?.models.map((one) => one.id)).toEqual(["only"]);

    // The second open of the same engine shows the list it already holds and does not read again.
    await useModelStore.getState().load(engine);
    expect(reads(engine)).toHaveLength(1);
  });

  it("keeps a failed read's error and reads again on the next open", async () => {
    const engine = "failed-read";
    mock.fail(`/api/engines/${engine}/models`, 1, 502, "engine_unreachable", "The engine did not answer.");
    await useModelStore.getState().load(engine);
    expect(useModelStore.getState().errors[engine]).toBe("The engine did not answer.");
    expect(useModelStore.getState().loading[engine]).toBe(false);
    expect(useModelStore.getState().byEngine[engine]).toBeUndefined();

    await useModelStore.getState().load(engine);
    expect(useModelStore.getState().errors[engine]).toBeNull();
    expect(useModelStore.getState().byEngine[engine]?.models.length).toBeGreaterThan(0);
    expect(reads(engine)).toHaveLength(2);
  });

  it("asks for a fresh list on reload and shows what the service answers", async () => {
    const engine = "reload-forced";
    mock.setEngineModels(engine, [model("first")]);
    await useModelStore.getState().load(engine);
    mock.setEngineModels(engine, [model("second")]);

    await useModelStore.getState().reload(engine);

    expect(useModelStore.getState().byEngine[engine]?.models.map((one) => one.id)).toEqual(["second"]);
    expect(reads(engine)).toEqual([
      `/api/engines/${engine}/models`,
      `/api/engines/${engine}/models?refresh=true`,
    ]);
  });

  it("waits for a forced reload instead of making it lose its turn, so loading returns to false", async () => {
    const engine = "forced-wait";
    mock.setEngineModels(engine, [model("forced")]);
    useModelStore.setState({ byEngine: { [engine]: listed("before", engine) }, loading: {}, errors: {} });
    const slow = holdFetch("GET", `/api/engines/${engine}/models?refresh=true`);

    const forced = useModelStore.getState().reload(engine);
    expect(useModelStore.getState().loading[engine]).toBe(true);
    // A quiet read while the person's read runs would cut it short, so it does not start one.
    await useModelStore.getState().revalidate(engine);
    expect(reads(engine)).toEqual([`/api/engines/${engine}/models?refresh=true`]);

    slow.release();
    await forced;
    expect(useModelStore.getState().loading[engine]).toBe(false);
    expect(useModelStore.getState().byEngine[engine]?.models.map((one) => one.id)).toEqual(["forced"]);
  });

  it("drops an answer that a load made old while it was in flight", async () => {
    const engine = "old-answer";
    mock.setEngineModels(engine, [model("before")]);
    await useModelStore.getState().load(engine);
    const quiet = holdFetch("GET", `/api/engines/${engine}/models`);

    const revalidating = useModelStore.getState().revalidate(engine);
    await Promise.resolve();
    await Promise.resolve();
    mock.setEngineModels(engine, [model("forced")]);
    await useModelStore.getState().reload(engine);
    quiet.release();
    await revalidating;

    expect(useModelStore.getState().byEngine[engine]?.models.map((one) => one.id)).toEqual(["forced"]);
  });

  it("revalidates the lists on screen and shows the service's new models", async () => {
    const one = "revalidate-one";
    mock.setEngineModels(one, [model("before-one")]);
    await useModelStore.getState().load(one);
    mock.setEngineModels(one, [model("after-one")]);

    await useModelStore.getState().revalidate();

    expect(useModelStore.getState().byEngine[one]?.models.map((entry) => entry.id)).toEqual(["after-one"]);
    // The open read and the quiet read can use the same path; both were sent.
    expect(reads(one)).toHaveLength(2);
  });

  it("leaves a list alone when the service fails the quiet read, and reads nothing with no list on screen", async () => {
    const engine = "revalidate-failed";
    useModelStore.setState({ byEngine: { [engine]: listed("keep", engine) }, loading: {}, errors: {} });
    mock.fail(`/api/engines/${engine}/models`, 1, 500, "internal", "The service failed.");

    await useModelStore.getState().revalidate(engine);
    expect(useModelStore.getState().byEngine[engine]?.models.map((one) => one.id)).toEqual(["keep"]);
    expect(useModelStore.getState().errors[engine]).toBeUndefined();

    await useModelStore.getState().revalidate("never-loaded");
    expect(reads("never-loaded")).toEqual([]);
  });

  it("merges catalog-level EngineModels.options into resolveModel while keeping per-model overrides", () => {
    const catalogOption = {
      id: "config:reasoning_effort",
      label: "Reasoning Effort",
      values: [
        { id: "medium", label: "Medium", default: true },
        { id: "high", label: "High", default: false },
      ],
    };
    const perModelOverride = {
      id: "config:reasoning_effort",
      label: "Reasoning Effort",
      values: [
        { id: "low", label: "Low", default: true },
        { id: "max", label: "Max", default: false },
      ],
    };
    const catalog: EngineModels = {
      favorites: [],
      engine: "deepseek",
      source: "live",
      models: [
        model("deepseek-reasoner", { is_default: true, options: [] }),
        model("deepseek-chat", { options: [perModelOverride] }),
      ],
      options: [catalogOption],
      error: null,
      checked_at: "2026-10-31T09:00:00Z",
    };

    const inherited = resolveModel(catalog, "deepseek-reasoner");
    expect(effortOption(inherited)?.id).toBe("config:reasoning_effort");
    expect(effortSelectedValue(inherited, null, { "config:reasoning_effort": "high" })?.id).toBe("high");

    const overridden = resolveModel(catalog, "deepseek-chat");
    expect(effortOption(overridden)?.values.map((v) => v.id)).toEqual(["low", "max"]);
  });
});

describe("legacy model visibility migration", () => {
  const stored = (mock: MockApi) => {
    const read = mock.handle("POST", "/api/settings/preferences/query", { scope: {}, keys: ["hidden_models", "model_order"] }).body as { rows: { key: string; value: unknown }[] };
    return Object.fromEntries(read.rows.map((row) => [row.key, row.value]));
  };
  const seedLegacy = (modelHidden: unknown, modelOrder?: unknown) => {
    localStorage.setItem(PREFS_KEY, JSON.stringify({ modelHidden, ...(modelOrder === undefined ? {} : { modelOrder }) }));
    savedPrefs();
  };

  beforeEach(() => { localStorage.clear(); });

  it("moves legacy browser-local hidden and ordered models into service preferences once", async () => {
    seedLegacy(["codex:old", "codex:old"], ["codex:old"]);
    expect(pendingLegacyModelPrefs()).toEqual({ hidden: ["codex:old"], order: ["codex:old"] });
    expect(localStorage.getItem(PREFS_KEY)).not.toContain("modelHidden");
    const mock = installMockFetch();
    mock.handle("PUT", "/api/preferences", { values: { hidden_models: ["codex:existing"], model_order: [] } });
    await migrateLegacyModelPrefs();
    expect(stored(mock)).toEqual({ hidden_models: ["codex:existing", "codex:old"], model_order: ["codex:old"] });
    expect(pendingLegacyModelPrefs()).toBeNull();
    expect(localStorage.getItem(LEGACY_MODEL_PREFS_KEY)).toBeNull();
  });

  it("keeps a service order that is already set and clears the legacy copy", async () => {
    seedLegacy([], ["codex:old-order"]);
    const mock = installMockFetch();
    mock.handle("PUT", "/api/preferences", { values: { hidden_models: [], model_order: ["codex:kept"] } });
    await migrateLegacyModelPrefs();
    expect(stored(mock)).toEqual({ hidden_models: [], model_order: ["codex:kept"] });
    expect(pendingLegacyModelPrefs()).toBeNull();
  });

  it("keeps legacy values when the service refuses the write so a later load can retry", async () => {
    seedLegacy(["codex:old"]);
    const mock = installMockFetch();
    mock.fail("/api/settings/preferences", 1, 500, "internal", "The service is unavailable.", "PUT");
    await expect(migrateLegacyModelPrefs()).rejects.toThrow();
    expect(pendingLegacyModelPrefs()).toEqual({ hidden: ["codex:old"], order: [] });
    await migrateLegacyModelPrefs();
    expect(pendingLegacyModelPrefs()).toBeNull();
    expect(stored(mock).hidden_models).toEqual(["codex:old"]);
  });
});
