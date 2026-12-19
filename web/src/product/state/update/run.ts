/** Update-all run state and its pure progress helpers. */
import type { ApplyAllResult, EngineStatus, UpdateStatus } from "../../../api/types";

export type UpdateStepState = "pending" | "running" | "done" | "failed";

export interface UpdateRunStep {
  target: string;
  label: string;
  state: UpdateStepState;
  error: string | null;
}

export interface UpdateRun {
  running: boolean;
  steps: UpdateRunStep[];
  error: string | null;
}

export const engineHasUpdate = (engine: UpdateStatus["engines"][number]) => engine.latest !== null && engine.latest !== engine.current;
/** No update channel: unconfigured, an unsupported updates API, or the exact older-desktop copy (R31). */
export const noUpdateChannel = (status: Pick<UpdateStatus, "app" | "error"> | null | undefined): boolean =>
  status?.app.unconfigured === true || status?.app.blocked_reason === "This build has no update channel." || status?.error === "This build has no update channel.";
export const appHasUpdate = (status: UpdateStatus) =>
  !noUpdateChannel(status) && status.app.latest !== null && status.app.latest !== status.app.current;
/** What Update all will run, in the server's order. */
export function plannedSteps(status: UpdateStatus, engines: readonly EngineStatus[]): UpdateRunStep[] {
  const step = (target: string, label: string): UpdateRunStep => ({
    target,
    label,
    state: "pending",
    error: null,
  });
  const planned = [
    ...status.engines
      .filter((engine) => engineHasUpdate(engine) && engine.can_apply)
      .map((engine) =>
        step(`engine:${engine.id}`, engines.find((e) => e.id === engine.id)?.name ?? engine.id),
      ),
    ...(status.library.behind > 0 ? [step("library", "Skills library")] : []),
    ...(appHasUpdate(status) && status.app.can_apply ? [step("app", "App")] : []),
  ];
  return planned.map((entry, at) => (at === 0 ? { ...entry, state: "running" } : entry));
}

const stillAvailable = (target: string, status: UpdateStatus) => {
  if (target === "library") return status.library.behind > 0;
  if (target === "app") return appHasUpdate(status);
  const engine = status.engines.find((e) => `engine:${e.id}` === target);
  return engine ? engineHasUpdate(engine) : false;
};

/** Live progress from the status the server reports while it applies. */
export function advanceSteps(steps: UpdateRunStep[], status: UpdateStatus): UpdateRunStep[] {
  const done = steps.map((step) =>
    stillAvailable(step.target, status) ? step : { ...step, state: "done" as const },
  );
  const next = done.findIndex((step) => step.state !== "done");
  return done.map((step, at) =>
    at === next ? { ...step, state: "running" } : step.state === "done" ? step : { ...step, state: "pending" },
  );
}

export function settleSteps(planned: UpdateRunStep[], result: ApplyAllResult): UpdateRunStep[] {
  return planned.map((step) => {
    const ran = result.steps.find((entry) => entry.target === step.target);
    if (!ran) return { ...step, state: "pending" };
    return ran.ok
      ? { ...step, state: "done" }
      : { ...step, state: "failed", error: ran.message };
  });
}
