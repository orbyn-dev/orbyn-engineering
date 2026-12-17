import { describe, expect, it } from "vitest";
import type { CrewBotConfig } from "../../src/generated/CrewBotConfig.ts";
import type { SelectionRecord } from "../../src/generated/SelectionRecord.ts";
import { engineModels } from "../fixtures/usage.ts";
import { isDefaultModel, mirroredLegacyFields, mockSelectionError, resolveMockSelection } from "./selection.ts";

const bot = (overrides: Partial<CrewBotConfig> = {}): CrewBotConfig => ({
  id: "chief",
  name: "Chief of Staff",
  role: "architect",
  face_shape: "diamond",
  face_color: "amber",
  provider: "claude",
  model: "default",
  effort: "medium",
  worktree_isolated: false,
  enabled: true,
  ...overrides,
});

const record = (overrides: Partial<SelectionRecord> = {}): SelectionRecord => ({
  version: 2,
  provider: "claude",
  model: "sonnet-4.6",
  effort: { id: "high", label: "High" },
  options: {},
  ...overrides,
});

describe("mock selection parity", () => {
  it("mirrors DeepSeek's engine-wide effort catalog for Crew pickers", () => {
    const deepseek = engineModels("deepseek") as {
      source: string;
      models: Array<{ options: unknown[] }>;
      options?: Array<{ id: string; values: Array<{ id: string }> }>;
    };
    expect(deepseek.source).toBe("engine");
    expect(deepseek.models.every((model) => model.options.length === 0)).toBe(true);
    expect(deepseek.options?.[0]?.id).toBe("effort");
    expect(deepseek.options?.[0]?.values.map((value) => value.id)).toEqual([
      "off",
      "low",
      "medium",
      "high",
      "max",
    ]);
  });

  it("refuses client-owned legacy_original, unknown providers, provider switches and unoffered effort", () => {
    expect(mockSelectionError(record({ legacy_original: "High" }), bot())?.status).toBe(400);
    expect(mockSelectionError(record({ provider: "not-a-provider" }), bot())?.status).toBe(422);
    const mismatch = mockSelectionError(record(), bot({ provider: "codex" }));
    expect(mismatch?.status).toBe(422);
    expect(JSON.stringify(mismatch?.body)).toContain("cannot switch providers");
    const effort = mockSelectionError(record({ effort: { id: "xhigh" } }), bot());
    expect(effort?.status).toBe(422);
    expect(JSON.stringify(effort?.body)).toContain("low, medium, high");
    expect(mockSelectionError(record(), bot())).toBeNull();
  });

  it("accepts a default model carrying the catalogue default model's offered effort", () => {
    expect(isDefaultModel("default")).toBe(true);
    expect(mockSelectionError(record({ model: "default", effort: { id: "high" } }), bot())).toBeNull();
  });

  it("mirrors legacy_original before effort and keeps the bot's provider label", () => {
    const mirrored = mirroredLegacyFields(
      bot({ provider: "Claude SDK" }),
      record({ provider: "claude", model: "sonnet-4.6", effort: { id: "low" }, legacy_original: "High" }),
    );
    expect(mirrored.provider).toBe("Claude SDK");
    expect(mirrored.model).toBe("sonnet-4.6");
    expect(mirrored.effort).toBe("high");
  });

  it("resolves legacy default-model effort through the default model and ignores a stale record", () => {
    const legacy = resolveMockSelection(bot(), undefined);
    expect(legacy.record).toBeNull();
    expect(legacy.resolved).toMatchObject({ provider: "claude", effort: "medium", ambiguous: false });

    const stale = resolveMockSelection(
      bot({ model: "sonnet-4.6", effort: "low" }),
      record({ model: "sonnet-4.6", effort: { id: "high" } }),
    );
    expect(stale.record).not.toBeNull();
    expect(stale.resolved).toMatchObject({ effort: "low", from_record: false });

    const agreed = resolveMockSelection(
      bot({ model: "sonnet-4.6", effort: "high" }),
      record({ model: "sonnet-4.6", effort: { id: "high" } }),
    );
    expect(agreed.resolved).toMatchObject({ effort: "high", from_record: true });
  });
});
