/**
 * mock-fixture: W10 provider executable override (GET/PUT/DELETE /api/engines/{id}/executable).
 * Mirrors Core: external providers can pick a path; DeepSeek's bundled runtime is never overridable;
 * a changed override is refused with 409 executable_conflict; a missing file is saved with validation.
 */
import type { ProviderExecutableView } from "../../src/generated/ProviderExecutableView.ts";
import { err, type MockResponse, type Scenario } from "../api/types.ts";
import type { MockContext } from "../api/state.ts";

interface ExecState {
  scenario: Scenario;
  overrides: Map<string, string>;
  staleNext: boolean;
}

const states = new WeakMap<MockContext, ExecState>();
const bundledFamilies = new Set(["deepseek"]);

function familyOf(ctx: MockContext, id: string): string {
  return ctx.engines.find((entry) => entry.id === id)?.instance_of ?? id;
}

function ensureState(ctx: MockContext): ExecState {
  const kept = states.get(ctx);
  if (kept && kept.scenario === ctx.scenario) return kept;
  const state: ExecState = { scenario: ctx.scenario, overrides: new Map(), staleNext: ctx.scenario === "providers-executable-conflict" };
  if (ctx.scenario === "providers-executable-missing") {
    state.overrides.set("codex", "/Users/dev/bin/old-codex");
    const engine = ctx.engines.find((entry) => entry.id === "codex");
    if (engine) {
      engine.path = "/Users/dev/bin/old-codex";
      engine.installed = false;
      engine.problem = "No executable exists at /Users/dev/bin/old-codex.";
    }
  }
  states.set(ctx, state);
  return state;
}

function existsInMock(path: string): boolean {
  return !/old-|missing|gone/.test(path) && !path.startsWith("/missing");
}

function validationFor(path: string): { validation: ProviderExecutableView["validation"]; explanation?: string } {
  if (path.endsWith("not-executable")) return { validation: "not_executable", explanation: `${path} is not executable.` };
  if (!existsInMock(path)) return { validation: "missing", explanation: `No executable exists at ${path}.` };
  return { validation: "ok" };
}

function viewFor(ctx: MockContext, state: ExecState, engineId: string): ProviderExecutableView | MockResponse {
  const engine = ctx.engines.find((entry) => entry.id === engineId);
  if (!engine) return err(404, "not_found", `Engine ${engineId} was not found.`);
  const family = familyOf(ctx, engineId);
  const bundled = bundledFamilies.has(family);
  const override = state.overrides.get(engineId);
  if (bundled) {
    return { engine: engineId, runtime: { source: "bundled", ...(engine.version === null ? {} : { version: engine.version }) }, validation: "ok" };
  }
  const chosen = override ?? engine.path ?? undefined;
  const validation = override ? validationFor(override) : (engine.installed ? { validation: "ok" as const } : { validation: "missing" as const, explanation: engine.problem ?? "The executable was not found." });
  return {
    engine: engineId,
    runtime: { source: "external", ...(chosen === undefined ? {} : { path: chosen }), ...(engine.version === null ? {} : { version: engine.version }) },
    ...validation,
    ...(override === undefined ? {} : { override_path: override }),
  };
}

function applyOverride(ctx: MockContext, state: ExecState, engineId: string, path: string | null): ProviderExecutableView {
  const engine = ctx.engines.find((entry) => entry.id === engineId)!;
  if (path === null) {
    state.overrides.delete(engineId);
    engine.path = null;
    engine.installed = true;
    engine.problem = null;
    return viewFor(ctx, state, engineId) as ProviderExecutableView;
  }
  state.overrides.set(engineId, path);
  const check = validationFor(path);
  engine.path = path;
  if (check.validation === "missing") {
    engine.installed = false;
    engine.problem = check.explanation ?? "The chosen executable was not found.";
  } else if (check.validation === "not_executable") {
    engine.installed = false;
    engine.problem = check.explanation ?? "The chosen executable is not executable.";
  } else {
    engine.installed = true;
    engine.problem = null;
  }
  return viewFor(ctx, state, engineId) as ProviderExecutableView;
}

/** Handles the W10 provider executable routes for the dev mock and tests. */
export function handleProviderExecutableRoutes(ctx: MockContext, method: string, seg: string[], _query: URLSearchParams, data: Record<string, unknown>): MockResponse | null {
  if (seg[1] !== "engines" || !seg[2] || seg[3] !== "executable" || seg.length !== 4) return null;
  const engineId = seg[2];
  const state = ensureState(ctx);
  const family = familyOf(ctx, engineId);
  if (method === "GET") {
    const view = viewFor(ctx, state, engineId);
    return "status" in view ? view : { status: 200, body: view };
  }
  if (bundledFamilies.has(family)) return err(409, "bundled_runtime", "DeepSeek Harness runs from Orbyn's bundled runtime and cannot be pointed at another executable.");
  if (method === "PUT") {
    const engine = ctx.engines.find((entry) => entry.id === engineId);
    if (!engine) return err(404, "not_found", `Engine ${engineId} was not found.`);
    const raw = typeof data.path === "string" ? data.path.trim() : "";
    if (raw === "" || raw.length > 4096 || raw.includes("\0") || !(raw.startsWith("/") || /^[A-Za-z]:[\\/]/.test(raw))) {
      return err(422, "invalid_executable", "Use an absolute path to an executable file, with no NUL bytes and at most 4096 characters.");
    }
    const current = state.overrides.get(engineId) ?? "";
    if (state.staleNext) {
      state.staleNext = false;
      return err(409, "executable_conflict", "The chosen executable changed since it was read. Reload the provider and try again.", { current: current === "" ? "/Users/dev/bin/other" : current });
    }
    if (typeof data.expected_current === "string" && data.expected_current !== "" && data.expected_current !== current) {
      return err(409, "executable_conflict", "The chosen executable changed since it was read. Reload the provider and try again.", { current });
    }
    return { status: 200, body: applyOverride(ctx, state, engineId, raw) };
  }
  if (method === "DELETE") {
    if (!ctx.engines.some((entry) => entry.id === engineId)) return err(404, "not_found", `Engine ${engineId} was not found.`);
    return { status: 200, body: applyOverride(ctx, state, engineId, null) };
  }
  return null;
}
