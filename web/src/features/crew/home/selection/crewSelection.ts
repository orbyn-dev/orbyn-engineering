import type { BotSelectionView } from "../../../../generated/BotSelectionView";
import type { SelectionRecord } from "../../../../generated/SelectionRecord";
import type { EngineModels, ModelInfo } from "../../../../api/types";
import { toWireProvider } from "../crewProfileCodec";
import { isAuthoritativeEngineModels, isDefaultCrewModel } from "../crewProfileStore";
import type { CrewEffort, CrewRoleConfig } from "../crewProfileTypes";

/** One offered effort value from the model's live option list. */
export interface CrewEffortChoice {
  id: string;
  label: string;
}

const EFFORT_LABEL: Record<string, string> = {
  low: "Low",
  medium: "Medium",
  high: "High",
  xhigh: "Extra high",
  extra_high: "Extra high",
  "extra high": "Extra high",
  max: "Max",
};

const EFFORT_TO_ID: Record<CrewEffort, string | undefined> = {
  Default: undefined,
  Low: "low",
  Medium: "medium",
  High: "high",
  "Extra high": "xhigh",
  Max: "max",
};

/** The legacy six-label effort for an offered effort id; opaque ids fall back to Default. */
export function crewEffortFromId(id: string | undefined): CrewEffort {
  switch (id?.trim().toLowerCase()) {
    case "low":
      return "Low";
    case "medium":
      return "Medium";
    case "high":
      return "High";
    case "xhigh":
    case "extra_high":
    case "extra high":
    case "extra-high":
      return "Extra high";
    case "max":
      return "Max";
    default:
      return "Default";
  }
}

/** The offered effort id for a legacy label; Default sends no effort. */
export function crewEffortToId(effort: CrewEffort): string | undefined {
  return EFFORT_TO_ID[effort];
}

function effortOption(model: ModelInfo, entry: EngineModels) {
  return (
    model.options.find((option) => option.id === "effort") ??
    entry.options?.find((option) => option.id === "effort")
  );
}

/**
 * The effort values the selected model's live option list actually offers. Undefined when the
 * engine has no authoritative list, in which case the caller keeps its legacy behaviour.
 */
export function offeredEfforts(
  provider: string,
  model: string,
  byEngine: Record<string, EngineModels>,
): CrewEffortChoice[] | undefined {
  const entry = byEngine[toWireProvider(provider)];
  if (!entry || !isAuthoritativeEngineModels(entry)) return undefined;
  // A default model resolves to the live default (or first) model; the v2 service accepts a
  // default-model record when that model offers the selected controls.
  const selected = isDefaultCrewModel(model)
    ? entry.models.find((candidate) => candidate.is_default) ?? entry.models[0]
    : entry.models.find((candidate) => candidate.id === model);
  if (!selected) return undefined;
  const option = effortOption(selected, entry);
  if (!option) return [];
  return option.values.map((value) => ({ id: value.id, label: value.label || EFFORT_LABEL[value.id] || value.id }));
}

/** The model of a saved view is no longer in the provider's authoritative live list. */
export function resolvedModelUnavailable(
  view: BotSelectionView | undefined,
  liveModels: readonly ModelInfo[] | undefined,
): boolean {
  const resolved = view?.resolved;
  if (!resolved?.model || !liveModels || liveModels.length === 0) return false;
  return !liveModels.some((model) => model.id === resolved.model);
}

/**
 * True when the bot must not be saved or run as-is: an unmatched legacy effort, or a resolved model
 * the live list no longer offers, until the person chooses a replacement.
 */
export function selectionNeedsChoice(
  view: BotSelectionView | undefined,
  effortChosen: boolean,
  liveModels: readonly ModelInfo[] | undefined,
): boolean {
  if (!view) return false;
  if (view.resolved.ambiguous) return !effortChosen;
  if (resolvedModelUnavailable(view, liveModels)) return true;
  return false;
}

/** Build the version 2 record the routes accept from the role's current picker state. */
export function buildSelectionRecord(
  role: CrewRoleConfig,
  options: {
    model?: string;
    effortId?: string;
    options?: Record<string, string>;
  } = {},
): SelectionRecord {
  const model = (options.model ?? role.model).trim() || "default";
  const effortId = options.effortId?.trim();
  return {
    version: 2,
    provider: toWireProvider(role.provider),
    model,
    ...(effortId ? { effort: { id: effortId, label: EFFORT_LABEL[effortId] } } : {}),
    options: { ...(options.options ?? {}) },
  };
}

/** A draft effort id chosen explicitly in the UI; null means "provider default". */
export type CrewSelectionEffortOverrides = Readonly<Record<string, string | null>>;

/** The effort id a role's current picker state would send, for save and for the select value. */
export function effectiveEffortId(
  role: CrewRoleConfig,
  view: BotSelectionView | undefined,
  overrides: CrewSelectionEffortOverrides,
): string | undefined {
  if (role.id in overrides) return overrides[role.id] ?? undefined;
  if (view) return view.resolved.effort;
  return crewEffortToId(role.effort);
}

function optionFor(model: ModelInfo, entry: EngineModels, id: string) {
  return (
    model.options.find((option) => option.id === id) ??
    entry.options?.find((option) => option.id === id)
  );
}

/**
 * Client preflight mirroring the v2 save rule: catches the deterministic refusals before the
 * profile is saved (default model with controls, unoffered model/effort/option on an
 * authoritative list). Returns a person-readable refusal, or null when the server must decide.
 */
export function selectionPreflightError(
  role: CrewRoleConfig,
  view: BotSelectionView | undefined,
  overrides: CrewSelectionEffortOverrides,
  byEngine: Record<string, EngineModels>,
): string | null {
  const label = role.name || role.id;
  const model = (view?.resolved.model ?? role.model).trim() || "default";
  const effortId = effectiveEffortId(role, view, overrides);
  const options = view?.resolved.options ?? {};
  const entry = byEngine[toWireProvider(role.provider)];
  if (!entry || !isAuthoritativeEngineModels(entry)) {
    if (isDefaultCrewModel(model) && (effortId !== undefined || Object.keys(options).length > 0)) {
      return `Choose an explicit model for ${label} before setting an effort or option while this provider's model list is unavailable.`;
    }
    return null;
  }
  const selected = isDefaultCrewModel(model)
    ? entry.models.find((candidate) => candidate.is_default) ?? entry.models[0]
    : entry.models.find((candidate) => candidate.id === model);
  if (!selected) {
    return `${model} is not in ${label}'s provider model list; choose an offered model.`;
  }
  if (effortId !== undefined) {
    const option = optionFor(selected, entry, "effort");
    if (!option || !option.values.some((value) => value.id === effortId)) {
      const offered = option?.values.map((value) => value.id).join(", ") || "none";
      return `${model} does not offer effort '${effortId}'. Offered effort values: ${offered}.`;
    }
  }
  for (const [key, value] of Object.entries(options)) {
    const option = optionFor(selected, entry, key);
    if (!option || !option.values.some((candidate) => candidate.id === value)) {
      const offered = option?.values.map((candidate) => candidate.id).join(", ") || "none";
      return `${model} does not offer ${value} for ${key}. Offered values: ${offered}.`;
    }
  }
  return null;
}