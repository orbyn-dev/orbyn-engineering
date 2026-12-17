import type { EngineModels, ModelOption } from "../../../../api/types";
import type { ModelSelectionIdentity } from "../../../../generated/ModelSelectionIdentity";
import type { SelectionRecord } from "../../../../generated/SelectionRecord";
import type { SelectionValue } from "../../../../generated/SelectionValue";
import { effortFromModelOptionId } from "../crewProfileCodec";
import type { CrewEffort } from "../crewProfileTypes";

/**
 * Version of the Crew selection record written by Orbyn. Version 2 keeps the engine's own
 * opaque model and effort ids instead of mapping them onto the six display labels.
 */
export const SELECTION_RECORD_VERSION = 2;

const LEGACY_PROVIDER_ALIASES: Record<string, string> = {
  "claude sdk": "claude",
  "claude": "claude",
  "deepseek harness": "deepseek",
  "dsh": "deepseek",
  "agy": "antigravity",
  "gemini cli": "gemini",
};

const EFFORT_OPTION_NAME = /effort|thinking|thought|reasoning/i;

function isEffortOption(option: ModelOption): boolean {
  return (
    option.id === "effort" ||
    EFFORT_OPTION_NAME.test(option.id) ||
    EFFORT_OPTION_NAME.test(option.label)
  );
}

function providerMatchesCatalog(provider: string, engine: string): boolean {
  const wireProvider = provider.trim().toLowerCase();
  const wireEngine = engine.trim().toLowerCase();
  if (wireProvider === wireEngine) return true;
  return LEGACY_PROVIDER_ALIASES[wireProvider] === wireEngine;
}

function isDefaultModelSentinel(model: string): boolean {
  const trimmed = model.trim().toLowerCase();
  return trimmed === "" || trimmed === "default" || trimmed === "antigravity-default";
}

/**
 * Migrates one legacy six-label Crew effort into the versioned selection record.
 * `Default` removes an explicit effort (the engine default applies). Any other label migrates
 * only when the exact provider and model advertise exactly one matching effort value;
 * otherwise `legacy_original` keeps the label and `effort` stays absent so the person replaces
 * it before a run. It never remaps an unmatched label (for example Extra high to max).
 */
export function migrateLegacySelection(
  provider: string,
  model: string,
  effort: CrewEffort,
  catalog: EngineModels | null,
  identity?: Partial<ModelSelectionIdentity>,
): SelectionRecord {
  const exactProvider = catalog != null && providerMatchesCatalog(provider, catalog.engine);
  const modelId = model.trim();
  const exactModel =
    exactProvider && catalog != null && !isDefaultModelSentinel(modelId)
      ? (catalog.models.find((candidate) => candidate.id === modelId) ?? null)
      : null;
  let matched: SelectionValue | undefined;
  let legacyOriginal: string | undefined;
  if (effort !== "Default") {
    const seen = new Set<string>();
    const matches: SelectionValue[] = [];
    const options = [...(exactModel?.options ?? []), ...(catalog?.options ?? [])].filter(
      isEffortOption,
    );
    for (const option of options) {
      for (const value of option.values ?? []) {
        if (seen.has(value.id)) continue;
        seen.add(value.id);
        if (effortFromModelOptionId(value.id) === effort) {
          matches.push({ id: value.id, label: value.label });
        }
      }
    }
    if (matches.length === 1) matched = matches[0];
    else legacyOriginal = effort;
  }
  return {
    version: SELECTION_RECORD_VERSION,
    provider: exactProvider && catalog ? catalog.engine : provider.trim(),
    model: modelId,
    ...(matched ? { effort: matched } : {}),
    options: {},
    identity: {
      model: modelId,
      config_generation: BigInt(0),
      ...(identity ?? {}),
    },
    ...(legacyOriginal ? { legacy_original: legacyOriginal } : {}),
  };
}
