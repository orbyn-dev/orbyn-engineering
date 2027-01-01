import { useEffect } from "react";
import { create } from "zustand";
import { api } from "../../api/client";
import { asBackground } from "../../api/lanes";
import { queryPreferences, updatePreferences } from "../../api/preferences";
import type { EngineModels, ModelInfo } from "../../api/types";
import { toFailure } from "../../lib/useAsync";
import { isOrbynHarnessEngine } from "../engines/harnessModel";
import { useUi } from "./ui";
import { clearLegacyModelPrefs, pendingLegacyModelPrefs } from "./ui/savedPrefs";

interface ModelState {
  byEngine: Record<string, EngineModels>;
  /** Model labels last seen in a list, so a hidden model keeps its name after a reload drops it. */
  labels: Record<string, string>;
  loading: Record<string, boolean>;
  errors: Record<string, string | null>;
  load(engine: string, refresh?: boolean): Promise<void>;
  /** Reads the list again, after something that changes it. */
  reload(engine: string): Promise<void>;
  /** The service says a list changed: reads the lists on screen again, quietly and without forcing a real read. */
  revalidate(engine?: string): Promise<void>;
  /** Replaces one account's ordered favourite model IDs; the readback updates the cached list's favourites. */
  saveFavorites(engine: string, favorites: string[]): Promise<void>;
}

const started = new Set<string>();
/** Revalidations per engine, kept apart from loads so an event never makes a load lose its turn. */
const revisions = new Map<string, number>();
const generations = new Map<string, number>();
/** Favourite mutations per engine so an earlier in-flight list refresh never rolls back newer favourites. */
const favoriteVersions = new Map<string, number>();
const favoriteSaveSeqs = new Map<string, number>();

function preserveNewerFavorites(
  current: EngineModels | undefined,
  incoming: EngineModels,
  engine: string,
  favAt: number,
): EngineModels {
  if (!current || (favoriteVersions.get(engine) ?? 0) === favAt) return incoming;
  return { ...incoming, favorites: current.favorites };
}

/** Engine model lists. The service keeps a good answer for five minutes. */
export const useModelStore = create<ModelState>((set, get) => ({
  byEngine: {},
  labels: {},
  loading: {},
  errors: {},
  async reload(engine) {
    await get().load(engine, true);
  },
  async saveFavorites(engine, favorites) {
    const saveSeq = (favoriteSaveSeqs.get(engine) ?? 0) + 1;
    favoriteSaveSeqs.set(engine, saveSeq);
    const result = await api.setModelFavorites(engine, [...favorites]);
    if (favoriteSaveSeqs.get(engine) !== saveSeq) return;
    favoriteVersions.set(engine, (favoriteVersions.get(engine) ?? 0) + 1);
    const read = readFavouritesReadback(result, favorites);
    set((state) => {
      const current = state.byEngine[engine];
      if (!current) return state;
      const known = favouritesOf(current);
      const nextFavorites = read.favorites ?? known ?? [...favorites];
      const nextModels = read.models ?? current.models;
      return {
        byEngine: { ...state.byEngine, [engine]: { ...current, models: nextModels, favorites: nextFavorites } },
        labels: rememberModelLabels(state.labels, engine, nextModels),
      };
    });
  },
  async revalidate(engine) {
    const engines = engine === undefined ? Object.keys(get().byEngine) : get().byEngine[engine] ? [engine] : [];
    await Promise.all(
      engines.map(async (id) => {
        // A read the person or the first open started owns the list while it runs; this one would only cut it short.
        if (get().loading[id]) return;
        const loadedAt = generations.get(id) ?? 0;
        const favAt = favoriteVersions.get(id) ?? 0;
        const mine = (revisions.get(id) ?? 0) + 1;
        revisions.set(id, mine);
        try {
          const models = await asBackground(() => api.models(id));
          // A load that began meanwhile has the newer answer, and a newer revalidation supersedes this one.
          if (generations.get(id) !== loadedAt || revisions.get(id) !== mine || models.error) return;
          set((state) => ({
            byEngine: { ...state.byEngine, [id]: preserveNewerFavorites(state.byEngine[id], models, id, favAt) },
            errors: { ...state.errors, [id]: null },
            labels: rememberModelLabels(state.labels, id, models.models),
          }));
        } catch {
          // The list on screen stays; the next open reads again.
        }
      }),
    );
  },
  async load(engine, refresh = false) {
    if (!refresh && started.has(engine)) return;
    started.add(engine);
    const generation = (generations.get(engine) ?? 0) + 1;
    generations.set(engine, generation);
    const favAt = favoriteVersions.get(engine) ?? 0;
    set((state) => ({ loading: { ...state.loading, [engine]: true }, errors: { ...state.errors, [engine]: null } }));
    try {
      const models = await api.models(engine, undefined, refresh);
      if (generations.get(engine) !== generation) return;
      set((state) => ({
        byEngine: { ...state.byEngine, [engine]: preserveNewerFavorites(state.byEngine[engine], models, engine, favAt) },
        errors: { ...state.errors, [engine]: models.error },
        labels: rememberModelLabels(state.labels, engine, models.models),
      }));
      if (models.error) started.delete(engine);
    } catch (failure) {
      if (generations.get(engine) !== generation) return;
      started.delete(engine);
      set((state) => ({ errors: { ...state.errors, [engine]: toFailure(failure).message } }));
    } finally {
      if (generations.get(engine) === generation) {
        set((state) => ({ loading: { ...state.loading, [engine]: false } }));
      }
    }
  },
}));

export function useEngineModels(engine: string | null): EngineModels | null {
  const models = useModelStore((state) => (engine ? (state.byEngine[engine] ?? null) : null));
  const load = useModelStore((state) => state.load);
  useEffect(() => {
    if (engine) void load(engine);
  }, [engine, load]);
  return models;
}

function rememberModelLabels(current: Record<string, string>, engine: string, models: readonly ModelInfo[]): Record<string, string> {
  let next: Record<string, string> | null = null;
  for (const model of models) {
    const key = `${engine}:${model.id}`;
    if (current[key] === model.label) continue;
    next ??= { ...current };
    next[key] = model.label;
  }
  return next ?? current;
}

/** The trigger's short name, without the vendor's prefix. */
export const shortModelName = (label: string) => label.replace(/^(gpt-|claude[ -])/i, "");

export const modelKey = (engine: string, model: string) => `${engine}:${model}`;

export function defaultModel(models: readonly ModelInfo[]): ModelInfo | null {
  return models.find((model) => model.is_default) ?? models[0] ?? null;
}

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

/** Resolves which listed model id in the selected engine matches a saved or aliased selection. */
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

export function resolveModel(models: EngineModels | null, id: string | null): ModelInfo | null {
  if (!models) return null;
  // Harness IDs are opaque and scoped to a connection. Never borrow another
  // account's capabilities through suffix matching or engine-wide defaults.
  if (isOrbynHarnessEngine(models.engine)) {
    return id === null ? defaultModel(models.models) : models.models.find((model) => model.id === id) ?? null;
  }
  // An incomplete catalog cannot tell us the label or capabilities of an unlisted saved model.
  const matchedId = matchSelectedModelId(id, models.models);
  const found = matchedId ? models.models.find((model) => model.id === matchedId) ?? null : null;
  if (!found || !models.options?.length) return found;
  const seen = new Set(found.options.map((option) => option.id));
  const inherited = models.options.filter((option) => !seen.has(option.id));
  return inherited.length > 0 ? { ...found, options: [...found.options, ...inherited] } : found;
}

export function effortOption(model: ModelInfo | null) {
  return (
    model?.options.find((option) => option.id === "effort") ??
    model?.options.find((option) => option.id === "config:reasoning_effort") ??
    null
  );
}

export function effortValue(model: ModelInfo | null, effort: string | null) {
  const option = effortOption(model);
  if (!option) return null;
  return (
    option.values.find((value) => value.id === effort) ??
    option.values.find((value) => value.default) ??
    null
  );
}

/** Resolves the selected effort value from `effort` or `extras[option.id]` according to `effortOption(model)`. */
export function effortSelectedValue(
  model: ModelInfo | null,
  effort: string | null,
  extras?: Record<string, string | undefined> | null,
) {
  const option = effortOption(model);
  if (!option) return null;
  const raw = option.id === "effort" ? (effort ?? extras?.["config:reasoning_effort"] ?? null) : (extras?.[option.id] ?? null);
  if (raw === "auto" && !option.values.some((value) => value.id === "auto")) {
    return effortValue(model, "default");
  }
  return effortValue(model, raw);
}

export interface PickerRow {
  engine: string;
  model: ModelInfo;
}

/** Applies the viewer's hidden list and saved order to one engine's models. */
export function arrangeModels(
  engine: string,
  models: readonly ModelInfo[],
  hidden: readonly string[],
  order: readonly string[],
): ModelInfo[] {
  const rank = (model: ModelInfo) => {
    const at = order.indexOf(modelKey(engine, model.id));
    return at < 0 ? Number.MAX_SAFE_INTEGER : at;
  };
  return models
    .filter((model) => !hidden.includes(modelKey(engine, model.id)))
    .map((model, index) => ({ model, index }))
    .sort((a, b) => rank(a.model) - rank(b.model) || a.index - b.index)
    .map((entry) => entry.model);
}

export function searchRows(rows: readonly PickerRow[], query: string): PickerRow[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  return rows.filter((row) => {
    const text = `${row.model.label} ${row.model.id} ${row.engine}`.toLowerCase();
    return words.every((word) => text.includes(word));
  });
}

/** Round-23 favourites: max IDs per account and max chars per ID (mirrors W10's clean_favorites). */
export const MAX_MODEL_FAVORITES = 100;
export const MAX_MODEL_FAVORITE_CHARS = 200;

/** Reads `EngineModels.favorites`; W10's wire always sends it and TS makes it optional only for legacy fixtures, so absent means none. Null only before a model read exists. */
export function favouritesOf(models: EngineModels | null | undefined): string[] | null {
  if (!models) return null;
  const raw = (models as EngineModels & { favorites?: unknown }).favorites;
  if (!Array.isArray(raw)) return [];
  return raw.filter((entry): entry is string => typeof entry === "string");
}

/** Saved IDs that are not in the current model list, in saved order (kept, never dropped). */
export function staleFavourites(favourites: readonly string[], models: readonly ModelInfo[]): string[] {
  const listed = new Set(models.map((model) => model.id));
  const seen = new Set<string>();
  return favourites.filter((id) => {
    if (listed.has(id) || seen.has(id)) return false;
    seen.add(id);
    return true;
  });
}

/** `None yet` / `N — ids`; absent fields read Unknown rather than claiming an empty list. */
export function favouritesFact(favourites: string[] | null): string {
  if (favourites === null) return "Not reported by the service";
  if (favourites.length === 0) return "None yet";
  return `${favourites.length} — ${favourites.join(", ")}`;
}

export function staleFavouritesFact(stale: readonly string[]): string | null {
  if (stale.length === 0) return null;
  return `${stale.length} saved ID${stale.length === 1 ? "" : "s"} ${stale.length === 1 ? "is" : "are"} not in the current list; kept and labelled Not in the current list`;
}

/** Toggling adds at the end (saved order) or removes; every other saved ID, including stale ones, keeps its place. */
export function nextModelFavourites(current: readonly string[], id: string, add: boolean): string[] {
  if (!add) return current.filter((entry) => entry !== id);
  return current.includes(id) ? [...current] : [...current, id];
}

/** Client-side limit guard mirroring W10's clean_favorites; empty/control/too-long IDs still get the service's own error. */
export function favouritesLimitError(favourites: readonly string[]): string | null {
  const clean: string[] = [];
  const seen = new Set<string>();
  for (const raw of favourites) {
    const id = raw.trim();
    if (id === "") return "A favourite model ID cannot be empty.";
    if (id.length > MAX_MODEL_FAVORITE_CHARS) return `A favourite model ID can be at most ${MAX_MODEL_FAVORITE_CHARS} characters.`;
    if ([...id].some((char) => { const code = char.codePointAt(0) ?? 0; return code < 32 || (code >= 127 && code <= 159); })) return "A favourite model ID cannot contain control characters.";
    if (seen.has(id)) continue;
    seen.add(id);
    clean.push(id);
    if (clean.length > MAX_MODEL_FAVORITES) return `Keep at most ${MAX_MODEL_FAVORITES} favourite models for one account.`;
  }
  return null;
}

/** Parses a PUT readback: `{engine, favorites}` (ModelFavorites) or a full EngineModels; unknown shapes stay null. */
export function readFavouritesReadback(value: unknown, fallback: readonly string[]): { favorites: string[] | null; models: ModelInfo[] | null } {
  if (typeof value !== "object" || value === null || Array.isArray(value)) return { favorites: null, models: null };
  const record = value as { favorites?: unknown; models?: unknown };
  const favorites = Array.isArray(record.favorites) ? record.favorites.filter((entry): entry is string => typeof entry === "string") : null;
  const models = Array.isArray(record.models) ? (record.models as ModelInfo[]) : null;
  return { favorites: favorites ?? (models ? [...fallback] : null), models };
}

const prefStrings = (value: unknown): string[] =>
  Array.isArray(value) ? value.filter((entry): entry is string => typeof entry === "string") : [];

/** Moves the old browser-local hidden/ordered model lists into the service preferences. */
export async function migrateLegacyModelPrefs(): Promise<boolean> {
  const legacy = pendingLegacyModelPrefs();
  if (!legacy) return false;
  const read = await queryPreferences({ scope: {}, keys: ["hidden_models", "model_order"] });
  const hiddenRow = read.rows.find((row) => row.key === "hidden_models");
  const orderRow = read.rows.find((row) => row.key === "model_order");
  if (!hiddenRow || !orderRow || read.catalog.selection.kind === "unavailable") {
    throw new Error("Model preferences are unavailable.");
  }
  const hidden = prefStrings(hiddenRow.value);
  const order = prefStrings(orderRow.value);
  const nextHidden = [...new Set([...hidden, ...legacy.hidden])];
  const nextOrder = order.length > 0 ? order : legacy.order;
  const edits: Record<string, { op: "set"; value: string[] }> = {};
  if (JSON.stringify(nextHidden) !== JSON.stringify(hidden)) edits.hidden_models = { op: "set", value: nextHidden };
  if (JSON.stringify(nextOrder) !== JSON.stringify(order)) edits.model_order = { op: "set", value: nextOrder };
  if (Object.keys(edits).length > 0) {
    await updatePreferences({
      scope: {},
      membership_version: read.catalog.version,
      if_match: {
        ...(edits.hidden_models ? { hidden_models: hiddenRow.revision } : {}),
        ...(edits.model_order ? { model_order: orderRow.revision } : {}),
      },
      edits,
    });
    useUi.getState().bumpPreferencesRevision();
    await useModelStore.getState().revalidate();
  }
  clearLegacyModelPrefs();
  return true;
}

let migrationInFlight: Promise<boolean> | null = null;

export function migrateLegacyModelPrefsOnce(): Promise<boolean> {
  if (!migrationInFlight) migrationInFlight = migrateLegacyModelPrefs().finally(() => { migrationInFlight = null; });
  return migrationInFlight;
}
