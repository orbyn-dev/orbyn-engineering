import { afterEach, describe, expect, it, vi } from "vitest";
import * as client from "../../../../api/client";
import { sendsPersonKey } from "../../../../api/personKey";
import {
  decideImmunityRule,
  engineeringFuturesApi,
  evaluateBugImmunity,
  evaluateRealityComplexity,
  getBugImmunity,
  pauseAutonomousMaintenance,
  revokeAutonomousMaintenance,
  runFutureStateRehearsal,
  runIntentDebug,
  runTimeMachineReplay,
  setAutonomousPolicy,
  triggerAutonomousMaintenance,
} from "../api/engineeringFuturesApi";

afterEach(() => {
  vi.restoreAllMocks();
});

describe("engineeringFuturesApi", () => {
  it("dispatches all new maintenance, immunity, futures, intent, complexity, and time-machine endpoints", async () => {
    const spy = vi.spyOn(client, "request").mockResolvedValue({} as never);
    const api = engineeringFuturesApi("proj-1");

    await api.setAutonomousPolicy({
      mode: "autonomous",
      enabledWorkflows: ["counterexamples", "bug_immunity"],
      allowedPaths: ["crates/"],
      allowedTools: ["cargo_test"],
      allowedRoles: ["builder", "reviewer"],
      maxConcurrency: 2,
      timeBudgetSecs: 300,
      costBudgetCents: 100,
      paused: false,
      revoked: false,
    });
    await api.pauseAutonomousMaintenance(true);
    await api.revokeAutonomousMaintenance();
    await api.triggerAutonomousMaintenance({
      workflow: "counterexamples",
      sourceRevision: "rev-1",
      triggerOrigin: "reproducible_regression",
      triggerEvidenceDigest: "digest-1",
    });
    await api.getBugImmunity();
    await api.decideImmunityRule("rule-1", { action: "accept" });
    await api.evaluateBugImmunity({
      ruleId: "rule-1",
      target: {
        componentId: "crew_handoff",
        ownerTokenKind: "epoch",
        startOp: "start",
        transferOp: "transfer",
        completeOp: "complete",
        stateProbeOp: "probe",
      },
      provisional: true,
    });
    await api.runFutureStateRehearsal({ seed: 6030, scenarioKind: "profileMigration" });
    await api.runIntentDebug("dec-1", {
      premises: [],
      consumerObligations: [],
      observations: [],
    });
    await api.evaluateRealityComplexity("run-1", { minDecisionReductionPct: 20 });
    await api.runTimeMachineReplay({ targetCommit: "abc123", maxCommits: 16 });

    expect(spy.mock.calls.map(([m, u]) => [m, u])).toEqual([
      ["PUT", "/api/crew/projects/proj-1/maintenance/policy"],
      ["POST", "/api/crew/projects/proj-1/maintenance/pause"],
      ["POST", "/api/crew/projects/proj-1/maintenance/revoke"],
      ["POST", "/api/crew/projects/proj-1/maintenance/trigger"],
      ["GET", "/api/crew/projects/proj-1/counterexamples/immunity"],
      ["POST", "/api/crew/projects/proj-1/counterexamples/immunity/rules/rule-1/decide"],
      ["POST", "/api/crew/projects/proj-1/counterexamples/immunity/evaluate"],
      ["POST", "/api/crew/projects/proj-1/futures/rehearsal"],
      ["POST", "/api/crew/projects/proj-1/decisions/dec-1/intent-debug"],
      ["POST", "/api/crew/projects/proj-1/reality/run-1/complexity"],
      ["POST", "/api/crew/projects/proj-1/time-machine/replay"],
    ]);
  });

  it("matches personKey policy for every endpoint and rejects unsafe segments", () => {
    expect(sendsPersonKey("PUT", "/api/crew/projects/p1/maintenance/policy")).toBe(true);
    expect(sendsPersonKey("POST", "/api/crew/projects/p1/maintenance/pause")).toBe(true);
    expect(sendsPersonKey("POST", "/api/crew/projects/p1/maintenance/revoke")).toBe(true);
    expect(sendsPersonKey("POST", "/api/crew/projects/p1/maintenance/trigger")).toBe(true);
    expect(sendsPersonKey("GET", "/api/crew/projects/p1/counterexamples/immunity")).toBe(false);
    expect(sendsPersonKey("POST", "/api/crew/projects/p1/counterexamples/immunity/rules/r1/decide")).toBe(true);
    expect(sendsPersonKey("POST", "/api/crew/projects/p1/counterexamples/immunity/evaluate")).toBe(true);
    expect(sendsPersonKey("POST", "/api/crew/projects/p1/futures/rehearsal")).toBe(true);
    expect(sendsPersonKey("POST", "/api/crew/projects/p1/decisions/d1/intent-debug")).toBe(true);
    expect(sendsPersonKey("POST", "/api/crew/projects/p1/reality/run1/complexity")).toBe(true);
    expect(sendsPersonKey("POST", "/api/crew/projects/p1/time-machine/replay")).toBe(true);

    expect(() => engineeringFuturesApi("../etc")).toThrow();
    expect(() => getBugImmunity("a/b")).toThrow();
    expect(() => decideImmunityRule("p1", "..", { action: "reject" })).toThrow();
    expect(() => runIntentDebug("p1", "d%1", { premises: [], consumerObligations: [], observations: [] })).toThrow();
    expect(() => evaluateRealityComplexity("p1", "", {})).toThrow();
    expect(() => setAutonomousPolicy("..", {} as never)).toThrow();
    expect(() => pauseAutonomousMaintenance("a/b")).toThrow();
    expect(() => revokeAutonomousMaintenance("..")).toThrow();
    expect(() => triggerAutonomousMaintenance("a/b", {} as never)).toThrow();
    expect(() => evaluateBugImmunity("..", {} as never)).toThrow();
    expect(() => runFutureStateRehearsal("..", {})).toThrow();
    expect(() => runTimeMachineReplay("..", { targetCommit: "HEAD" })).toThrow();
  });
});
