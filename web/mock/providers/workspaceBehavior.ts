/**
 * mock-fixture: W10 behavior readback, Orbyn-only account defaults and project role defaults.
 * Mirrors the Core contract: requested comes from the saved account default, sent/confirmed from
 * the last actual turn, and a saved value no longer offered stays visible with a replacement asked.
 */
import type { BehaviorOption } from "../../src/generated/BehaviorOption.ts";
import type { BehaviorWriteResult } from "../../src/generated/BehaviorWriteResult.ts";
import type { EngineModels, ModelInfo } from "../../src/api/types.ts";
import type { ModelSelection } from "../../src/generated/ModelSelection.ts";
import type { ProviderBehaviorView } from "../../src/generated/ProviderBehaviorView.ts";
import { nativePolicyFor } from "./workspaceNativePolicy.ts";
import type { ReadbackSupport } from "../../src/generated/ReadbackSupport.ts";
import type { SelectionLayerState } from "../../src/generated/SelectionLayerState.ts";
import type { SelectionRecord } from "../../src/generated/SelectionRecord.ts";
import type { SetProviderBehavior } from "../../src/generated/SetProviderBehavior.ts";
import { err, type MockResponse, type Scenario } from "../api/types.ts";
import type { MockContext } from "../api/state.ts";
import { providerMatrix } from "./providerWorkspace.ts";

interface BehaviorState {
  scenario: Scenario;
  accountDefaults: Map<string, SelectionRecord>;
  lastTurns: Map<string, ModelSelection>;
  roleDefaults: Map<string, Record<string, SelectionRecord>>;
  staleNext: boolean;
}

const states = new WeakMap<MockContext, BehaviorState>();
const ROLE = /^[a-z0-9][a-z0-9_-]{0,31}$/;
const EFFORT = "effort";
const SERVICE_TIER = "service_tier";

const familyOf = (ctx: MockContext, id: string): string => {
  const instance = ctx.engines.find((entry) => entry.id === id);
  if (instance) return instance.instance_of ?? id;
  if (id === "opencode_work" || id === "opencode_personal") return "opencode";
  return id;
};

const defaultModel = (catalog: EngineModels): string =>
  catalog.models.find((model) => model.is_default)?.id ?? catalog.models[0]?.id ?? "";

const optionOf = (catalog: EngineModels, model: string | undefined, id: string) => {
  const chosen = model ? catalog.models.find((entry) => entry.id === model) : undefined;
  return chosen?.options.find((option) => option.id === id) ?? (catalog.options ?? []).find((option) => option.id === id);
};

const authoritative = (catalog: EngineModels): boolean =>
  catalog.source === "engine" && !catalog.fallback && catalog.error === null && catalog.models.length > 0;

function selectionOf(record: SelectionRecord): ModelSelection {
  return {
    model: record.model.trim() === "" ? undefined : record.model.trim(),
    ...(record.effort && record.effort.id !== "" && record.effort.id !== "default" ? { effort: record.effort.id } : {}),
    options: { ...record.options },
  };
}

function recordOf(provider: string, selection: ModelSelection): SelectionRecord {
  return {
    version: 2,
    provider,
    model: selection.model ?? "",
    ...(selection.effort && selection.effort !== "default" ? { effort: { id: selection.effort } } : {}),
    options: { ...(selection.options ?? {}) },
  };
}

function generationOf(record: SelectionRecord | undefined): string {
  if (!record) return "none";
  const bytes = JSON.stringify(record);
  let hash = 0;
  for (let index = 0; index < bytes.length; index += 1) hash = (hash * 31 + bytes.charCodeAt(index)) >>> 0;
  return `sha256:${hash.toString(16).padStart(8, "0")}`;
}

const clone = <T,>(value: T): T => JSON.parse(JSON.stringify(value)) as T;

function ensureState(ctx: MockContext): BehaviorState {
  const kept = states.get(ctx);
  if (kept && kept.scenario === ctx.scenario) return kept;
  const state: BehaviorState = { scenario: ctx.scenario, accountDefaults: new Map(), lastTurns: new Map(), roleDefaults: new Map(), staleNext: ctx.scenario === "providers-behavior-stale" };
  // Saved account defaults mirror the scenario's remembered model choice, as the service stores the account default.
  for (const [id, listing] of Object.entries(ctx.modelLists)) {
    const remembered = listing.remembered;
    if (!remembered || id === "acme-agent") continue;
    const provider = familyOf(ctx, id);
    const selection: ModelSelection = {
      ...(remembered.model ? { model: remembered.model } : {}),
      ...(remembered.effort ? { effort: remembered.effort } : {}),
      options: Object.fromEntries(Object.entries((remembered.options ?? {}) as Record<string, string>).filter(([key]) => key !== EFFORT)),
    };
    if (remembered.options?.[EFFORT]) selection.effort = remembered.options[EFFORT];
    if (selection.model || selection.effort || Object.keys(selection.options ?? {}).length > 0) {
      state.accountDefaults.set(id, recordOf(provider, selection));
    }
  }
  if (["providers", "providers-binding", "providers-deepseek-missing", "providers-variant", "providers-config", "providers-config-conflict", "providers-usage-reported", "providers-antigravity-behavior", "providers-behavior", "providers-behavior-stale"].includes(ctx.scenario)) {
    state.lastTurns.set("claude", { model: "sonnet-4.6", effort: "high" });
    if (ctx.scenario === "providers-behavior" || ctx.scenario === "providers-behavior-stale") state.lastTurns.set("deepseek", { model: "deepseek-chat", effort: "high" });
    if (ctx.scenario === "providers-antigravity-behavior") state.lastTurns.set("antigravity", { model: "antigravity-pro", effort: "high" });
    if (ctx.scenario === "providers-variant") state.lastTurns.set("opencode_work", { model: "atlas-coder-2", effort: "team-review" });
  }
  state.roleDefaults.set("p-app", ctx.scenario === "providers-role-defaults"
    ? {
        // Pass 620 provider-role-defaults: Pi roles, where builder's saved Max is no longer offered.
        reviewer: { version: 2, provider: "pi", model: "example/atlas-coder-2", effort: { id: "high" }, options: {} },
        builder: { version: 2, provider: "pi", model: "example/atlas-coder-2", effort: { id: "max" }, options: {} },
        chief: { version: 2, provider: "pi", model: "example/atlas-coder-2", effort: { id: "low" }, options: {} },
      }
    : { reviewer: { version: 2, provider: "claude", model: "opus-4.6", effort: { id: "high" }, options: {} } });
  states.set(ctx, state);
  return state;
}

function catalogFor(ctx: MockContext, target: string, family: string): EngineModels {
  const listing = ctx.modelLists[target] ?? ctx.modelLists[family];
  if (listing) return listing;
  return { favorites: [], engine: target, source: "engine", error: null, fallback: false, checked_at: ctx.now(), models: [modelInfo(target, true)], options: [] };
}

const modelInfo = (id: string, isDefault: boolean): ModelInfo => ({ id, label: id, description: null, is_default: isDefault, custom: false, options: [] });

const readbackFor = (matrix: ReturnType<typeof providerMatrix>["entries"][number]): ReadbackSupport => matrix.readback;

function sentValue(last: ModelSelection | undefined, optionId: string, reasoning: boolean): BehaviorOption["sent"] {
  if (!last) return undefined;
  if (optionId === "model") return last.model ? { option_id: "model", value: last.model } : "default";
  const opts = last.options ?? {};
  if (reasoning) {
    if (last.effort) return { option_id: "effort", value: last.effort };
    if (opts[optionId]) return { option_id: optionId, value: opts[optionId] };
    return "default";
  }
  const value = opts[optionId];
  return value === undefined ? "default" : { option_id: optionId, value };
}

function confirmedFor(last: ModelSelection | undefined, readback: ReadbackSupport, sent: BehaviorOption["sent"]): string | undefined {
  if (!last) return undefined;
  if (readback === "none") return undefined;
  if (readback === "unconfirmed") return "unconfirmed";
  if (typeof sent === "string") return sent;
  if (sent && typeof sent === "object") return sent.value;
  return "default";
}

function services(ctx: MockContext, target: string, family: string, roleProject?: string, role?: string) {
  const state = ensureState(ctx);
  const engineId = target;
  const matrix = providerMatrix(ctx.engines).entries.find((entry) => entry.engine === engineId) ?? providerMatrix(ctx.engines).entries.find((entry) => entry.engine === family)!;
  const catalog = catalogFor(ctx, target, family);
  const accountDefault = state.accountDefaults.get(target);
  const roleDefault = roleProject && role && ROLE.test(role) ? state.roleDefaults.get(roleProject)?.[role] : undefined;
  const last = state.lastTurns.get(target);
  return { state, matrix, catalog, accountDefault, roleDefault, last };
}

function withheld(catalog: EngineModels, record: SelectionRecord): { option: string; value: string }[] {
  if (!authoritative(catalog)) return [];
  const out: { option: string; value: string }[] = [];
  const chosen = record.model || defaultModel(catalog);
  if (record.model && !catalog.models.some((model) => model.id === record.model)) out.push({ option: "model", value: record.model });
  const effort = record.effort?.id;
  if (effort && effort !== "default") {
    const option = optionOf(catalog, chosen, EFFORT);
    if (!option || !option.values.some((value) => value.id === effort)) out.push({ option: "effort", value: effort });
  }
  for (const [id, value] of Object.entries(record.options ?? {})) {
    const option = optionOf(catalog, chosen, id);
    if (!option || !option.values.some((known) => known.id === value)) out.push({ option: id, value });
  }
  return out;
}

function behaviorView(ctx: MockContext, engineRequested: string, account: string | undefined, projectId: string | undefined, role: string | undefined): ProviderBehaviorView {
  const target = account ?? engineRequested;
  const family = familyOf(ctx, target);
  const provider = ctx.engines.find((entry) => entry.id === target)?.instance_of ?? engineRequested;
  const { matrix, catalog, accountDefault, roleDefault, last } = services(ctx, target, family, projectId, role);
  const readback = readbackFor(matrix);
  const harnessModel = defaultModel(catalog);
  const harnessEffort = optionOf(catalog, harnessModel, EFFORT)?.values.find((value) => value.default)?.id;
  const harness: SelectionRecord = { version: 2, provider, model: harnessModel, ...(harnessEffort ? { effort: { id: harnessEffort } } : {}), options: {} };
  const layers: SelectionLayerState[] = [
    { layer: "turn_override", applied: false, note: "no turn override is set" },
    { layer: "pinned_assignment", applied: false, note: "no pinned assignment is set" },
    roleDefault
      ? { layer: "project_role", selection: roleDefault, applied: true }
      : { layer: "project_role", applied: false, note: "no project role default is set" },
    accountDefault
      ? { layer: "account_default", selection: accountDefault, applied: !roleDefault, ...(roleDefault ? { note: "a higher layer takes precedence over the account default" } : {}) }
      : { layer: "account_default", applied: false, note: "no account default is set" },
    {
      layer: "harness_default",
      selection: harness,
      applied: !roleDefault && !accountDefault,
      ...(!roleDefault && !accountDefault ? {} : { note: "a higher layer takes precedence over the harness default" }),
    },
  ];

  const selected = roleDefault ?? accountDefault ?? harness;
  const effectiveModel = selected.model || harnessModel;
  const unavailable = withheld(catalog, selected);
  const invalid = (option: string) => unavailable.find((bad) => bad.option === option)?.value;
  const options: BehaviorOption[] = [];
  const modelSent = sentValue(last, "model", false);
  options.push({
    id: "model", label: "Model",
    ...(accountDefault?.model ? { requested: accountDefault.model } : {}),
    offered: catalog.models.map((model) => model.id),
    default: harnessModel || undefined,
    sent: modelSent,
    confirmed: confirmedFor(last, readback, modelSent),
    readback, applies: "next_turn",
    invalid_saved: invalid("model"),
  });
  const reasoning = matrix.reasoning;
  if (reasoning.kind !== "none") {
    const optionId = reasoning.option_id ?? EFFORT;
    const catalogOption = optionOf(catalog, effectiveModel, optionId) ?? optionOf(catalog, effectiveModel, EFFORT);
    const declared = reasoning.values ?? [];
    let offered = declared.map((value) => value.id);
    if (offered.length === 0 && catalogOption) offered = catalogOption.values.map((value) => value.id);
    const defaultValue = reasoning.default ?? catalogOption?.values.find((value) => value.default)?.id;
    const sent = sentValue(last, optionId, true);
    options.push({
      id: optionId, label: reasoning.label.trim() === "" ? "Reasoning" : reasoning.label,
      ...(accountDefault?.effort?.id ? { requested: accountDefault.effort.id } : {}),
      offered,
      ...(defaultValue === undefined ? {} : { default: defaultValue }),
      sent,
      confirmed: confirmedFor(last, readback, sent),
      readback, applies: "next_turn",
      invalid_saved: invalid(EFFORT) ?? invalid(optionId),
    });
  }
  const covered = new Set(["model", EFFORT, ...(reasoning.option_id ? [reasoning.option_id] : [])]);
  const tier = matrix.service_tier;
  if (tier) {
    const optionId = tier.option_id ?? SERVICE_TIER;
    const catalogOption = optionOf(catalog, effectiveModel, optionId);
    const tierValues = tier.values ?? [];
    const offered = tierValues.length > 0 ? tierValues.map((value) => value.id) : catalogOption?.values.map((value) => value.id) ?? [];
    const defaultValue = tier.default ?? catalogOption?.values.find((value) => value.default)?.id;
    const sent = sentValue(last, optionId, false);
    options.push({
      id: optionId, label: tier.label.trim() === "" ? "Service tier" : tier.label,
      ...(accountDefault?.options?.[optionId] ? { requested: accountDefault.options[optionId] } : {}),
      offered,
      ...(defaultValue === undefined ? {} : { default: defaultValue }),
      sent,
      confirmed: confirmedFor(last, readback, sent),
      readback, applies: "next_turn",
      invalid_saved: invalid(optionId),
    });
    covered.add(optionId);
  }
  const candidates: { id: string; label: string; offered: string[]; default?: string }[] = [];
  for (const entry of [...(catalog.models.find((model) => model.id === effectiveModel)?.options ?? []), ...(catalog.options ?? [])]) {
    if (covered.has(entry.id) || candidates.some((known) => known.id === entry.id)) continue;
    const fallback = entry.values.find((value) => value.default)?.id;
    candidates.push({ id: entry.id, label: entry.label, offered: entry.values.map((value) => value.id), ...(fallback === undefined ? {} : { default: fallback }) });
  }
  for (const entry of candidates) {
    const sent = sentValue(last, entry.id, false);
    options.push({
      ...(accountDefault?.options?.[entry.id] ? { requested: accountDefault.options[entry.id] } : {}),
      ...entry,
      sent,
      confirmed: confirmedFor(last, readback, sent),
      readback, applies: "next_turn",
      invalid_saved: invalid(entry.id),
    });
  }
  const notes: string[] = [];
  if (!last) notes.push("No turn has been sent for this connection yet; sent and confirmed are absent.");
  if (last && readback === "unconfirmed") notes.push("This engine cannot report applied values; confirmed shows unconfirmed.");
  if (matrix.unverified) notes.push("The control claims for this runtime version are unverified.");
  if (!accountDefault) notes.push("No Orbyn-only account default is saved for this connection; the harness default applies.");
  for (const bad of unavailable) notes.push(`The saved ${bad.option} \`${bad.value}\` is not offered; choose a replacement before sending.`);
  return {
    engine: engineRequested,
    ...(account ? { account } : {}),
    ...(effectiveModel ? { model: effectiveModel } : {}),
    options,
    ...(unavailable.length > 0 ? { saved_unavailable: unavailable } : {}),
    selection: selected,
    generation: generationOf(accountDefault),
    layers,
    readback,
    applies: "next_turn",
    notes,
  };
}

function unsupportedOption(message: string): MockResponse {
  return err(422, "unsupported_option", message);
}

function validateSelection(catalog: EngineModels, selection: ModelSelection): MockResponse | null {
  if (!authoritative(catalog)) return null;
  const model = selection.model || defaultModel(catalog);
  const chosen = catalog.models.find((entry) => entry.id === model);
  if (selection.model && !chosen) return unsupportedOption(`${selection.model} is not in this engine's model list. Choose an offered model, or add it as a custom model.`);
  const label = chosen?.label ?? model;
  if (selection.effort && selection.effort !== "default") {
    const option = optionOf(catalog, model, EFFORT);
    if (!option) return unsupportedOption(`${label} has no effort setting.`);
    if (!option.values.some((value) => value.id === selection.effort)) {
      return unsupportedOption(`${label} does not offer ${selection.effort} for ${option.label}. It offers: ${option.values.map((value) => value.id).join(", ")}.`);
    }
  }
  for (const [id, value] of Object.entries(selection.options ?? {})) {
    const option = optionOf(catalog, model, id);
    if (!option) return unsupportedOption(`${label} has no ${id} setting.`);
    if (!option.values.some((known) => known.id === value)) {
      return unsupportedOption(`${label} does not offer ${value} for ${option.label}. It offers: ${option.values.map((known) => known.id).join(", ")}.`);
    }
  }
  return null;
}

function stale(current: string): MockResponse {
  return err(409, "model_generation_stale", "The saved model choice changed since it was read. Reload the behavior settings and try again.", { current_generation: current });
}

function handleBehaviorWrite(ctx: MockContext, engineId: string, data: Record<string, unknown>): MockResponse {
  const body = data as unknown as SetProviderBehavior;
  const account = typeof body.account === "string" && body.account.trim() !== "" ? body.account.trim() : undefined;
  if (!ctx.engines.some((entry) => entry.id === engineId) && !ctx.engines.some((entry) => entry.instance_of === engineId)) return err(404, "not_found", `Provider ${engineId} was not found.`);
  const target = account ?? engineId;
  const family = familyOf(ctx, target);
  const provider = ctx.engines.find((entry) => entry.id === target)?.instance_of ?? engineId;
  const state = ensureState(ctx);
  const previous = state.accountDefaults.get(target);
  const current = generationOf(previous);
  if (state.staleNext) {
    state.staleNext = false;
    return stale("sha256:changed");
  }
  if (typeof body.expected_generation === "string" && body.expected_generation !== current) return stale(current);
  const catalog = catalogFor(ctx, target, family);
  const persisted = previous ? selectionOf(previous) : {};
  const rawModel = typeof body.model === "string" ? body.model.trim() : undefined;
  const model = rawModel === undefined ? (persisted.model ?? "") : (rawModel === "" || rawModel.toLowerCase() === "default" ? "" : rawModel);
  const modelChanged = model !== (persisted.model ?? "");
  let effort: string | undefined;
  if (body.effort !== undefined) {
    const raw = String(body.effort).trim();
    effort = raw === "" || raw.toLowerCase() === "default" ? undefined : raw;
  } else effort = modelChanged ? undefined : persisted.effort;
  let options: Record<string, string>;
  if (body.options !== undefined) {
    if (body.options === null || typeof body.options !== "object" || Array.isArray(body.options)) return err(400, "invalid_input", "Options must be a map of option id to value.");
    options = {};
    for (const [rawKey, rawValue] of Object.entries(body.options as Record<string, unknown>)) {
      const key = rawKey.trim();
      const value = String(rawValue ?? "").trim();
      if (key === "") return err(400, "invalid_input", "An option id cannot be empty.");
      if (key === EFFORT) return err(400, "invalid_input", "Use `effort` for the effort setting.");
      if (value !== "") options[key] = value;
    }
  } else options = modelChanged ? {} : { ...(persisted.options ?? {}) };
  const next: ModelSelection = { ...(model !== "" ? { model } : {}), ...(effort ? { effort } : {}), options };
  const invalid = validateSelection(catalog, next);
  if (invalid) return invalid;
  const record = recordOf(provider, next);
  state.accountDefaults.set(target, record);
  const requested = selectionOf(record);
  return { status: 200, body: { selection: record, requested, sent: requested, generation: generationOf(record) } satisfies BehaviorWriteResult };
}

function projectRoles(state: BehaviorState, projectId: string): Record<string, SelectionRecord> {
  return state.roleDefaults.get(projectId) ?? {};
}

function handleRoleDefaults(ctx: MockContext, method: string, seg: string[], data: Record<string, unknown>): MockResponse | null {
  // /api/projects/{project}/behavior/role-defaults[/{role}]
  if (seg[1] !== "projects" || seg[3] !== "behavior" || seg[4] !== "role-defaults") return null;
  const projectId = seg[2] ?? "";
  if (!ctx.projects.some((project) => project.id === projectId)) return err(404, "not_found", "Project not found.");
  const state = ensureState(ctx);
  const role = seg[5];
  if (method === "GET" && role === undefined) return { status: 200, body: { project_id: projectId, roles: clone(projectRoles(state, projectId)) } };
  if (role !== undefined && !ROLE.test(role)) return err(400, "invalid_input", "A role is lowercase letters, digits, - or _, at most 32 characters.");
  if (method === "PUT" && role !== undefined) {
    const selection = (data.selection ?? {}) as SelectionRecord;
    if (!selection || typeof selection !== "object" || selection.version !== 2) return err(400, "invalid_input", "A selection record must be version 2.");
    const provider = typeof selection.provider === "string" ? selection.provider.trim() : "";
    if (provider === "") return err(400, "invalid_input", "A project role default names its provider.");
    if (!ctx.engines.some((entry) => entry.id === provider || entry.instance_of === provider)) return err(404, "not_found", `Provider ${provider} was not found.`);
    const catalog = catalogFor(ctx, provider, familyOf(ctx, provider));
    const invalid = validateSelection(catalog, selectionOf(selection));
    if (invalid) return invalid;
    const roles = { ...projectRoles(state, projectId), [role]: clone(selection) };
    state.roleDefaults.set(projectId, roles);
    return { status: 200, body: { project_id: projectId, roles: clone(roles) } };
  }
  if (method === "DELETE" && role !== undefined) {
    const roles = { ...projectRoles(state, projectId) };
    delete roles[role];
    if (Object.keys(roles).length === 0) state.roleDefaults.delete(projectId); else state.roleDefaults.set(projectId, roles);
    return { status: 200, body: { project_id: projectId, roles: clone(roles) } };
  }
  return null;
}

/** Handles W10 behavior read/write/clear and project role-default routes for the dev mock and tests. */
export function handleProviderBehaviorRoutes(ctx: MockContext, method: string, seg: string[], query: URLSearchParams, data: Record<string, unknown>): MockResponse | null {
  if (seg[1] === "projects") return handleRoleDefaults(ctx, method, seg, data);
  if (seg[1] !== "engines" || !seg[2]) return null;
  const engineId = seg[2];
  if (seg[3] !== "behavior") return null;
  if (seg.length === 4 && method === "GET") {
    const account = query.get("account") ?? undefined;
    const project = query.get("project_id") ?? undefined;
    const role = query.get("role") ?? undefined;
    if (!ctx.engines.some((entry) => entry.id === engineId) && !ctx.engines.some((entry) => entry.instance_of === engineId)) {
      return err(404, "not_found", `Provider ${engineId} was not found.`);
    }
    if (account && !ctx.engines.some((entry) => entry.id === account)) return err(404, "not_found", `Provider instance ${account} was not found.`);
    const target = account ?? engineId;
    const policy = nativePolicyFor(ctx.scenario, familyOf(ctx, target), project);
    const view = behaviorView(ctx, engineId, account, project, role);
    return { status: 200, body: policy === undefined ? view : { ...view, native_policy: policy } };
  }
  if (seg.length === 4 && method === "PUT") return handleBehaviorWrite(ctx, engineId, data);
  if (seg.length === 4 && method === "DELETE") {
    const account = query.get("account") ?? undefined;
    const target = account ?? engineId;
    if (!ctx.engines.some((entry) => entry.id === target) && !ctx.engines.some((entry) => entry.instance_of === engineId)) return err(404, "not_found", `Provider ${engineId} was not found.`);
    ensureState(ctx).accountDefaults.delete(target);
    return { status: 200, body: { cleared: true } };
  }
  return null;
}
