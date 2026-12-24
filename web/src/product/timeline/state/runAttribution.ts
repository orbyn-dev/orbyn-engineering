import type { AgUiEvent, JsonValue, WireThreadEvent } from "../../../api/types";
import type { SignInRequirement } from "../types";

function record(value: JsonValue | undefined): { [key in string]?: JsonValue } | null {
  if (value === undefined) return null;
  return typeof value === "object" && value !== null && !Array.isArray(value) ? value : null;
}

const isBundledEngineId = (id: string | null | undefined): boolean =>
  Boolean(id && (id === "deepseek" || id.startsWith("deepseek:")));

export function parseSignInRequirement(value: JsonValue): SignInRequirement {
  const body = record(value);
  const command = typeof body?.command === "string" ? body.command : null;
  const engine = typeof body?.engine === "string" && body.engine.trim() ? body.engine.trim() : null;
  return { command, engine, bundled: body?.bundled === true || isBundledEngineId(engine) };
}

export const readEventEngine = (event: AgUiEvent): string | null => {
  const raw = (event as { engine?: unknown }).engine;
  return typeof raw === "string" && raw.trim() ? raw.trim() : null;
};

export interface RunErrorAttribution {
  signInByRun: Map<string, SignInRequirement>;
  runEngineByRun: Map<string, string>;
}

export function seedAttribution(events: readonly WireThreadEvent[]): RunErrorAttribution {
  const signInByRun = new Map<string, SignInRequirement>();
  const runEngineByRun = new Map<string, string>();
  const closedRuns = new Set<string>();
  let seenTerminal = false;
  for (let i = events.length - 1; i >= 0; i -= 1) {
    const { run_id: runId, event: ev } = events[i]!;
    const runKey = runId ?? "";
    if (ev.type === "RUN_FINISHED" || ev.type === "RUN_ERROR") {
      seenTerminal = true;
      if (runKey) closedRuns.add(runKey);
      continue;
    }
    if ((runKey && closedRuns.has(runKey)) || (!runKey && seenTerminal)) continue;
    if (ev.type === "CUSTOM" && ev.name === "engine.sign_in_required" && !signInByRun.has(runKey)) {
      const req = parseSignInRequirement(ev.value);
      signInByRun.set(runKey, req);
      if (req.engine && !runEngineByRun.has(runKey)) runEngineByRun.set(runKey, req.engine);
    } else if (ev.type === "RUN_STARTED") {
      const engine = readEventEngine(ev);
      if (engine && !runEngineByRun.has(runKey)) runEngineByRun.set(runKey, engine);
    }
  }
  return { signInByRun, runEngineByRun };
}
