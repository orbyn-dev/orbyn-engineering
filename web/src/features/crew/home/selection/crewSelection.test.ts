import { describe, expect, it } from "vitest";
import type { BotSelectionView } from "../../../../generated/BotSelectionView";
import type { EngineModels } from "../../../../api/types";
import {
  buildSelectionRecord,
  crewEffortToId,
  effectiveEffortId,
  effortLabelForId,
  offeredEfforts,
  resolvedModelUnavailable,
  selectionNeedsChoice,
  selectionPreflightError,
} from "./crewSelection";
import type { CrewRoleConfig } from "../crewProfileTypes";

const role = (overrides: Partial<CrewRoleConfig> = {}): CrewRoleConfig => ({
  id: "chief",
  role: "chief",
  name: "Chief of Staff",
  responsibility: "",
  provider: "Claude SDK",
  model: "sonnet-4.6",
  effort: "Extra high",
  isolatedWorktree: false,
  enabled: true,
  faceStyle: "mochi",
  ...overrides,
});

const claudeModels = {
  favorites: [],
  engine: "claude",
  source: "engine",
  error: null,
  fallback: false,
  checked_at: "",
  models: [
    {
      id: "sonnet-4.6",
      label: "Sonnet 4.6",
      description: null,
      is_default: true,
      custom: false,
      input_modalities: ["text"],
      options: [
        {
          id: "effort",
          label: "Reasoning effort",
          values: [
            { id: "low", label: "Low", default: false, description: null },
            { id: "medium", label: "Medium", default: true, description: null },
            { id: "high", label: "High", default: false, description: null },
            { id: "max", label: "Max", default: false, description: null },
            { id: "ultracode", label: "Ultracode", default: false, description: null },
          ],
        },
      ],
    },
  ],
} as unknown as EngineModels;

const view = (resolved: Partial<BotSelectionView["resolved"]> = {}): BotSelectionView => ({
  record: null,
  resolved: {
    provider: "claude",
    model: "sonnet-4.6",
    options: {},
    ambiguous: false,
    from_record: false,
    ...resolved,
  },
});

const deepseekModels = {
  favorites: [],
  engine: "deepseek",
  source: "engine",
  error: null,
  fallback: false,
  checked_at: "",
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
} as unknown as EngineModels;

describe("crew selection helpers", () => {
  it("offers only the live model's effort ids and defers when the list is not authoritative", () => {
    const offered = offeredEfforts("Claude SDK", "sonnet-4.6", { claude: claudeModels });
    expect(offered?.map((choice) => choice.id)).toEqual(["low", "medium", "high", "max", "ultracode"]);
    expect(offeredEfforts("Claude SDK", "sonnet-4.6", {})).toBeUndefined();
    expect(offeredEfforts("Claude SDK", "sonnet-4.6", { claude: { ...claudeModels, source: "stand_in" } as EngineModels })).toBeUndefined();
    // A default model resolves to the live default model's offered efforts, matching the v2 rule.
    expect(offeredEfforts("Claude SDK", "default", { claude: claudeModels })?.map((choice) => choice.id)).toEqual([
      "low", "medium", "high", "max", "ultracode",
    ]);
  });

  it("builds a version 2 record with the offered effort and preserved options", () => {
    const record = buildSelectionRecord(role(), {
      model: "sonnet-4.6",
      effortId: "high",
      options: { service_tier: "priority" },
    });
    expect(record).toMatchObject({
      version: 2,
      provider: "claude",
      model: "sonnet-4.6",
      effort: { id: "high", label: "High" },
      options: { service_tier: "priority" },
    });
    expect(record.identity).toBeUndefined();
    const defaulted = buildSelectionRecord(role({ provider: "Codex", model: "default", effort: "Default" }));
    expect(defaulted).toMatchObject({ version: 2, provider: "codex", model: "default" });
    expect(defaulted.effort).toBeUndefined();
  });

  it("asks for a replacement for an unmatched legacy effort or a model that disappeared", () => {
    const ambiguous = view({ ambiguous: true, legacy_original: "Extra high", effort: undefined });
    expect(selectionNeedsChoice(ambiguous, false, claudeModels.models)).toBe(true);
    expect(selectionNeedsChoice(ambiguous, true, claudeModels.models)).toBe(false);
    expect(selectionNeedsChoice(view(), false, claudeModels.models)).toBe(false);
    expect(selectionNeedsChoice(undefined, false, claudeModels.models)).toBe(false);
    const gone = view({ model: "retired-model" });
    expect(resolvedModelUnavailable(gone, claudeModels.models)).toBe(true);
    expect(selectionNeedsChoice(gone, false, claudeModels.models)).toBe(true);
    expect(resolvedModelUnavailable(view({ model: "sonnet-4.6" }), claudeModels.models)).toBe(false);
  });

  it("offers and preflights DeepSeek's engine-wide effort as a real v2 effort", () => {
    const offered = offeredEfforts("DeepSeek", "deepseek-reasoner", { deepseek: deepseekModels });
    expect(offered?.map((choice) => choice.id)).toEqual(["off", "low", "medium", "high", "max"]);
    const deepseekRole = role({ provider: "DeepSeek", model: "deepseek-reasoner", effort: "High" });
    const deepseekView = view({ provider: "deepseek", model: "deepseek-reasoner", effort: "high" });
    expect(
      selectionPreflightError(deepseekRole, deepseekView, {}, { deepseek: deepseekModels }),
    ).toBeNull();
    expect(
      selectionPreflightError(
        deepseekRole,
        deepseekView,
        { chief: "xhigh" },
        { deepseek: deepseekModels },
      ),
    ).toContain("does not offer effort 'xhigh'");
  });

  it("uses an explicit picker effort before the stored resolution and keeps legacy mapping exact", () => {
    const ambiguous = view({ effort: undefined, ambiguous: true });
    expect(effectiveEffortId(role(), ambiguous, {})).toBeUndefined();
    expect(effectiveEffortId(role(), ambiguous, { chief: "high" })).toBe("high");
    expect(effectiveEffortId(role(), ambiguous, { chief: null })).toBeUndefined();
    expect(effectiveEffortId(role({ effort: "Extra high" }), undefined, {})).toBe("xhigh");
    expect(crewEffortToId("Max")).toBe("max");
    expect(effortLabelForId("xhigh")).toBe("Extra high");
    expect(effortLabelForId("ultracode")).toBe("ultracode");
    expect(effortLabelForId(undefined, "Extra high")).toBe("Extra high");
  });

  it("preflights deterministic v2 refusals before any profile save", () => {
    expect(selectionPreflightError(role(), view(), {}, { claude: claudeModels })).toBeNull();
    expect(
      selectionPreflightError(
        role(),
        view({ model: "sonnet-4.6" }),
        { chief: "bogus" },
        { claude: claudeModels },
      ),
    ).toContain("does not offer effort 'bogus'");
    expect(
      selectionPreflightError(
        role({ model: "gone-model" }),
        view({ model: "gone-model" }),
        {},
        { claude: claudeModels },
      ),
    ).toContain("is not in");
    expect(
      selectionPreflightError(
        role({ model: "default" }),
        view({ model: undefined }),
        { chief: "high" },
        { claude: claudeModels },
      ),
    ).toBeNull();
    expect(
      selectionPreflightError(
        role({ model: "default" }),
        view({ model: undefined }),
        { chief: "high" },
        {},
      ),
    ).toContain("Choose an explicit model");
  });
});