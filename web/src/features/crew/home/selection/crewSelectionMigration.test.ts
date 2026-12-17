import { describe, expect, it } from "vitest";
import type { EngineModels } from "../../../../api/types";
import { SELECTION_RECORD_VERSION, migrateLegacySelection } from "./crewSelectionMigration";

describe("versioned Crew selection record migration", () => {
  const catalogFor = (engine: string, values: Array<[string, string]>): EngineModels => ({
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
