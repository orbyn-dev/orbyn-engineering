import { useEffect } from "react";
import { create } from "zustand";
import { api } from "../../api/client";
import { asBackground } from "../../api/lanes";
import type { EngineModels, ModelInfo } from "../../api/types";
import { toFailure } from "../../lib/useAsync";

interface ModelState {
  byEngine: Record<string, EngineModels>;
  loading: Record<string, boolean>;
  errors: Record<string, string | null>;
  load(engine: string, refresh?: boolean): Promise<void>;
  /** Reads the list again, after something that changes it. */
  reload(engine: string): Promise<void>;
  /** The service says a list changed: reads the lists on screen again, quietly and without forcing a real read. */
  revalidate(engine?: string): Promise<void>;
}

const started = new Set<string>();
/** Revalidations per engine, kept apart from loads so an event never makes a load lose its turn. */
const revisions = new Map<string, number>();
const generations = new Map<string, number>();

/** Engine model lists. The service keeps a good answer for five minutes. */
export const useModelStore = create<ModelState>((set, get) => ({
  byEngine: {},
  loading: {},
  errors: {},
  async reload(engine) {
    await get().load(engine, true);
  },
  async revalidate(engine) {
    const engines = engine === undefined ? Object.keys(get().byEngine) : get().byEngine[engine] ? [engine] : [];
    await Promise.all(
      engines.map(async (id) => {
        // A read the person or the first open started owns the list while it runs; this one would only cut it short.
        if (get().loading[id]) return;
        const loadedAt = generations.get(id) ?? 0;
        const mine = (revisions.get(id) ?? 0) + 1;
        revisions.set(id, mine);
        try {
          const models = await asBackground(() => api.models(id));
          // A load that began meanwhile has the newer answer, and a newer revalidation supersedes this one.
          if (generations.get(id) !== loadedAt || revisions.get(id) !== mine || models.error) return;
          set((state) => ({ byEngine: { ...state.byEngine, [id]: models }, errors: { ...state.errors, [id]: null } }));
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
    set((state) => ({ loading: { ...state.loading, [engine]: true }, errors: { ...state.errors, [engine]: null } }));
    try {
      const models = await api.models(engine, undefined, refresh);
      if (generations.get(engine) !== generation) return;
      set((state) => ({ byEngine: { ...state.byEngine, [engine]: models }, errors: { ...state.errors, [engine]: models.error } }));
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

/** The trigger's short name, without the vendor's prefix. */
export const shortModelName = (label: string) => label.replace(/^(gpt-|claude[ -])/i, "");

export const modelKey = (engine: string, model: string) => `${engine}:${model}`;

export function defaultModel(models: readonly ModelInfo[]): ModelInfo | null {
  return models.find((model) => model.is_default) ?? models[0] ?? null;
}

export function resolveModel(models: EngineModels | null, id: string | null): ModelInfo | null {
  if (!models) return null;
  const found = models.models.find((model) => model.id === id) ?? defaultModel(models.models);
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
  const raw = option.id === "effort" ? effort : (extras?.[option.id] ?? null);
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
