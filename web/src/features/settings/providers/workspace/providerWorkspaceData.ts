/** Shared data for Settings → Providers: the shared readiness record (W2's hook), model lists and formatted facts. */
import { useEffect, useRef, useState } from "react";
import type { EngineModels, EngineStatus } from "../../../../api/types";
import { clientPlatform, isMacPlatform } from "../../../../lib/platform";
import type { EngineControlMatrixEntry } from "../../../../generated/EngineControlMatrixEntry";
import type { ProviderInstanceBinding } from "../../../../generated/ProviderInstanceBinding";
import type { ProviderReadiness } from "../../../../generated/ProviderReadiness";
import type { ReadinessAction } from "../../../../generated/ReadinessAction";
import type { ReadinessStage } from "../../../../generated/ReadinessStage";
import type { ReadinessStep } from "../../../../generated/ReadinessStep";
import { useAsync } from "../../../../lib/useAsync";
import { effortOption } from "../../../../product/state/modelStore";
import { isOrbynHarnessEngine, ORBYN_HARNESS_ENGINE_ID } from "../../../../product/engines/harnessModel";
import { sessionUnverified, useEngineCapabilities, useEngineReadiness } from "../../../../product/engines/readiness";
import { api } from "../../api";

const HOST_OS_TEXT: Record<string, string> = { macos: "this Mac", windows: "this Windows PC", linux: "this Linux machine" };

function clientHostOs(): string {
  const platform = clientPlatform();
  return isMacPlatform(platform) ? "macos" : /win/i.test(platform) ? "windows" : /linux/i.test(platform) ? "linux" : "";
}

/** The computer running the service, as this page names it. */
export function useHostOsText(): string {
  const info = useAsync("environment-identity", (signal) => api.info(signal));
  return HOST_OS_TEXT[info.data?.platform ?? ""] ?? HOST_OS_TEXT[clientHostOs()] ?? "this computer";
}

export const localServiceOnLabel = (os: string) => `Local service on ${os}`;
export const localServiceHostLabel = (os: string) => `Local service · ${os}`;

export type ReadinessRecord = ProviderReadiness;
export type MatrixEntry = EngineControlMatrixEntry;

/** The six priority harnesses the frames list, in order. */
export const PRIORITY_PROVIDERS = [
  { id: "codex", name: "Codex", kind: "External CLI" },
  { id: "claude", name: "Claude Code", kind: "External CLI" },
  { id: "pi", name: "Pi", kind: "External CLI" },
  { id: "deepseek", name: "DeepSeek Harness", kind: "External CLI" },
  { id: "antigravity", name: "Antigravity", kind: "External CLI" },
  { id: "opencode", name: "OpenCode", kind: "External server" },
] as const;

export const PROVIDER_TABS = ["Account & Connection", "Models", "Advanced"] as const;
export type ProviderTab = (typeof PROVIDER_TABS)[number];
export const LIMITED_TABS: readonly ProviderTab[] = ["Account & Connection", "Advanced"];
export const TAB_SLUGS: Record<ProviderTab, string> = {
  "Account & Connection": "account-connection",
  Models: "models",
  Advanced: "advanced",
};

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

/** True for Orbyn's built-in Rust harness, which lives in Settings › Orbyn Harness rather than external CLIs. */
export function isBuiltinHarness(engine: Pick<EngineStatus, "id" | "instance_of">): boolean {
  return isOrbynHarnessEngine(familyOf(engine));
}

export { ORBYN_HARNESS_ENGINE_ID };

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

/** Human display label for a provider instance, stripping the `Provider · ` prefix instead of falling back to raw IDs. */
export function instanceLabel(engine: Pick<EngineStatus, "id" | "name" | "instance_of">): string {
  const split = engine.name.indexOf(" · ");
  if (split >= 0) {
    const suffix = engine.name.slice(split + 3).trim();
    if (suffix) return suffix;
  }
  return engine.name || engine.id;
}

/** Known families outside the priority six that keep a page of their own; unknown adapters are "custom". */
const KNOWN_LIMITED_FAMILIES = new Set([
  "gemini", "copilot", "cursor", "kiro", "muse", "fx", "cline", "grok", "glm", "devin", "kimi", "kilo", "hermes", "omp",
  "mistral-vibe", "commandcode", "droid", "openbot", "aider", "goose",
]);

export function isCustomAdapter(engine: EngineStatus): boolean {
  if (isBuiltinHarness(engine)) return false;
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

/** The default model and its reasoning default for the index and account rows. */
export function defaultModelSummary(_engine: EngineStatus, models: EngineModels | null): { main: string; small: string } {
  if (!models) return { main: "—", small: "Models not read yet" };
  const list = models.models;
  const chosen = list.find((model) => model.is_default) ?? list[0];
  if (!chosen) return { main: "—", small: "No models" };
  if (models.fallback) return { main: chosen.label, small: "Default only · unverified" };
  const option = effortOption(chosen);
  const value = option?.values.find((entry) => entry.default) ?? null;
  if (!option || !value) return { main: chosen.label, small: "" };
  return { main: chosen.label, small: `${option.label} ${value.label}` };
}

export function authRequired(engine?: EngineStatus | null): string {
  return engine && familyOf(engine) === "deepseek" ? "API key required" : "Sign in required";
}

export function authText(engine: EngineStatus | null, record: ReadinessRecord | null): string {
  const account = record?.account ?? engine?.account ?? null;
  const isDeepSeek = engine !== null && familyOf(engine) === "deepseek" && !engine.instance_of;
  switch (engine?.auth) {
    case "logged_in": return account ? `Signed in · ${account}` : isDeepSeek ? "Connected" : "Signed in";
    case "logged_out": return authRequired(engine);
    case "not_applicable": return "Sign-in not required";
    case "unknown":
    default: return account ? `Signed in · ${account}` : "Sign-in unknown";
  }
}

/** Account/auth/runtime facts that change the meaning of an old readiness record. */
export function engineSignature(engine: EngineStatus): string {
  return [
    engine.id, engine.instance_of ?? "", engine.path ?? "", engine.version ?? "", engine.auth, engine.account ?? "",
    engine.problem ?? "", engine.start_issue?.message ?? "", engine.compatibility?.status ?? "",
    engine.installed ? "1" : "0", engine.tier,
  ].join("|");
}

/**
 * W2's shared readiness hook for one engine: the same record, in-flight probe and cache Crew setup and
 * the chat pickers use. A changed account/runtime signature (sign-in, new path, version) or a Recheck
 * epoch asks for a fresh probe; a record from before an account change is not reused.
 */
export function useReadiness(engine: EngineStatus | null, epoch = 0) {
  const state = useEngineReadiness(engine?.id ?? null);
  const signature = engine ? engineSignature(engine) : "";
  const lastSignature = useRef(signature);
  const lastEpoch = useRef(epoch);
  const { refresh } = state;
  const [staleEngine, setStaleEngine] = useState<string | null>(null);
  useEffect(() => {
    const changed = lastSignature.current !== signature;
    const asked = lastEpoch.current !== epoch;
    lastSignature.current = signature;
    lastEpoch.current = epoch;
    if (!engine) {
      setStaleEngine(null);
      return;
    }
    if (changed) {
      setStaleEngine(engine.id);
      refresh();
    } else if (asked) {
      refresh();
    }
  }, [engine, signature, epoch, refresh]);
  useEffect(() => {
    if (staleEngine !== null && !state.loading) setStaleEngine(null);
  }, [staleEngine, state.loading]);
  return {
    record: engine && staleEngine === engine.id ? null : state.readiness,
    checking: state.loading,
    error: state.error,
    refresh,
  };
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

/** The persisted endpoint binding and saved credential names for one connection; refetched when its endpoint changes. */
export function useInstanceBinding(id: string | null, endpointKey: string) {
  return useAsync<ProviderInstanceBinding>(
    `provider-instance-binding:${id ?? "none"}:${endpointKey}`,
    (signal) => api.providerInstanceBinding(id ?? "", signal),
    { enabled: id !== null, fresh: true },
  );
}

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
  if (sessionUnverified(record)) return { label: "Ready", tone: "good", failing, failingNote: "not verified yet" };
  const failed = readinessStagePlan(record).filter((entry) => entry.status === "failed");
  const firstStatus = stage?.status ?? "unknown";
  if (firstStatus === "failed" && (first === "runtime_installed" || first === "runtime_reachable")) {
    return { label: "Not ready", tone: "bad", failing };
  }
  if (failed.length === 0 && first === "session_startable") {
    const earlier = readinessStagePlan(record).slice(0, 4).every((entry) => entry.status === "ready");
    if (earlier) return { label: "Ready", tone: "good", failing, failingNote: "not verified yet" };
  }
  return { label: first === "authenticated" ? authRequired(options.engine) : "Not ready", tone: "wait", ...(failing ? { failing } : {}) };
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
  // External providers can pick a path whenever a step fails; a ready provider shows Locate in the Runtime callout.
  if (source === "external" && record.first_failing_step) actions.add("locate_executable");
  const family = engine ? familyOf(engine) : "";
  if (family === "deepseek" || (!engine?.sign_in_command && !["claude", "codex", "antigravity", "cursor"].includes(family))) {
    actions.delete("sign_in");
  }
  return (["sign_in", "refresh_models", "locate_executable", "recheck"] as const).filter((action) => actions.has(action));
}

export const SETUP_STEPS: readonly ReadinessStep[] = ["runtime_installed", "runtime_reachable", "authenticated"];
export type SetupAction = "sign_in" | "locate_executable" | "connections";

/** A provider whose first failing readiness step is install/executable/sign-in can be finished elsewhere and recovered by Recheck. */
export function setupFailure(record: ReadinessRecord | null, engine: EngineStatus | null, limited: boolean): { step: ReadinessStep; action: SetupAction | null } | null {
  if (!record || !engine || limited) return null;
  const step = record.first_failing_step;
  if (!step || !SETUP_STEPS.includes(step)) return null;
  const acts = displayedActions(record, engine, limited);
  if (step === "authenticated" && familyOf(engine) === "deepseek") return { step, action: "connections" };
  if (step === "authenticated") return { step, action: acts.includes("sign_in") ? "sign_in" : null };
  return { step, action: acts.includes("locate_executable") ? "locate_executable" : null };
}

export interface ProviderOpenOptions {
  tab?: ProviderTab;
  signIn?: boolean;
  /** Opens the existing Locate executable dialog on the provider page. */
  dialog?: "locate";
}

export { useEngineCapabilities };
