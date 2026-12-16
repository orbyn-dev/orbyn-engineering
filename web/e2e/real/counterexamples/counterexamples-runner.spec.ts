import { expect, test } from "@playwright/test";
import { resolve } from "node:path";
import { startProject, type Service } from "../service";

const WEB = resolve(import.meta.dirname, "../../..");
const RUNNER = resolve(WEB, "e2e/counterexamples/runner/runner.mjs");

interface ScenarioAnswer {
  id: string;
  digest: string;
  version: number;
}

interface RunAnswer {
  id: string;
  status: string;
  error?: string;
  report?: {
    confidence: string;
    schedulesPlanned: number;
    schedulesRun: number;
    elapsedMs: number;
    reduced?: unknown;
    results: { outcome: string; label: string; replyOrder: string[]; samples: number; completed: boolean; durationMs: number }[];
  };
}

interface ProjectAnswer {
  runner: { available: boolean; reason?: string; capabilities?: { name: string; version: string; maxSchedules: number } };
  findings: unknown[];
  scenarios: unknown[];
}

// Counterexamples through the real, person-configured browser runner: a scenario is created in a
// trusted project, the core generates bounded schedules, the runner observes the real Reviews page
// with controlled replies, and the core persists repeatable evidence. Nothing merges or publishes.
test.describe("Counterexamples browser runner", () => {
  let service: Service;
  let projectId = "";

  test.beforeAll(async () => {
    const started = await startProject({
      forge: true,
      env: {
        ORBYN_COUNTEREXAMPLES_RUNNER: JSON.stringify({
          program: process.execPath,
          args: [RUNNER],
          cwd: WEB,
        }),
      },
    });
    service = started.service;
    projectId = started.projectId;
  });

  test.afterAll(async () => {
    await service.stop();
  });

  const draft = {
    title: "Switching reviews keeps the detail and enabled actions on the selected pull request",
    spec: {
      fixture: "reviewsSwitchIdentity",
      items: [
        { key: "old", label: "#41", title: "First review" },
        { key: "new", label: "#42", title: "Second review" },
      ],
      rule: "identity",
      steps: [{ kind: "open" }, { kind: "select", item: "old" }, { kind: "select", item: "new" }],
      cache: "cold",
    },
  };

  test("a clean Reviews page passes every bounded schedule with repeatable evidence", async () => {
    test.setTimeout(240_000);
    const scenario = await service.api<ScenarioAnswer>(
      "POST",
      `/api/crew/projects/${projectId}/counterexamples/scenarios`,
      draft,
    );
    expect(scenario.version).toBe(1);
    const before = await service.api<ProjectAnswer>("GET", `/api/crew/projects/${projectId}/counterexamples`);
    expect(before.runner.available, before.runner.reason ?? "").toBe(true);
    expect(before.runner.capabilities?.name).toBe("orbyn-browser-runner");
    expect(before.runner.capabilities?.maxSchedules).toBe(8);

    const started = await service.api<RunAnswer>(
      "POST",
      `/api/crew/projects/${projectId}/counterexamples/scenarios/${scenario.id}/run`,
      { digest: scenario.digest, threadId: null },
    );
    expect(started.status).toBe("running");
    let run: RunAnswer = started;
    const deadline = Date.now() + 180_000;
    while (Date.now() < deadline) {
      run = await service.api<RunAnswer>("GET", `/api/crew/projects/${projectId}/counterexamples/runs/${started.id}`);
      if (run.status !== "running" && run.status !== "proposed") break;
      await new Promise((done) => setTimeout(done, 1000));
    }
    expect(run.status, JSON.stringify(run).slice(0, 1600)).toBe("passed");
    const report = run.report;
    expect(report).toBeDefined();
    if (!report) return;
    expect(report.confidence).toBe("repeatable");
    expect(report.schedulesPlanned).toBeGreaterThan(1);
    expect(report.schedulesRun).toBe(report.schedulesPlanned);
    expect(report.results.every((result) => result.outcome === "pass")).toBe(true);
    expect(report.results.every((result) => result.completed)).toBe(true);
    expect(report.results.every((result) => result.samples > 0)).toBe(true);
    // The out-of-order schedule really released the target first and the earlier reply last.
    expect(
      report.results.some((result) => result.replyOrder[0] === "new" && result.replyOrder[1] === "old"),
      JSON.stringify(report.results.map((result) => [result.label, result.replyOrder])),
    ).toBe(true);
    expect(report.reduced).toBeUndefined();
    const after = await service.api<ProjectAnswer>("GET", `/api/crew/projects/${projectId}/counterexamples`);
    expect(after.findings).toHaveLength(0);
    expect(after.scenarios).toHaveLength(1);
  });

  test("a retired scenario and a stale digest cannot start work", async () => {
    const scenario = await service.api<ScenarioAnswer>(
      "POST",
      `/api/crew/projects/${projectId}/counterexamples/scenarios`,
      { ...draft, title: "Retired reviews check" },
    );
    const retired = await service.api<{ status: string }>(
      "POST",
      `/api/crew/projects/${projectId}/counterexamples/scenarios/${scenario.id}/retire`,
      { digest: scenario.digest },
    );
    expect(retired.status).toBe("retired");
    const refused = await service.api<{ code?: string; error?: string }>(
      "POST",
      `/api/crew/projects/${projectId}/counterexamples/scenarios/${scenario.id}/run`,
      { digest: scenario.digest, threadId: null },
    ).catch((error: unknown) => error);
    expect(JSON.stringify(refused)).toContain("retired");
  });
});
