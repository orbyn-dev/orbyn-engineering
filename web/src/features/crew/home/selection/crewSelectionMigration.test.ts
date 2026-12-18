import { renderHook, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { EngineModels } from "../../../../api/types";
import type { BotSelectionView } from "../../../../generated/BotSelectionView";
import type { CrewRoleConfig } from "../crewProfileTypes";
import * as channel from "../crewChannelApi";
import {
  SELECTION_RECORD_VERSION,
  migrateLegacyRoleSelection,
  migrateLegacySelection,
} from "./crewSelectionMigration";
import { useLegacySelectionMigration } from "./useLegacySelectionMigration";

describe("versioned Crew selection record migration", () => {
  const catalogFor = (engine: string, values: Array<[string, string]>): EngineModels => ({
    favorites: [],
    engine,
    source: "engine",
    fallback: false,
    error: null,
    checked_at: "2026-12-08T00:00:00Z",
    models: [
      {
        id: "model-1",
        label: "Model One",
        description: null,
        is_default: true,
        custom: false,
        options: [
          {
            id: "effort",
            label: "Effort",
            values: values.map(([id, label]) => ({ id, label, default: false })),
          },
        ],
      },
    ],
  });
  const codex = catalogFor("codex", [
    ["low", "Low"],
    ["medium", "Medium"],
    ["high", "High"],
    ["xhigh", "Extra High"],
    ["max", "Max"],
  ]);
  const deepseek = catalogFor("deepseek", [
    ["off", "Off"],
    ["low", "Low"],
    ["medium", "Medium"],
    ["high", "High"],
    ["max", "Max"],
  ]);

  it("migrates a legacy label only on a unique exact-model match and keeps the opaque id", () => {
    const record = migrateLegacySelection("Codex", "model-1", "Extra high", codex);
    expect(record.version).toBe(SELECTION_RECORD_VERSION);
    expect(record.provider).toBe("codex");
    expect(record.model).toBe("model-1");
    expect(record.effort).toEqual({ id: "xhigh", label: "Extra High" });
    expect(record.legacy_original).toBeUndefined();
    expect(record.identity?.model).toBe("model-1");
    // The value keeps the opaque id the model advertised, even when it is not xhigh.
    const alias = catalogFor("codex", [
      ["extra_high", "Extra high"],
      ["max", "Max"],
    ]);
    expect(migrateLegacySelection("codex", "model-1", "Extra high", alias).effort).toEqual({
      id: "extra_high",
      label: "Extra high",
    });
  });

  it("retains ambiguous or unmatched originals instead of remapping them", () => {
    // DeepSeek has max but no xhigh: Extra high must not become max.
    const extra = migrateLegacySelection("DeepSeek", "model-1", "Extra high", deepseek);
    expect(extra.effort).toBeUndefined();
    expect(extra.legacy_original).toBe("Extra high");
    // Unknown model, wrong provider and the default sentinel are not exact-model matches.
    expect(migrateLegacySelection("Codex", "missing", "High", codex).legacy_original).toBe("High");
    expect(migrateLegacySelection("Claude SDK", "model-1", "Low", codex).legacy_original).toBe("Low");
    expect(migrateLegacySelection("Codex", "default", "High", codex).legacy_original).toBe("High");
    // Two matching advertised values are ambiguous.
    const both = catalogFor("codex", [
      ["xhigh", "Extra High"],
      ["extra_high", "Extra high"],
    ]);
    const ambiguous = migrateLegacySelection("codex", "model-1", "Extra high", both);
    expect(ambiguous.effort).toBeUndefined();
    expect(ambiguous.legacy_original).toBe("Extra high");
  });

  it("maps Default to no explicit effort and never invents Off or Minimal", () => {
    const record = migrateLegacySelection("Codex", "default", "Default", null);
    expect(record.effort).toBeUndefined();
    expect(record.legacy_original).toBeUndefined();
    expect(record.provider).toBe("Codex");
    const pi = catalogFor("pi", [
      ["off", "Off"],
      ["minimal", "Minimal"],
      ["low", "Low"],
    ]);
    expect(migrateLegacySelection("Pi", "model-1", "Default", pi).effort).toBeUndefined();
    const medium = migrateLegacySelection("Pi", "model-1", "Medium", pi);
    expect(medium.effort).toBeUndefined();
    expect(medium.legacy_original).toBe("Medium");
  });
});
describe("safe legacy role migration", () => {
  const catalogFor = (engine: string, values: Array<[string, string]>): EngineModels => ({
    favorites: [],
    engine,
    source: "engine",
    fallback: false,
    error: null,
    checked_at: "2026-12-08T00:00:00Z",
    models: [
      {
        id: "model-1",
        label: "Model One",
        description: null,
        is_default: true,
        custom: false,
        options: [
          {
            id: "effort",
            label: "Effort",
            values: values.map(([id, label]) => ({ id, label, default: false })),
          },
        ],
      },
    ],
  });
  const role = (overrides: Partial<CrewRoleConfig> = {}): CrewRoleConfig => ({
    id: "build",
    role: "build",
    faceStyle: "mochi",
    name: "Builder",
    responsibility: "",
    provider: "Codex",
    model: "model-1",
    effort: "Extra high",
    isolatedWorktree: true,
    enabled: true,
    ...overrides,
  });
  const codex = catalogFor("codex", [
    ["low", "Low"],
    ["medium", "Medium"],
    ["high", "High"],
    ["xhigh", "Extra High"],
  ]);

  it("persists only an exact provider/model match with a unique effort id", () => {
    const record = migrateLegacyRoleSelection(role(), codex);
    expect(record).not.toBeNull();
    expect(record).toMatchObject({
      version: SELECTION_RECORD_VERSION,
      provider: "codex",
      model: "model-1",
      effort: { id: "xhigh", label: "Extra High" },
    });
    // Identity is server-owned and carries a bigint; the wire record must omit it.
    expect(record?.identity).toBeUndefined();
    expect(record?.legacy_original).toBeUndefined();
  });

  it("migrates Default to no explicit effort for the default model sentinel", () => {
    const record = migrateLegacyRoleSelection(
      role({ model: "default", effort: "Default" }),
      codex,
    );
    expect(record).toMatchObject({ provider: "codex", model: "default" });
    expect(record?.effort).toBeUndefined();
    expect(record?.legacy_original).toBeUndefined();
  });

  it("refuses unmatched, ambiguous, unknown-model, wrong-provider and non-authoritative catalogs", () => {
    expect(migrateLegacyRoleSelection(role({ model: "missing" }), codex)).toBeNull();
    expect(migrateLegacyRoleSelection(role({ provider: "Claude SDK" }), codex)).toBeNull();
    expect(
      migrateLegacyRoleSelection(role({ model: "default", effort: "High" }), codex),
    ).toBeNull();
    const both = catalogFor("codex", [
      ["xhigh", "Extra High"],
      ["extra_high", "Extra high"],
    ]);
    expect(migrateLegacyRoleSelection(role(), both)).toBeNull();
    expect(
      migrateLegacyRoleSelection(role(), { ...codex, fallback: true }),
    ).toBeNull();
    expect(
      migrateLegacyRoleSelection(role(), { ...codex, error: "unavailable" }),
    ).toBeNull();
    expect(
      migrateLegacyRoleSelection(role(), { ...codex, source: "stand_in" }),
    ).toBeNull();
    expect(migrateLegacyRoleSelection(role(), null)).toBeNull();
    // A custom model absent from the catalog is not an exact-model match even for Default.
    expect(
      migrateLegacyRoleSelection(
        role({ model: "custom-x", effort: "Default" }),
        codex,
      ),
    ).toBeNull();
  });

  it("migrates DeepSeek's engine-wide effort offer and leaves Extra high unmatched", () => {
    const deepseek: EngineModels = {
      favorites: [],
      engine: "deepseek",
      source: "engine",
      fallback: false,
      error: null,
      checked_at: "2026-12-16T00:00:00Z",
      models: [
        {
          id: "deepseek-reasoner",
          label: "DeepSeek Reasoner",
          description: null,
          is_default: true,
          custom: false,
          options: [],
        },
      ],
      options: [
        {
          id: "effort",
          label: "Reasoning effort",
          values: [
            { id: "off", label: "Off", default: false },
            { id: "low", label: "Low", default: false },
            { id: "medium", label: "Medium", default: true },
            { id: "high", label: "High", default: false },
            { id: "max", label: "Max", default: false },
          ],
        },
      ],
    };
    const deepseekRole = role({
      provider: "DeepSeek",
      model: "deepseek-reasoner",
      effort: "High",
    });
    const record = migrateLegacyRoleSelection(deepseekRole, deepseek);
    expect(record).toMatchObject({
      version: SELECTION_RECORD_VERSION,
      provider: "deepseek",
      model: "deepseek-reasoner",
      effort: { id: "high", label: "High" },
    });
    expect(record?.legacy_original).toBeUndefined();
    expect(
      migrateLegacyRoleSelection({ ...deepseekRole, effort: "Extra high" }, deepseek),
    ).toBeNull();
  });

  it("waits until enabled and writes a migrated role once per catalog", async () => {
    const legacy: BotSelectionView = {
      record: null,
      resolved: {
        provider: "codex",
        model: "model-1",
        effort: "xhigh",
        options: {},
        ambiguous: false,
        from_record: false,
      },
    };
    const put = vi.spyOn(channel, "putBotSelection").mockImplementation(
      async (_project, _botId, selection) => ({
        record: selection,
        resolved: {
          provider: selection.provider,
          model: selection.model,
          effort: selection.effort?.id,
          options: selection.options ?? {},
          ambiguous: false,
          from_record: true,
        },
      }),
    );
    const update = vi.fn();
    const { rerender } = renderHook(
      ({ enabled }) =>
        useLegacySelectionMigration(
          "p-app",
          [role()],
          { codex },
          { build: legacy },
          update,
          () => true,
          enabled,
        ),
      { initialProps: { enabled: false } },
    );
    await Promise.resolve();
    expect(put).not.toHaveBeenCalled();
    rerender({ enabled: true });
    await waitFor(() => expect(put).toHaveBeenCalledOnce());
    expect(update).toHaveBeenCalledOnce();
    rerender({ enabled: true });
    await Promise.resolve();
    expect(put).toHaveBeenCalledOnce();
  });
});
