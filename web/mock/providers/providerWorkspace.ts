/**
 * mock-fixture: Settings → Providers workspace states (Pass 618 frames).
 * Mirrors the real capability matrix and readiness builder so the dev preview and tests exercise the same shapes:
 * five ordered stages, first failing step, role capabilities, recovery actions and runtime evidence.
 * Never shipped; production reads GET /api/engines/capabilities and GET /api/engines/{id}/readiness.
 */
import type { EngineModels, EngineStatus, JsonValue, ModelInfo, ModelOption, Wired } from "../../src/api/types.ts";
import type { ModelOptionValue } from "../../src/generated/ModelOptionValue.ts";
import type { EngineControlMatrix } from "../../src/generated/EngineControlMatrix.ts";
import type { EngineControlMatrixEntry } from "../../src/generated/EngineControlMatrixEntry.ts";
import type { ProviderReadiness } from "../../src/generated/ProviderReadiness.ts";
import type { ReadinessAction } from "../../src/generated/ReadinessAction.ts";
import type { ReadinessRoleCapabilities } from "../../src/generated/ReadinessRoleCapabilities.ts";
import type { ReadinessRuntime } from "../../src/generated/ReadinessRuntime.ts";
import type { ReadinessStage } from "../../src/generated/ReadinessStage.ts";
import type { ReadinessStageStatus } from "../../src/generated/ReadinessStageStatus.ts";
import type { ReadinessStep } from "../../src/generated/ReadinessStep.ts";
import type { ReasoningControl } from "../../src/generated/ReasoningControl.ts";
import { iso } from "../fixtures/core.ts";
import { withModelCapabilities } from "./workspaceModelCapabilities.ts";

const caps = (over: Partial<EngineStatus["capabilities"]> = {}): EngineStatus["capabilities"] => ({
  streaming: true,
  goal_control: false,
  decline_feedback: false,
  permission_modes: ["supervised", "auto_edits", "auto", "full_access"],
  approvals: true,
  resume: true,
  mcp: true,
  sandbox: true,
  managed: true,
  skill_delivery: ["prompt_bootstrap"],
  background_tasks: true,
  stop_task: true,
  steer: true,
  fork: true,
  revert: true,
  ...over,
});

type EnginePatch = Partial<EngineStatus> & Pick<EngineStatus, "id" | "name" | "tier">;
const engine = (patch: EnginePatch): EngineStatus => ({
  capabilities: caps(),
  installed: true,
  path: null,
  version: null,
  auth: "logged_in",
  installer: "unknown",
  latest: null,
  support: "tested",
  update_command: null,
  manual_hint: null,
  sign_in_command: null,
  updating: false,
  problem: null,
  ...patch,
});

const level = (id: string, label: string, isDefault = false): ModelOptionValue => ({ id, label, default: isDefault });
const option = (id: string, label: string, values: ModelOptionValue[]): ModelOption => ({ id, label, values });
const effort = (pairs: [string, string, boolean?][], label = "Effort"): ModelOption => ({
  id: "effort",
  label,
  values: pairs.map(([id, text, isDefault]) => level(id, text, isDefault === true)),
});
const model = (id: string, label: string, options: ModelOption[], extra: Partial<ModelInfo> = {}): ModelInfo => ({
  id, label, description: null, is_default: false, custom: false, options, ...extra,
});

const repairMessage = "Orbyn’s bundled DeepSeek runtime is missing. Repair Orbyn to restore it.";

/** The MCP-style six priority harnesses, a limited custom adapter and two OpenCode accounts. */
export function workspaceEngines(scenario: string): EngineStatus[] {
  const repair = scenario === "providers-repair";
  const antigravityReady = scenario === "providers-antigravity-behavior";
  const setupRecovery = scenario === "providers-setup-recovery";
  const executableMissing = scenario === "providers-executable-missing";
  const deepseek = engine({
    id: "deepseek",
    name: "DeepSeek Harness",
    tier: "acp",
    version: repair ? null : "0.3.0-rc.2",
    path: null,
    installed: !repair,
    problem: repair ? repairMessage : null,
    auth: "not_applicable",
    support: "untested",
    capabilities: caps({ steer: false, skill_delivery: ["prompt_bootstrap"] }),
  });
  const antigravity = setupRecovery
    // Pass 620 P0 setup recovery: the first probe finds no installation; a later Recheck sees it installed and signed in.
    ? engine({
        id: "antigravity",
        name: "Antigravity",
        tier: "acp",
        version: null,
        path: null,
        installed: false,
        problem: "Antigravity was not found. Another window may be installing it.",
        auth: "logged_out",
        installer: "self_managed",
        support: "tested",
        capabilities: caps({ resume: false, steer: false, skill_delivery: [] }),
      })
    : engine({
        id: "antigravity",
        name: "Antigravity",
        tier: "acp",
        version: "2.4.0",
        path: "/Users/dev/.local/bin/agy",
        auth: antigravityReady ? "logged_in" : "logged_out",
        account: antigravityReady ? "p•••@example.com" : undefined,
        installer: "self_managed",
        support: "tested",
        ...(antigravityReady ? {} : { start_issue: { kind: "signed_out" as const, message: "Session expired at 10:42. Sign in again in your browser.", at: iso(-900) } }),
        capabilities: caps({ resume: false, steer: false, skill_delivery: [] }),
      });
  return [
    engine({
      id: "codex",
      name: "Codex",
      tier: "native",
      version: "0.14.2",
      ...(executableMissing
        ? { path: "/Users/dev/bin/old-codex", installed: false, problem: "No executable exists at /Users/dev/bin/old-codex." }
        : { path: "/opt/homebrew/bin/codex" }),
      installer: "homebrew",
      account: "w•••@example.com",
      sign_in_command: "codex login",
      capabilities: caps({ skill_delivery: ["native_skill_root", "mcp_skill_server"] }),
    }),
    engine({
      id: "claude",
      name: "Claude Code",
      tier: "native",
      version: "2.1.318",
      path: "/opt/homebrew/bin/claude",
      installer: "npm",
      account: "p•••@example.com",
      sign_in_command: "claude auth login",
      capabilities: caps({ skill_delivery: ["native_skill_root", "mcp_skill_server"] }),
    }),
    engine({
      id: "pi",
      name: "Pi",
      tier: "acp",
      version: "0.9.4",
      path: "/opt/homebrew/bin/pi",
      account: "w•••@example.com",
      support: "untested",
    }),
    deepseek,
    antigravity,
    engine({
      id: "opencode",
      name: "OpenCode",
      tier: "acp",
      version: "2.2.5",
      path: "/opt/homebrew/bin/opencode",
      account: "w•••@example.com",
      support: "tested",
    }),
    engine({
      id: "opencode_work",
      name: "OpenCode · Work",
      instance_of: "opencode",
      tier: "acp",
      version: "2.2.5",
      path: "/opt/homebrew/bin/opencode",
      account: "w•••@example.com",
      support: "tested",
      accent: "#f59e0b",
    }),
    engine({
      id: "opencode_personal",
      name: "OpenCode · Personal",
      instance_of: "opencode",
      tier: "acp",
      version: "2.2.5",
      path: "/opt/homebrew/bin/opencode",
      account: "p•••@example.com",
      support: "tested",
      accent: "#3b82f6",
    }),
    engine({
      id: "acme-agent",
      name: "Custom adapter",
      tier: "acp",
      version: "1.4.2",
      path: "/Users/dev/bin/acme-agent",
      auth: "unknown",
      support: "unknown",
      capabilities: caps({ managed: false, approvals: false, steer: false, resume: false, background_tasks: false, stop_task: false, fork: false, revert: false, skill_delivery: [] }),
    }),
  ];
}

export const workspaceProviderInstances: JsonValue[] = [
  { id: "opencode_work", driver: "opencode", enabled: true, name: "Work", accent: "#f59e0b", server_url: "https://api.example.com/v1" },
  { id: "opencode_personal", driver: "opencode", enabled: true, name: "Personal", accent: "#3b82f6" },
];

export const workspaceCustomModels: JsonValue[] = [{ engine: "codex", id: "atlas-custom-1" }];

const codexModels = (): EngineModels => ({
  favorites: [],
  engine: "codex",
  source: "engine",
  error: null,
  fallback: false,
  checked_at: iso(0),
  remembered: { model: "gpt-5-legacy" },
  models: [
    model("gpt-6-astra", "gpt-6-astra", [
      effort([["low", "Low"], ["medium", "Medium", true], ["high", "High"], ["max", "Max"]]),
      option("service_tier", "Speed", [level("default", "Standard", true), level("fast", "Fast"), level("priority", "Priority")]),
    ], { is_default: true, input_modalities: ["text", "image"] }),
    model("gpt-6-mini", "gpt-6-mini", [effort([["low", "Low", true], ["medium", "Medium"], ["high", "High"]])], { input_modalities: ["text", "image"] }),
  ],
});

const claudeModels = (): EngineModels => ({
  favorites: [],
  engine: "claude",
  source: "engine",
  error: null,
  fallback: false,
  checked_at: iso(0),
  remembered: { model: "sonnet-4.6", effort: "high" },
  models: [
    model("sonnet-4.6", "Sonnet 4.6", [effort([["low", "Low"], ["medium", "Medium"], ["high", "High", true], ["max", "Max"], ["ultracode", "Ultracode"]])], { is_default: true, input_modalities: ["text", "image"] }),
    model("opus-4.6", "Opus 4.6", [effort([["medium", "Medium", true], ["high", "High"], ["max", "Max"]])], { input_modalities: ["text", "image"] }),
  ],
});

const deepseekModels = (): EngineModels => ({
  favorites: [],
  engine: "deepseek",
  source: "engine",
  error: null,
  fallback: false,
  checked_at: iso(0),
  remembered: { model: "deepseek-chat", effort: "max" },
  models: [
    model("deepseek-chat", "deepseek-chat", [effort([["off", "Off"], ["low", "Low"], ["medium", "Medium"], ["high", "High", true]], "Reasoning effort")], { is_default: true, input_modalities: ["text"] }),
    model("deepseek-reasoner", "deepseek-reasoner", [effort([["off", "Off"], ["low", "Low"], ["medium", "Medium"], ["high", "High"], ["max", "Max"]], "Reasoning effort")], { input_modalities: ["text"] }),
  ],
});

const piModels = (): EngineModels => ({
  favorites: [],
  engine: "pi",
  source: "engine",
  error: null,
  fallback: false,
  checked_at: iso(0),
  remembered: { model: "example/atlas-coder-2", effort: "max" },
  models: [
    model("example/atlas-coder-2", "example/atlas-coder-2", [effort([["off", "Off", true], ["minimal", "Minimal"], ["low", "Low"], ["medium", "Medium"], ["high", "High"]], "Thinking")], { is_default: true, input_modalities: ["text"] }),
    model("example/atlas-mini", "example/atlas-mini", [effort([["off", "Off", true], ["low", "Low"], ["high", "High"]], "Thinking")], { input_modalities: ["text"] }),
    model("example/atlas-reasoner", "example/atlas-reasoner", [effort([["minimal", "Minimal", true], ["low", "Low"], ["medium", "Medium"], ["high", "High"]], "Thinking")], { input_modalities: ["text"] }),
  ],
});

const antigravityModels = (): EngineModels => ({
  favorites: [],
  engine: "antigravity",
  source: "engine",
  error: null,
  fallback: false,
  checked_at: iso(0),
  remembered: { model: "antigravity-pro", effort: "high" },
  models: [
    model("antigravity-pro", "antigravity-pro", [effort([["low", "Low"], ["medium", "Medium"], ["high", "High", true]], "Thought level")], { is_default: true, input_modalities: ["text", "image"] }),
    model("antigravity-fast", "antigravity-fast", [effort([["low", "Low", true], ["medium", "Medium"]], "Thought level")], { input_modalities: ["text"] }),
  ],
});

const opencodeModels = (engineId: string, work: boolean, variant: boolean): EngineModels => ({
  favorites: [],
  engine: engineId,
  source: "engine",
  error: null,
  fallback: false,
  checked_at: iso(0),
  remembered: variant && work
    ? { model: "atlas-coder-2", options: { effort: "team-review" } }
    : { model: "atlas-coder-2", options: { effort: "balanced" } },
  models: [
    model("atlas-coder-2", "atlas-coder-2", [
      option("effort", "Variant", work
        ? [level("balanced", "balanced", true), level("fast", "fast"), level("deep", "deep")]
        : [level("balanced", "balanced", true), level("fast", "fast")]),
      ...(work ? [option("service_tier", "Service tier", [level("default", "Standard", true), level("priority", "priority")])] : []),
    ], { is_default: true, input_modalities: ["text"] }),
    model("atlas-mini", "atlas-mini", [option("effort", "Variant", [level("balanced", "balanced", true), level("fast", "fast")])], { input_modalities: ["text"] }),
  ],
});

const customAdapterModels = (): EngineModels => ({
  favorites: [],
  engine: "acme-agent",
  source: "documented",
  error: "This adapter returns no model list; acme-default is used unverified.",
  fallback: true,
  checked_at: iso(0),
  models: [model("acme-default", "acme-default", [], { is_default: true })],
});

/** Model lists per engine for the provider workspace scenarios; `variant` gives OpenCode's Work account a custom variant. */
export function workspaceModelLists(scenario: string): Record<string, EngineModels> {
  const variant = scenario === "providers-variant";
  const lists: Record<string, EngineModels> = {
    codex: codexModels(),
    claude: claudeModels(),
    deepseek: deepseekModels(),
    pi: piModels(),
    antigravity: antigravityModels(),
    opencode: opencodeModels("opencode", true, false),
    opencode_work: opencodeModels("opencode_work", true, variant),
    opencode_personal: opencodeModels("opencode_personal", false, false),
    "acme-agent": customAdapterModels(),
    ...(scenario === "providers-behavior"
      ? { deepseek: { ...deepseekModels(), remembered: { model: "deepseek-chat", effort: "high" } } }
      : {}),
  };
  return scenario === "providers-models-capabilities" ? withModelCapabilities(lists) : lists;
}

export const WORKSPACE_BINDING_SECRETS = [{ instance: "opencode_work", keys: ["OPENAI_API_KEY"] }];

// ---------------------------------------------------------------- capability matrix (mirror of core declaration)

const reasoning = (value: ReasoningControl): ReasoningControl => value;
const values = (pairs: [string, string, boolean?][]): ModelOptionValue[] => pairs.map(([id, label, isDefault]) => level(id, label, isDefault === true));
const enumControl = (optionId: string | undefined, label: string, pairs: [string, string, boolean?][], defaultId?: string): ReasoningControl => ({
  kind: "enumeration",
  ...(optionId === undefined ? {} : { option_id: optionId }),
  label,
  ...(pairs.length > 0 ? { values: values(pairs) } : {}),
  ...(defaultId === undefined ? {} : { default: defaultId }),
});

function matrixEntry(engineId: string, row: Omit<EngineControlMatrixEntry, "engine" | "tested_version" | "unverified">, testedVersion?: string): EngineControlMatrixEntry {
  return { engine: engineId, ...(testedVersion === undefined ? {} : { tested_version: testedVersion }), ...row, unverified: testedVersion === undefined };
}

const unknownRow = (engineId: string): EngineControlMatrixEntry => matrixEntry(engineId, {
  reasoning: reasoning({ kind: "none", label: "", values: [] }),
  readback: "none",
  billing: "unknown",
  missing: ["reasoning", "service_tier", "model_readback"],
});

const genericAcpRow = (engineId: string): EngineControlMatrixEntry => matrixEntry(engineId, {
  reasoning: enumControl(undefined, "Effort", []),
  readback: "confirmed",
  billing: "unknown",
  missing: ["numeric_budget"],
});

/** Known ACP engines keep the generic ACP row; any other adapter is unknown and claims nothing (W2 ce4e4a498). */
const KNOWN_ACP_FAMILIES = new Set(["gemini", "cursor", "kiro", "muse", "fx", "cline", "grok", "glm", "devin", "kimi", "kilo", "hermes", "omp", "mistral-vibe", "commandcode", "droid"]);

/** The matrix as Core serves it: priority declarations always, every registered engine has a row. */
export function providerMatrix(engines: EngineStatus[]): EngineControlMatrix {
  const rows: EngineControlMatrixEntry[] = [
    matrixEntry("claude", {
      reasoning: enumControl("effort", "Effort", [["low", "Low"], ["medium", "Medium"], ["high", "High"], ["xhigh", "Extra high"], ["max", "Max"], ["ultracode", "Ultracode"]]),
      readback: "unconfirmed",
      billing: "unknown",
      missing: ["service_tier", "numeric_budget"],
    }, "2.1.150"),
    matrixEntry("codex", {
      reasoning: enumControl("effort", "Effort", [["none", "None"], ["minimal", "Minimal"], ["low", "Low"], ["medium", "Medium"], ["high", "High"], ["xhigh", "Extra High"], ["max", "Max"], ["ultra", "Ultra"]]),
      service_tier: enumControl("service_tier", "Speed", [["default", "Standard", true], ["fast", "Fast"], ["priority", "Priority"], ["ultrafast", "Ultrafast"]], "default"),
      readback: "confirmed",
      billing: "unknown",
      missing: ["numeric_budget"],
    }, "0.166.0"),
    matrixEntry("pi", {
      reasoning: enumControl("effort", "Thinking", [["off", "Off"], ["minimal", "Minimal"], ["low", "Low"], ["medium", "Medium"], ["high", "High"], ["xhigh", "Extra High"], ["max", "Max"]]),
      readback: "confirmed",
      billing: "unknown",
      missing: ["service_tier", "numeric_budget"],
    }),
    matrixEntry("deepseek", {
      reasoning: enumControl("effort", "Reasoning effort", [["off", "Off"], ["low", "Low"], ["medium", "Medium"], ["high", "High"], ["max", "Max"]]),
      readback: "confirmed",
      billing: "unknown",
      missing: ["service_tier", "numeric_budget"],
    }),
    matrixEntry("antigravity", {
      reasoning: enumControl(undefined, "Thought level", []),
      readback: "confirmed",
      billing: "subscription",
      missing: ["service_tier", "numeric_budget"],
    }, "1.5.31"),
    matrixEntry("opencode", {
      reasoning: reasoning({ kind: "named_variant", option_id: "effort", label: "Variant", values: [] }),
      readback: "confirmed",
      billing: "unknown",
      missing: ["service_tier", "numeric_budget"],
    }, "2.2.5"),
  ];
  for (const entry of engines) {
    const family = entry.instance_of ?? entry.id;
    if (rows.some((row) => row.engine === entry.id)) continue;
    const priority = ["claude", "codex", "pi", "deepseek", "antigravity", "opencode"].includes(family);
    if (priority) {
      const base = rows.find((row) => row.engine === family);
      if (base) rows.push({ ...base, engine: entry.id });
      continue;
    }
    rows.push(entry.tier === "acp" && KNOWN_ACP_FAMILIES.has(family) ? genericAcpRow(entry.id) : unknownRow(entry.id));
  }
  return { entries: rows };
}

// ---------------------------------------------------------------- readiness (mirror of core builder)

const runtimeOf = (entry: EngineStatus): ReadinessRuntime => {
  const family = entry.instance_of ?? entry.id;
  return {
    source: family === "deepseek" ? "bundled" : family === "fake" || family === "stand-in" ? "unknown" : "external",
    ...(entry.path === null ? {} : { path: entry.path }),
    ...(entry.version === null ? {} : { version: entry.version }),
  };
};

const stageOf = (step: ReadinessStep, status: ReadinessStageStatus, detail?: string): ReadinessStage => ({
  step,
  status,
  ...(detail === undefined ? {} : { detail }),
});

const roles = (capabilities: EngineStatus["capabilities"]): ReadinessRoleCapabilities => ({
  follow_up: capabilities.streaming,
  steer: capabilities.steer,
  stop: capabilities.streaming,
  resume: capabilities.resume,
  skills: capabilities.skill_delivery.length > 0,
});

const actionsFor = (source: ReadinessRuntime["source"], first: ReadinessStep | undefined, entry: EngineStatus): ReadinessAction[] => {
  const actions: ReadinessAction[] = [];
  const push = (action: ReadinessAction) => { if (!actions.includes(action)) actions.push(action); };
  if (!first) return actions;
  if (first === "runtime_installed" || first === "runtime_reachable") {
    if (source === "external") push("locate_executable");
    if (source === "bundled") push("repair");
    push("recheck");
  } else if (first === "authenticated") {
    push("sign_in");
    push("recheck");
  } else if (first === "model_available") {
    push("refresh_models");
    push("recheck");
  } else {
    if (entry.start_issue?.kind === "signed_out") push("sign_in");
    else if (source === "bundled") push("repair");
    push("recheck");
  }
  return actions;
};

/** The same five stages, first failing step, role capabilities and actions Core builds from engine status and models. */
export function providerReadiness(entry: EngineStatus, models: EngineModels | null, nowIso: string): Wired<ProviderReadiness> {
  const runtime = runtimeOf(entry);
  const problem = entry.problem?.trim() || null;
  const stages: ReadinessStage[] = [];
  stages.push(entry.installed
    ? stageOf("runtime_installed", "ready")
    : stageOf("runtime_installed", "failed", problem ?? `${entry.name} was not found.`));
  const installed = stages[0]!.status === "ready";
  stages.push(!installed ? stageOf("runtime_reachable", "not_checked")
    : problem ? stageOf("runtime_reachable", "failed", problem) : stageOf("runtime_reachable", "ready"));
  const reachable = stages[1]!.status === "ready";
  stages.push(!reachable ? stageOf("authenticated", "not_checked")
    : entry.start_issue?.kind === "signed_out" ? stageOf("authenticated", "failed", entry.start_issue.message)
      : entry.auth === "logged_in" || entry.auth === "not_applicable" ? stageOf("authenticated", "ready")
        : entry.auth === "logged_out" ? stageOf("authenticated", "failed", "The engine is signed out.")
          : stageOf("authenticated", "unknown", "Sign-in could not be confirmed."));
  const authenticated = stages[2]!.status === "ready";
  stages.push(!authenticated ? stageOf("model_available", "not_checked")
    : models === null ? stageOf("model_available", "unknown", "Models have not been read yet.")
      : models.models.length === 0 ? stageOf("model_available", "failed", models.error ?? "The engine reported no models.")
        : models.fallback || models.error !== null ? stageOf("model_available", "unknown", models.error ?? "The model list is a stand-in; it was not confirmed.")
          : stageOf("model_available", "ready"));
  const modelsReady = stages[3]!.status === "ready";
  const sessionStarted = entry.tier === "acp" && models !== null && models.source === "engine" && !models.fallback && models.error === null && models.models.length > 0;
  stages.push(!modelsReady ? stageOf("session_startable", "not_checked")
    : entry.start_issue ? stageOf("session_startable", "failed", entry.start_issue.message)
      : entry.compatibility && (entry.compatibility.status === "broken" || entry.compatibility.status === "unsupported") ? stageOf("session_startable", "failed", entry.compatibility.message)
        : sessionStarted ? stageOf("session_startable", "ready")
          : stageOf("session_startable", "unknown", "No session has been started since the last probe."));
  const first = stages.find((stage) => stage.status !== "ready")?.step;
  const account = entry.account?.trim() ? entry.account.trim() : undefined;
  const profile = entry.instance_of ? entry.id : undefined;
  const key = `${entry.id}@local:${runtime.source}:${runtime.version ?? runtime.path ?? "-"}:${profile ?? "-"}:-:g1`;
  const evidence = models !== null && !models.fallback && models.error === null ? "live" : models !== null ? "cached" : "unverified";
  // Core sets last_good_at only for a live probe with no failed stage; a failing provider records none.
  const good = evidence === "live" && stages.every((stage) => stage.status !== "failed");
  return {
    engine: entry.id,
    key,
    runtime,
    host: "local",
    ...(profile === undefined ? {} : { profile }),
    ...(account === undefined ? {} : { account }),
    generation: 1,
    probed_at: nowIso,
    ...(good ? { last_good_at: nowIso } : {}),
    stages,
    ...(first === undefined ? {} : { first_failing_step: first }),
    role_capabilities: roles(entry.capabilities),
    actions: actionsFor(runtime.source, first, entry),
    evidence,
  };
}

