/** Maps the W10 ProviderBehaviorView to table rows: per-model offers, labels, sent/confirmed states and the effective readback. */
import type { EngineModels, ModelInfo, ModelOption } from "../../../../../api/types";
import type { AppliesTiming } from "../../../../../generated/AppliesTiming";
import type { BehaviorOption } from "../../../../../generated/BehaviorOption";
import type { ProviderBehaviorView } from "../../../../../generated/ProviderBehaviorView";
import type { ReadbackSupport } from "../../../../../generated/ReadbackSupport";
import type { MatrixEntry, StatusTone } from "../providerWorkspaceData";

export interface BehaviorRow {
  key: string;
  label: string;
  offeredIds: string[];
  offeredText: string;
  defaultLabel: string | null;
  requested: string;
  requestedRaw: string | null;
  sent: string;
  confirmed: { tone: StatusTone; label: string };
  applies: string;
  invalidSaved: string | null;
  note?: string;
  raw: BehaviorOption;
}

export const APPLIES_LABEL: Record<AppliesTiming, string> = { now: "Now", next_turn: "Next turn", restart: "Restart" };

/** The engine matrix declares Antigravity's readback Confirmed but no stable option id; without one the value cannot be read back. */
export function effectiveReadback(view: ProviderBehaviorView, matrix: MatrixEntry | null, row: BehaviorOption): ReadbackSupport {
  const reasoning = matrix?.reasoning;
  if (row.id === "effort" && reasoning && reasoning.kind === "enumeration" && reasoning.option_id === undefined) return "unconfirmed";
  return row.readback ?? view.readback;
}

function labelsFor(matrix: MatrixEntry | null, row: BehaviorOption): Record<string, string> {
  const values = row.id === "effort" || row.id === "config:reasoning_effort"
    ? matrix?.reasoning.values ?? []
    : row.id === "service_tier"
      ? matrix?.service_tier?.values ?? []
      : [];
  return Object.fromEntries(values.map((value) => [value.id, value.label]));
}

function modelOptionFor(row: BehaviorOption, models: EngineModels | null, modelId: string | undefined, matrix: MatrixEntry | null): ModelOption | null {
  if (row.id === "model") return null;
  const model = models?.models.find((entry) => entry.id === modelId);
  const options = model?.options ?? [];
  const exact = options.find((option) => option.id === row.id);
  if (exact) return exact;
  if (row.id === "effort" || matrix?.reasoning.option_id === row.id) return options.find((option) => option.id === "effort") ?? null;
  if (row.id === "service_tier") return options.find((option) => option.id === "service_tier") ?? null;
  return options.find((option) => option.label === row.label) ?? null;
}

/** Labels for one option's offered values, preferring the chosen model's own catalog values. */
export function offeredLabels(row: BehaviorOption, models: EngineModels | null, modelId: string | undefined, matrix: MatrixEntry | null): { ids: string[]; labels: Record<string, string>; defaultId: string | null } {
  const declared = labelsFor(matrix, row);
  if (row.id === "model") {
    const labels = Object.fromEntries((models?.models ?? []).map((model) => [model.id, model.label]));
    return { ids: row.offered, labels: { ...labels, ...declared }, defaultId: row.default ?? null };
  }
  const modelOption = modelOptionFor(row, models, modelId, matrix);
  if (modelOption && modelOption.values.length > 0) {
    const labels = Object.fromEntries(modelOption.values.map((value) => [value.id, value.label]));
    return { ids: modelOption.values.map((value) => value.id), labels: { ...declared, ...labels }, defaultId: row.default ?? modelOption.values.find((value) => value.default)?.id ?? null };
  }
  return { ids: row.offered, labels: declared, defaultId: row.default ?? null };
}

export const labelOf = (id: string | null | undefined, labels: Record<string, string>): string => (id === null || id === undefined ? "" : labels[id] ?? id);

export function buildRows(view: ProviderBehaviorView, matrix: MatrixEntry | null, models: EngineModels | null): BehaviorRow[] {
  return view.options.map((option) => {
    const offered = offeredLabels(option, models, view.model, matrix);
    const invalid = option.invalid_saved;
    const requestedRaw = option.requested ?? null;
    const requested = invalid !== null && invalid !== undefined
      ? `${labelOf(invalid, offered.labels)} (not offered)`
      : requestedRaw === null
        ? option.id === "model" && offered.defaultId
          ? `Default (${labelOf(offered.defaultId, offered.labels)})`
          : "Default"
        : labelOf(requestedRaw, offered.labels);
    const sent = option.sent === undefined
      ? (invalid !== null && invalid !== undefined ? "Not sent — replacement requested" : "Not sent yet")
      : typeof option.sent === "string"
        ? (option.sent === "default" ? "Default (omitted or sentinel)" : option.sent)
        : `${option.sent.option_id}=${option.sent.value}`;
    const readback = effectiveReadback(view, matrix, option);
    const confirmedValue = option.confirmed;
    // A saved value the current model no longer offers cannot be confirmed, even where the matrix declares generic readback.
    const confirmed: { tone: StatusTone; label: string } = invalid !== null && invalid !== undefined
      ? (option.sent === undefined ? { tone: "muted", label: "Not checked" } : { tone: "wait", label: "Unconfirmed" })
      : readback === "unconfirmed" && option.sent !== undefined
      ? { tone: "wait", label: "Unconfirmed" }
      : confirmedValue === undefined
        ? { tone: "muted", label: "Not checked" }
        : confirmedValue === "unconfirmed"
          ? { tone: "wait", label: "Unconfirmed" }
          : { tone: "good", label: labelOf(confirmedValue, offered.labels) };
    const note = option.id === "model"
      ? (offered.defaultId ? `Advertised default: ${labelOf(offered.defaultId, offered.labels)}` : undefined)
      : offered.defaultId ? `Advertised default: ${labelOf(offered.defaultId, offered.labels)}` : undefined;
    return {
      key: option.id,
      label: option.label || option.id,
      offeredIds: offered.ids,
      offeredText: ["Default", ...offered.ids.map((id) => labelOf(id, offered.labels))].join(", "),
      defaultLabel: offered.defaultId ? labelOf(offered.defaultId, offered.labels) : null,
      requested,
      requestedRaw,
      sent,
      confirmed,
      applies: APPLIES_LABEL[option.applies ?? "next_turn"] ?? option.applies,
      invalidSaved: invalid ?? null,
      raw: option,
      ...(note === undefined ? {} : { note }),
    };
  });
}

export const reasoningRowOf = (rows: BehaviorRow[]): BehaviorRow | null =>
  rows.find((row) => row.key !== "model" && row.key !== "service_tier" && /effort|thinking|thought|reasoning|variant/i.test(`${row.key} ${row.label}`)) ?? null;

export const otherRowsOf = (rows: BehaviorRow[]): BehaviorRow[] => rows.filter((row) => row.key !== "model" && row !== reasoningRowOf(rows));

/** The default option values for a chosen model, used by the account-default editor. */
export function optionsForModel(row: BehaviorRow, models: EngineModels | null, modelId: string, matrix: MatrixEntry | null): { ids: string[]; labels: Record<string, string> } {
  const offered = offeredLabels(row.raw, models, modelId, matrix);
  return { ids: offered.ids, labels: offered.labels };
}

export const defaultModelOf = (models: EngineModels | null): ModelInfo | null =>
  models?.models.find((model) => model.is_default) ?? models?.models[0] ?? null;
