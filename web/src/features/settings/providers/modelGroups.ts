import type { ModelInfo } from "../../../api/types";
import { modelKey } from "../../../product/state/modelStore";

export interface ModelGroup {
  /** The vendor as first spelled; null for models that name none. */
  vendor: string | null;
  models: ModelInfo[];
}

/** The text before the first "/" in the label, else in the id; null when neither names one. */
export function vendorOf(model: ModelInfo): string | null {
  for (const text of [model.label, model.id]) {
    const at = text.indexOf("/");
    const name = at > 0 ? text.slice(0, at).trim() : "";
    if (name) return name;
  }
  return null;
}

/** The row title inside a vendor group: the label without its "vendor/" prefix. */
export function titleInGroup(model: ModelInfo): string {
  const at = model.label.indexOf("/");
  const rest = at > 0 && model.label.slice(0, at).trim() ? model.label.slice(at + 1).trim() : "";
  return rest || model.label;
}

/** Same rule as the model picker: every word must be in the label or the id. */
export function matchesModel(model: ModelInfo, query: string): boolean {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const text = `${model.label} ${model.id}`.toLowerCase();
  return words.every((word) => text.includes(word));
}

/** Vendors in the order `listed` first names them, ignoring case; models with no vendor come last. Moving a custom model changes `models` but never the vendors' order. */
export function groupModels(models: readonly ModelInfo[], listed: readonly ModelInfo[]): ModelGroup[] {
  const named = new Map<string, ModelGroup>();
  const other: ModelGroup = { vendor: null, models: [] };
  for (const model of listed) {
    const vendor = vendorOf(model);
    if (vendor !== null && !named.has(vendor.toLowerCase())) named.set(vendor.toLowerCase(), { vendor, models: [] });
  }
  for (const model of models) {
    const vendor = vendorOf(model);
    if (vendor === null) { other.models.push(model); continue; }
    const id = vendor.toLowerCase();
    const group = named.get(id) ?? { vendor, models: [] };
    group.models.push(model);
    named.set(id, group);
  }
  return [...named.values(), other].filter((group) => group.models.length > 0);
}

export interface BulkPlan {
  next: string[];
  turnedOn: boolean;
  /** Keys whose state actually changed, for the status line and Undo. */
  changed: string[];
}

/** Turns every model in scope on, or all off when all are already on; keys outside the scope stay as they were. */
export function planBulk(engine: string, scope: readonly ModelInfo[], hidden: readonly string[]): BulkPlan {
  const keys = scope.map((model) => modelKey(engine, model.id));
  const off = new Set(hidden);
  const turnedOn = keys.some((key) => off.has(key));
  const changed = keys.filter((key) => off.has(key) === turnedOn);
  const inScope = new Set(keys);
  const next = turnedOn ? hidden.filter((key) => !inScope.has(key)) : [...new Set([...hidden, ...keys])];
  return { next, turnedOn, changed };
}

/** Puts the given keys back to hidden or shown, leaving every other key as it is now. */
export function restoreKeys(hidden: readonly string[], keys: readonly string[], wasHidden: boolean): string[] {
  const touched = new Set(keys);
  return wasHidden ? [...new Set([...hidden, ...keys])] : hidden.filter((key) => !touched.has(key));
}
