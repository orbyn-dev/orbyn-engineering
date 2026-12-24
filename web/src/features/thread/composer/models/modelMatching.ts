import type { ModelInfo } from "../../../../api/types";
import { defaultModel } from "../../../../product/state/modelStore";

function normalizeModelToken(value: string): string {
  return value.trim().toLowerCase().replace(/^[^/]+\//, "").replace(/^claude[ -]/, "").replace(/[\s_.]+/g, "-");
}

const VERSION_SUFFIX = /^(?:-\d+)+$/;
const DATE_SUFFIX = /^-\d{8}$/;
const ENDS_WITH_VERSION = /(?:^|-)\d+$/;

function isValidVersionAlias(candidate: string, target: string): boolean {
  if (!candidate || !target.startsWith(`${candidate}-`)) return false;
  const suffix = target.slice(candidate.length);
  if (DATE_SUFFIX.test(suffix)) return true;
  if (ENDS_WITH_VERSION.test(candidate)) return false;
  return VERSION_SUFFIX.test(suffix);
}

/** Resolves which listed model id in the selected engine should show the active checkmark. */
export function matchSelectedModelId(selectedModel: string | null, models: readonly ModelInfo[]): string | null {
  if (models.length === 0) return null;
  if (selectedModel === null) return defaultModel(models)?.id ?? null;
  const exact = models.find((model) => model.id === selectedModel);
  if (exact) return exact.id;
  const lower = selectedModel.trim().toLowerCase();
  const byLabel = models.find((model) => model.id.toLowerCase() === lower || model.label.toLowerCase() === lower);
  if (byLabel) return byLabel.id;
  const target = normalizeModelToken(selectedModel);
  if (!target) return null;
  const exactNormalized = models.filter((model) => normalizeModelToken(model.id) === target);
  if (exactNormalized.length === 1) return exactNormalized[0]!.id;
  const aliasMatches = models
    .map((model) => ({ model, candidate: normalizeModelToken(model.id) }))
    .filter(({ candidate }) => isValidVersionAlias(candidate, target))
    .sort((a, b) => b.candidate.length - a.candidate.length);
  if (aliasMatches.length === 0) return null;
  if (aliasMatches.length > 1 && aliasMatches[0]!.candidate.length === aliasMatches[1]!.candidate.length) return null;
  return aliasMatches[0]!.model.id;
}
