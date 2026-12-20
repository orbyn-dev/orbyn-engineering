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
  report?: {
    confidence: string;
    schedulesPlanned: number;
    schedulesRun: number;
    results: { outcome: string; label: string; replyOrder: string[]; samples: number; completed: boolean }[];
  };
}

interface ProjectAnswer {
  runner: { available: boolean; reason?: string; capabilities?: { fixtures?: { fixture: string }[] } };
  findings: unknown[];
}

// Positive control for the Issues browser fixture: the real Issues page is clean under the same
// frame rule and bounded schedules. The negative controls live in issues-fixtures.spec.ts.
test.describe("Counterexamples Issues browser runner", () => {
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

  test("a clean Issues page passes every bounded schedule with repeatable evidence", async () => {
    test.setTimeout(240_000);
    const before = await service.api<ProjectAnswer>("GET", `/api/crew/projects/${projectId}/counterexamples`);
    expect(before.runner.available, before.runner.reason ?? "").toBe(true);
    expect(before.runner.capabilities?.fixtures?.map((one) => one.fixture)).toContain("issuesSwitchIdentity");
    const scenario = await service.api<ScenarioAnswer>(
      "POST",
      `/api/crew/projects/${projectId}/counterexamples/scenarios`,
      {
        title: "Switching issues keeps the detail heading and body on the selected issue",
        spec: {
          fixture: "issuesSwitchIdentity",
          items: [
            { key: "old", label: "#41", title: "First issue" },
            { key: "new", label: "#42", title: "Second issue" },
          ],
          rule: "identity",
          steps: [{ kind: "open" }, { kind: "select", item: "old" }, { kind: "select", item: "new" }],
          cache: "cold",
        },
      },
    );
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
    const after = await service.api<ProjectAnswer>("GET", `/api/crew/projects/${projectId}/counterexamples`);
    expect(after.findings).toHaveLength(0);
  });
});
