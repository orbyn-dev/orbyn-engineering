/** Shared data for Settings → Providers: one readiness record per engine, one capability matrix, model lists and usage. */
import { useCallback, useEffect, useState } from "react";
import { create } from "zustand";
import type { EngineModels, EngineStatus, Wired } from "../../../api/types";
import type { EngineControlMatrix } from "../../../generated/EngineControlMatrix";
import type { EngineControlMatrixEntry } from "../../../generated/EngineControlMatrixEntry";
import type { ProviderReadiness } from "../../../generated/ProviderReadiness";
import type { ReadinessAction } from "../../../generated/ReadinessAction";
import type { ReadinessStage } from "../../../generated/ReadinessStage";
import type { ReadinessStep } from "../../../generated/ReadinessStep";
import { useAsync, toFailure } from "../../../lib/useAsync";
import { effortOption } from "../../../product/state/modelStore";
import { useWorkspace } from "../../../product/state/workspace";
import { api, engineCapabilities, engineReadiness } from "../api";

export type ReadinessRecord = Wired<ProviderReadiness>;
export type MatrixEntry = EngineControlMatrixEntry;

/** The six priority harnesses the frames list, in order. */
export const PRIORITY_PROVIDERS = [
  { id: "codex", name: "Codex", kind: "External CLI" },
  { id: "claude", name: "Claude Code", kind: "External CLI" },
  { id: "pi", name: "Pi", kind: "External CLI" },
  { id: "deepseek", name: "DeepSeek Harness", kind: "Bundled runtime" },
  { id: "antigravity", name: "Antigravity", kind: "External CLI" },
  { id: "opencode", name: "OpenCode", kind: "External server" },
] as const;

export const PROVIDER_TABS = ["Runtime", "Connections", "Models", "Behavior", "Config", "Usage"] as const;
export type ProviderTab = (typeof PROVIDER_TABS)[number];
export const LIMITED_TABS: readonly ProviderTab[] = ["Runtime", "Connections", "Usage"];

export const STEP_LABELS: Record<ReadinessStep, string> = {
  runtime_installed: "Installed",
  runtime_reachable: "Reachable",
  authenticated: "Authenticated",
  model_available: "Model available",
  session_startable: "Able to start a session",
};
export const STEP_ORDER: readonly ReadinessStep[] = [
  "runtime_installed", "runtime_reachable", "authenticated", "model_available", "session_startable",
];

export function familyOf(engine: Pick<EngineStatus, "id" | "instance_of">): string {
  return engine.instance_of ?? engine.id;
}

export function priorityFamilyOf(engine: Pick<EngineStatus, "id" | "instance_of">): string | null {
  const family = familyOf(engine);
  return PRIORITY_PROVIDERS.some((entry) => entry.id === family) ? family : null;
}

/** Base engine for one priority family (instances are accounts of it). */
export function baseEngineFor(engines: readonly EngineStatus[], family: string): EngineStatus | null {
  return engines.find((engine) => engine.id === family) ?? engines.find((engine) => engine.instance_of === family) ?? null;
}

export function instancesOf(engines: readonly EngineStatus[], family: string): EngineStatus[] {
  return engines.filter((engine) => engine.instance_of === family);
}

/** Known first-class families outside the priority six that keep a page of their own; unknown adapters are "custom". */
const KNOWN_LIMITED_FAMILIES = new Set([
  "gemini", "copilot", "cursor", "kiro", "muse", "fx", "cline", "grok", "glm", "devin", "kimi", "kilo", "hermes", "omp",
  "mistral-vibe", "commandcode", "droid", "openbot", "aider", "goose", "codex-native",
]);

export function isCustomAdapter(engine: EngineStatus): boolean {
  const family = familyOf(engine);
  if (priorityFamilyOf(engine)) return false;
  if (family === "acp" || family === "_local_acp" || engine.id.startsWith("_local_acp")) return true;
  return !KNOWN_LIMITED_FAMILIES.has(family);
}

export function priorityDisplays(engine: EngineStatus): { title: string; kind: string } {
  const family = priorityFamilyOf(engine);
  if (family) {
    const found = PRIORITY_PROVIDERS.find((entry) => entry.id === family)!;
    return { title: found.name, kind: found.kind };
  }
  if (engine.tier === "native") return { title: engine.name, kind: "External CLI" };
  if (engine.tier === "acp") return { title: engine.name, kind: "External ACP" };
  return { title: engine.name, kind: engine.tier === "terminal" ? "Terminal" : "External service" };
}

/** A two-letter mark like the frames: DSH, AG, CX, CC, PI, OC, AC. */
export function providerInitials(engine: Pick<EngineStatus, "id" | "name" | "instance_of">): string {
  const family = familyOf(engine);
  const marks: Record<string, string> = { deepseek: "DSH", antigravity: "AG", codex: "CX", claude: "CC", pi: "PI", opencode: "OC", gemini: "GM", cursor: "CU" };
  if (marks[family]) return marks[family];
  const letters = (engine.name.match(/[A-Za-z0-9]/g) ?? []).slice(0, 2).join("").toUpperCase();
  return letters || "AC";
}

export function shortenHome(path: string): string {
  return path.replace(/^\/(?:Users|home)\/[^/]+/, "~");
}

export function formatProbeTime(iso: string | null | undefined): string {
  if (!iso) return "—";
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return "—";
  return at.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false });
}

/** "2 min ago" only when the probe time is plausible against this clock; tests keep fixed fixture clocks. */
export function relativeFrom(iso: string | null | undefined): string | null {
  if (!iso) return null;
  const diff = Date.now() - Date.parse(iso);
  if (!Number.isFinite(diff) || diff < -60_000 || diff >= 24 * 3_600_000) return null;
  const minutes = Math.floor(diff / 60_000);
  if (minutes < 1) return "just now";
  if (minutes < 60) return `${minutes} min ago`;
  return `${Math.floor(minutes / 60)} h ago`;
}

export function formatTokens(value: number): string {
  return new Intl.NumberFormat("en-AU").format(value);
}

const CURRENCY_SYMBOLS: Record<string, string> = { USD: "$", AUD: "A$", EUR: "€", GBP: "£", NZD: "NZ$", CAD: "C$" };
export function formatMoney(value: number, currency: string | null): string {
  const symbol = currency ? CURRENCY_SYMBOLS[currency] ?? `${currency} ` : "$";
  return `${symbol}${value.toFixed(4)}`;
}

/** The default model and its advertised reasoning default for the index and account rows. */
export function defaultModelSummary(engine: EngineStatus, models: EngineModels | null): { main: string; small: string } {
  if (!models) return { main: "—", small: "Models not read yet" };
  const list = models.models;
  const chosen = list.find((model) => model.is_default) ?? list[0];
  if (!chosen) return { main: "—", small: "No models" };
  if (models.fallback) return { main: chosen.label, small: "Default only · unverified" };
  const option = effortOption(chosen);
  const value = option?.values.find((entry) => entry.default) ?? null;
  if (!option || !value) return { main: chosen.label, small: "No advertised effort" };
  const effort = `${option.label} ${value.label}`;
  return { main: chosen.label, small: familyOf(engine) === "codex" ? `${effort} (advertised)` : effort };
}

export function authText(engine: EngineStatus | null, record: ReadinessRecord | null): string {
  const account = record?.account ?? engine?.account ?? null;
  switch (engine?.auth) {
    case "logged_in": return account ? `Signed in · ${account}` : "Signed in";
    case "logged_out": return "Sign in required";
    case "not_applicable": return "Sign-in not required";
    case "unknown":
    default: return account ? `Signed in · ${account}` : "Sign-in unknown";
  }
}

export function engineSignature(engine: EngineStatus): string {
  return [
    engine.id, engine.instance_of ?? "", engine.path ?? "", engine.version ?? "", engine.auth, engine.account ?? "",
    engine.problem ?? "", engine.start_issue?.message ?? "", engine.compatibility?.status ?? "",
    engine.installed ? "1" : "0", engine.tier,
  ].join("|");
}

/** Shared readiness cache: one record per engine, one in-flight probe per engine, late answers for an old account dropped. */
interface ReadinessStoreState {
  records: Record<string, ReadinessRecord>;
  signatures: Record<string, string>;
  errors: Record<string, string | null>;
  checking: Record<string, boolean>;
  read(engine: string, signature: string, refresh?: boolean): Promise<ReadinessRecord | null>;
}
const inflightReadiness = new Map<string, { signature: string; promise: Promise<ReadinessRecord | null> }>();
const without = <T,>(map: Record<string, T>, key: string): Record<string, T> => {
  const next = { ...map };
  delete next[key];
  return next;
};

export const useReadinessStore = create<ReadinessStoreState>((set, get) => ({
  records: {},
  signatures: {},
  errors: {},
  checking: {},
  async read(engine, signature, refresh = false) {
    if (get().signatures[engine] !== signature) {
      set((state) => ({
        signatures: { ...state.signatures, [engine]: signature },
        records: without(state.records, engine),
        errors: { ...state.errors, [engine]: null },
      }));
    }
    const running = inflightReadiness.get(engine);
    if (running && running.signature === signature) return running.promise;
    if (!refresh && get().records[engine]) return get().records[engine] ?? null;
    set((state) => ({ checking: { ...state.checking, [engine]: true }, errors: { ...state.errors, [engine]: null } }));
    let promise: Promise<ReadinessRecord | null>;
    promise = engineReadiness(engine, refresh).then(
      (record) => {
        if (get().signatures[engine] === signature) set((state) => ({ records: { ...state.records, [engine]: record } }));
        return record;
      },
      (failure: unknown) => {
        if (get().signatures[engine] === signature) set((state) => ({ errors: { ...state.errors, [engine]: toFailure(failure).message } }));
        return null;
      },
    ).finally(() => {
      if (inflightReadiness.get(engine)?.promise === promise) inflightReadiness.delete(engine);
      set((state) => ({ checking: { ...state.checking, [engine]: false } }));
    });
    inflightReadiness.set(engine, { signature, promise });
    return promise;
  },
}));

export function useReadiness(engine: EngineStatus | null) {
  const signature = engine ? engineSignature(engine) : "";
  const record = useReadinessStore((state) => (engine && state.signatures[engine.id] === signature ? state.records[engine.id] ?? null : null));
  const checking = useReadinessStore((state) => (engine ? state.checking[engine.id] === true : false));
  const error = useReadinessStore((state) => (engine && state.signatures[engine.id] === signature ? state.errors[engine.id] ?? null : null));
  const read = useReadinessStore((state) => state.read);
  const id = engine?.id ?? null;
  useEffect(() => {
    if (id && signature) void read(id, signature, false);
  }, [id, signature, read]);
  const refresh = useCallback(() => (id ? read(id, signature, true) : Promise.resolve(null)), [id, signature, read]);
  return { record, checking, error, refresh };
}

/** Recheck one provider: refresh engine statuses, then ask the ledger for a fresh probe. */
export async function recheckProvider(engineId: string): Promise<void> {
  await useWorkspace.getState().refreshEngines();
  const latest = useWorkspace.getState().engines?.find((entry) => entry.id === engineId);
  if (!latest) return;
  await useReadinessStore.getState().read(latest.id, engineSignature(latest), true);
}

/** Recheck every provider once (one probe per engine; shared by the index and the provider page). */
export async function recheckAllProviders(engines: readonly EngineStatus[]): Promise<void> {
  await useWorkspace.getState().refreshEngines();
  const latest = useWorkspace.getState().engines ?? engines;
  await Promise.all(latest.map((engine) => useReadinessStore.getState().read(engine.id, engineSignature(engine), true)));
}

// ---------------------------------------------------------------- capability matrix (static per service)

let capabilityCache: EngineControlMatrix | null = null;
let capabilityLoad: Promise<EngineControlMatrix> | null = null;
export function resetCapabilityCache(): void {
  capabilityCache = null;
  capabilityLoad = null;
}

export function useCapabilitiesMatrix() {
  const [state, setState] = useState<{ data: EngineControlMatrix | null; error: string | null; loading: boolean }>(() => ({
    data: capabilityCache, error: null, loading: capabilityCache === null,
  }));
  useEffect(() => {
    if (capabilityCache) {
      setState({ data: capabilityCache, error: null, loading: false });
      return;
    }
    let active = true;
    if (!capabilityLoad) {
      capabilityLoad = engineCapabilities().then(
        (value) => { capabilityCache = value; return value; },
        (failure: unknown) => { capabilityLoad = null; throw failure; },
      );
    }
    capabilityLoad.then(
      (value) => { if (active) setState({ data: value, error: null, loading: false }); },
      (failure: unknown) => { if (active) setState({ data: null, error: toFailure(failure).message, loading: false }); },
    );
    return () => { active = false; };
  }, []);
  return state;
}

export function matrixEntry(matrix: EngineControlMatrix | null, engine: Pick<EngineStatus, "id" | "instance_of"> | null): MatrixEntry | null {
  if (!matrix || !engine) return null;
  const family = familyOf(engine);
  return matrix.entries.find((entry) => entry.engine === engine.id)
    ?? matrix.entries.find((entry) => entry.engine === family)
    ?? null;
}

// ---------------------------------------------------------------- usage (existing endpoints; four readings stay separate)

export interface ProviderUsageData {
  windowLabel: string;
  deviceName: string | null;
  scannedAt: string;
  measuredTokens: number | null;
  cacheHitPct: number | null;
  unknownTokens: number;
  unpricedTokens: number;
  modelNames: string[];
  reportedCost: number | null;
  estimatedCost: number | null;
  reportedCurrency: string | null;
  estimatedCurrency: string | null;
  coverage: string[];
  limits: { windows: { label: string; used_percent: number; resets_at: string | null }[]; plan: string | null; checkedAt: string; retained: boolean } | null;
  limitsReason: string | null;
}

const monthDay = (iso: string) => new Date(iso).toLocaleDateString("en-AU", { day: "numeric", month: "short" });

export function useProviderUsage(engine: EngineStatus | null, enabled: boolean) {
  const family = engine ? familyOf(engine) : "";
  const state = useAsync<ProviderUsageData>(
    `provider-usage:${engine?.id ?? "none"}:${family}`,
    async (signal) => {
      if (!engine) throw new Error("No provider selected.");
      const all = await api.usage(7, signal);
      const self = all.devices?.find((device) => device.is_self);
      const report = self && all.selected_device !== self.device_id ? await api.usage(7, signal, self.device_id) : all;
      const row = report.engines.find((entry) => entry.engine === engine.id) ?? report.engines.find((entry) => entry.engine === family);
      let tokenTotal = 0; let input = 0; let cacheRead = 0; let cacheWrite = 0; let unpriced = 0;
      for (const model of row?.models ?? []) {
        input += model.input_tokens;
        cacheRead += model.cache_read_tokens;
        cacheWrite += model.cache_write_tokens;
        tokenTotal += model.input_tokens + model.output_tokens + model.cache_read_tokens + model.cache_write_tokens;
        unpriced += model.unpriced_tokens;
      }
      const denominator = input + cacheRead + cacheWrite;
      const limits = await api.limits(false, signal).catch(() => null);
      const own = limits?.engines.find((entry) => entry.engine === engine.id) ?? limits?.engines.find((entry) => entry.engine === family) ?? null;
      const unavailable = limits?.unavailable.find((entry) => entry.engine === engine.id || entry.engine === family) ?? null;
      return {
        windowLabel: row?.days?.length ? `${monthDay(row.days[0]!.date)} – ${monthDay(row.days.at(-1)!.date)}` : "Last 7 days",
        deviceName: report.devices?.find((device) => device.device_id === report.selected_device)?.device_name ?? null,
        scannedAt: report.scanned_at,
        measuredTokens: row && row.models.length > 0 ? tokenTotal : null,
        cacheHitPct: denominator > 0 ? Math.round((cacheRead / denominator) * 100) : null,
        unknownTokens: row?.unknown_tokens ?? 0,
        unpricedTokens: unpriced,
        modelNames: (row?.models ?? []).map((model) => model.model ?? "Unknown model"),
        reportedCost: row?.reported_cost ?? null,
        estimatedCost: row?.estimated_cost ?? null,
        reportedCurrency: row?.reported_currency ?? null,
        estimatedCurrency: row?.cost_currency ?? null,
        coverage: row?.coverage ?? [],
        limits: own ? {
          windows: own.windows.map((entry) => ({ label: entry.label, used_percent: entry.used_percent, resets_at: entry.resets_at })),
          plan: own.plan,
          checkedAt: own.checked_at,
          retained: own.retained_last_good === true,
        } : null,
        limitsReason: unavailable?.reason ?? (limits ? "No limit report for this provider." : "Limits could not be read."),
      };
    },
    { keep: true, enabled: enabled && engine !== null },
  );
  return { ...state, refresh: state.reloadNow };
}

/** Stored secret key names for one named account; values are write-only and never returned. */
export function useInstanceSecretKeys(id: string | null) {
  const [state, setState] = useState<{ keys: string[]; available: boolean; loading: boolean }>({
    keys: [], available: true, loading: id !== null,
  });
  useEffect(() => {
    if (!id) { setState({ keys: [], available: true, loading: false }); return; }
    const controller = new AbortController();
    setState({ keys: [], available: true, loading: true });
    api.instanceSecretKeys(id, controller.signal).then(
      (answer) => { if (!controller.signal.aborted) setState({ keys: answer.keys, available: answer.available, loading: false }); },
      () => { if (!controller.signal.aborted) setState({ keys: [], available: false, loading: false }); },
    );
    return () => controller.abort();
  }, [id]);
  return state;
}

/** Test hook: clear the module caches between mock scenarios. */
export function resetProviderWorkspaceCache(): void {
  resetCapabilityCache();
  inflightReadiness.clear();
  useReadinessStore.setState({ records: {}, signatures: {}, errors: {}, checking: {} });
}

export const readinessActionText: Record<ReadinessAction, string> = {
  locate_executable: "Locate executable",
  sign_in: "Sign in",
  refresh_models: "Refresh models",
  recheck: "Recheck",
  repair: "Repair Orbyn",
};

export function stageOf(record: ReadinessRecord | null, step: ReadinessStep): ReadinessStage | null {
  return record?.stages.find((stage) => stage.step === step) ?? null;
}

export function readinessStagePlan(record: ReadinessRecord | null): ReadinessStage[] {
  return STEP_ORDER.map((step) => stageOf(record, step) ?? { step, status: "not_checked" as const });
}

export type StatusTone = "good" | "wait" | "bad" | "muted";
export interface ProviderStatus {
  label: string;
  tone: StatusTone;
  /** The first failing step when the record names one, already formatted for copy. */
  failing?: string;
  failingNote?: string;
}

/** The status pill and first-failing copy used by the index, the provider head and the shared record. */
export function readinessStatus(record: ReadinessRecord | null, options: {
  limited: boolean;
  loading?: boolean;
  error?: boolean;
  offline?: boolean;
  engine?: EngineStatus | null;
}): ProviderStatus {
  const first = record?.first_failing_step;
  const stage = first ? stageOf(record, first) : null;
  const failing = stage ? STEP_LABELS[stage.step] : undefined;
  if (options.limited) {
    if (options.loading && !record) return { label: "Checking…", tone: "muted" };
    const failedRuntime = first === "runtime_installed" || first === "runtime_reachable";
    return failedRuntime && stage?.status === "failed"
      ? { label: "Not ready", tone: "bad", failing }
      : { label: "Limited", tone: "wait", ...(failing ? { failing } : {}) };
  }
  if (options.offline) {
    return record
      ? { label: "Offline · last known", tone: "wait", ...(failing ? { failing } : {}) }
      : { label: "Offline", tone: "wait" };
  }
  if (options.loading && !record) return { label: "Checking…", tone: "muted" };
  if (!record) {
    if (options.error) return { label: "Check failed", tone: "bad" };
    return { label: "Unknown", tone: "muted" };
  }
  if (!first) return { label: "Ready", tone: "good" };
  const failed = readinessStagePlan(record).filter((entry) => entry.status === "failed");
  const firstStatus = stage?.status ?? "unknown";
  if (firstStatus === "failed" && (first === "runtime_installed" || first === "runtime_reachable")) {
    return { label: "Not ready", tone: "bad", failing };
  }
  if (failed.length === 0 && first === "session_startable") {
    const earlier = readinessStagePlan(record).slice(0, 4).every((entry) => entry.status === "ready");
    if (earlier) return { label: "Ready · session unverified", tone: "good", failing, failingNote: "not verified yet" };
  }
  return { label: "Installed · not usable", tone: "wait", ...(failing ? { failing } : {}) };
}

/** Actions shown at the first failing step. Sign in is dropped where the adapter has no login; Locate stays for external adapters. */
export function displayedActions(record: ReadinessRecord | null, engine: EngineStatus | null, limited: boolean): ReadinessAction[] {
  if (!record) return ["recheck"];
  const source = record.runtime.source;
  const actions = new Set<ReadinessAction>(record.actions);
  if (limited) {
    actions.delete("sign_in");
    actions.delete("refresh_models");
    if (source === "external") actions.add("locate_executable");
    actions.add("recheck");
  }
  if (source === "bundled") actions.delete("locate_executable");
  if (!engine?.sign_in_command && !["claude", "codex", "antigravity"].includes(engine ? familyOf(engine) : "")) {
    actions.delete("sign_in");
  }
  return (["repair", "sign_in", "refresh_models", "locate_executable", "recheck"] as const).filter((action) => actions.has(action));
}
