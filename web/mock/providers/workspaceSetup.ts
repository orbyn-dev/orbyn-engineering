/**
 * mock-fixture: providers-setup-recovery. The first readiness probe finds Antigravity not installed; a later Recheck
 * (a `refresh=true` readiness probe) sees the installation another window finished: installed, signed in and ready.
 * Purely mock state; no production code imports it.
 */
import type { MockContext } from "../api/state.ts";

interface SetupState { scenario: string; probed: boolean; recovered: boolean }
const states = new WeakMap<MockContext, SetupState>();

function stateFor(ctx: MockContext): SetupState {
  let state = states.get(ctx);
  if (!state || state.scenario !== ctx.scenario) {
    state = { scenario: ctx.scenario, probed: false, recovered: false };
    states.set(ctx, state);
  }
  return state;
}

export function resetProviderSetupState(ctx: MockContext, scenario: string): void {
  states.set(ctx, { scenario, probed: false, recovered: false });
}

/** Called for each provider readiness read. A non-refresh read is the first probe; a refresh read is a Recheck. */
export function noteSetupProbe(ctx: MockContext, refresh: boolean): void {
  if (ctx.scenario !== "providers-setup-recovery") return;
  const state = stateFor(ctx);
  if (!refresh) { state.probed = true; return; }
  if (!state.probed || state.recovered) return;
  state.recovered = true;
  const antigravity = ctx.engines.find((engine) => engine.id === "antigravity");
  if (!antigravity) return;
  antigravity.installed = true;
  antigravity.path = "/Users/dev/.local/bin/agy";
  antigravity.version = "2.4.0";
  antigravity.problem = null;
  antigravity.auth = "logged_in";
  antigravity.account = "p•••@example.com";
  delete antigravity.start_issue;
}
