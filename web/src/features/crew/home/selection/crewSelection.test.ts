import { describe, expect, it } from "vitest";
import type { BotSelectionView } from "../../../../generated/BotSelectionView";
import type { EngineModels } from "../../../../api/types";
import {
  buildSelectionRecord,
  crewEffortFromId,
  crewEffortToId,
  effectiveEffortId,
  offeredEfforts,
  resolvedModelUnavailable,
  selectionNeedsChoice,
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
  ...overrides,
});

const claudeModels = {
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

describe("crew selection helpers", () => {
  it("offers only the live model's effort ids and defers when the list is not authoritative", () => {
    const offered = offeredEfforts("Claude SDK", "sonnet-4.6", { claude: claudeModels });
    expect(offered?.map((choice) => choice.id)).toEqual(["low", "medium", "high", "max", "ultracode"]);
    expect(offeredEfforts("Claude SDK", "sonnet-4.6", {})).toBeUndefined();
    expect(offeredEfforts("Claude SDK", "sonnet-4.6", { claude: { ...claudeModels, source: "stand_in" } as EngineModels })).toBeUndefined();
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
      identity: { model: "sonnet-4.6", config_generation: BigInt(0) },
    });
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

  it("uses an explicit picker effort before the stored resolution and keeps legacy mapping exact", () => {
    const ambiguous = view({ effort: undefined, ambiguous: true });
    expect(effectiveEffortId(role(), ambiguous, {})).toBeUndefined();
    expect(effectiveEffortId(role(), ambiguous, { chief: "high" })).toBe("high");
    expect(effectiveEffortId(role(), ambiguous, { chief: null })).toBeUndefined();
    expect(effectiveEffortId(role({ effort: "Extra high" }), undefined, {})).toBe("xhigh");
    expect(crewEffortFromId("ultracode")).toBe("Default");
    expect(crewEffortFromId("xhigh")).toBe("Extra high");
    expect(crewEffortToId("Max")).toBe("max");
  });
});
