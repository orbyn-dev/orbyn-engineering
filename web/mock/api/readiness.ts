//! Mock answers for the capability matrix and readiness record, shaped like the service contract.
import type { EngineStatus } from "../../src/api/types.ts";

function stage(step: string, status: string, detail?: string) {
  return { step, status, ...(detail ? { detail } : {}) };
}

/** A truthful readiness record for a mock engine status: same stages and actions the service builds. */
export function readinessFor(engine: EngineStatus, now: string) {
  const problem = engine.problem?.trim() ? engine.problem : null;
  const signedOut = engine.auth === "logged_out" || engine.start_issue?.kind === "signed_out";
  const installed = engine.installed;
  const startFailed = engine.start_issue?.kind === "failed";
  const harnessOut = engine.id === "orbyn-harness" && engine.auth === "logged_out";
  const stages = [
    stage("runtime_installed", installed ? "ready" : "failed", installed ? undefined : problem ?? `${engine.name} was not found.`),
    stage("runtime_reachable", !installed ? "not_checked" : problem && !harnessOut ? "failed" : "ready", installed && problem && !harnessOut ? problem : undefined),
    stage("authenticated", !installed ? "not_checked" : signedOut ? "failed" : engine.auth === "unknown" ? "unknown" : "ready", signedOut ? (harnessOut && problem ? problem : "The engine is signed out.") : engine.auth === "unknown" ? "Sign-in could not be confirmed." : undefined),
    stage("model_available", !installed || signedOut ? "not_checked" : "ready"),
    stage("session_startable", !installed || signedOut ? "not_checked" : startFailed ? "failed" : engine.tier === "acp" ? "ready" : "unknown", startFailed ? engine.start_issue?.message : engine.tier === "acp" ? undefined : "No session has been started since the last probe."),
  ];
  const first = stages.find((entry) => entry.status !== "ready");
  const actions = first?.step === "runtime_installed" || first?.step === "runtime_reachable"
    ? ["locate_executable", "recheck"]
    : first?.step === "authenticated" ? ["sign_in", "recheck"]
      : first?.step === "model_available" ? ["refresh_models", "recheck"]
        : first?.step === "session_startable" ? ["recheck"] : [];
  const source = "external";
  const splitName = engine.name.indexOf(" · ");
  const profile = engine.instance_of ? (splitName >= 0 ? engine.name.slice(splitName + 3).trim() || engine.name : engine.name) : undefined;
  return {
    engine: engine.id,
    key: `${engine.id}@local:${source}:${engine.version ?? "-"}:${profile ?? "-"}:-:g0`,
    runtime: { source, ...(engine.path ? { path: engine.path } : {}), ...(engine.version ? { version: engine.version } : {}) },
    host: "local",
    ...(profile ? { profile } : {}),
    ...(engine.account ? { account: engine.account } : {}),
    generation: 0,
    probed_at: now,
    stages,
    ...(first ? { first_failing_step: first.step } : {}),
    role_capabilities: {
      follow_up: engine.capabilities?.streaming === true,
      steer: engine.capabilities?.steer === true,
      stop: engine.capabilities?.streaming === true,
      resume: engine.capabilities?.resume === true,
      skills: (engine.capabilities?.skill_delivery?.length ?? 0) > 0,
    },
    actions,
    evidence: "live" as const,
  };
}

/** The capability matrix rows for the live mock registry, built from the same declarations the service uses. */
export function capabilityMatrix(engines: readonly EngineStatus[]) {
  const rows = new Map<string, unknown>();
  for (const engine of engines) {
    const codex = engine.id === "codex";
    rows.set(engine.id, {
      engine: engine.id,
      ...(codex ? { tested_version: "0.166.0" } : engine.id === "claude" ? { tested_version: "2.1.150" } : {}),
      reasoning: codex
        ? { kind: "enumeration", option_id: "effort", label: "Effort", values: [{ id: "low", label: "Low", default: false }, { id: "medium", label: "Medium", default: false }, { id: "high", label: "High", default: false }] }
        : { kind: "none", label: "" },
      ...(codex ? { service_tier: { kind: "enumeration", option_id: "service_tier", label: "Speed", values: [{ id: "default", label: "Standard", default: true }] } } : {}),
      readback: codex ? "confirmed" : "unconfirmed",
      billing: "unknown",
      missing: codex ? ["numeric_budget"] : ["reasoning", "service_tier"],
      unverified: !codex && engine.id !== "claude",
    });
  }
  return { entries: [...rows.values()] };
}
