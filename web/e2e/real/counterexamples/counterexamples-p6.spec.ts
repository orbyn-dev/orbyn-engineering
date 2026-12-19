import { expect, test } from "@playwright/test";
import { resolve } from "node:path";
import { startProject, type Service } from "../service";

const WEB = resolve(import.meta.dirname, "../../..");
const RUNNER = resolve(WEB, "e2e/counterexamples/runner/runner.mjs");

interface ScenarioAnswer {
  id: string;
  digest: string;
}

interface RunAnswer {
  id: string;
  status: string;
  report?: {
    confidence: string;
    schedulesPlanned: number;
    schedulesRun: number;
    results: { outcome: string; completed: boolean; samples: number }[];
  };
}

interface ProjectAnswer {
  runner: { available: boolean; reason?: string; capabilities?: { fixtures?: { fixture: string }[] } };
  findings: unknown[];
}

// Positive controls for the P6 domain fixtures through the real service and browser runner:
// both hand-authored fixtures pass within their bounded two-schedule / 30-second cost ceiling.
test.describe("Counterexamples P6 browser fixtures", () => {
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

  async function runScenario(title: string, spec: Record<string, unknown>) {
    const scenario = await service.api<ScenarioAnswer>(
      "POST",
      `/api/crew/projects/${projectId}/counterexamples/scenarios`,
      { title, spec },
    );
    const started = await service.api<RunAnswer>(
      "POST",
      `/api/crew/projects/${projectId}/counterexamples/scenarios/${scenario.id}/run`,
      { digest: scenario.digest, threadId: null },
    );
    let run: RunAnswer = started;
    const deadline = Date.now() + 120_000;
    while (Date.now() < deadline) {
      run = await service.api<RunAnswer>("GET", `/api/crew/projects/${projectId}/counterexamples/runs/${started.id}`);
      if (run.status !== "running" && run.status !== "proposed") break;
      await new Promise((done) => setTimeout(done, 500));
    }
    expect(run.status, JSON.stringify(run).slice(0, 1200)).toBe("passed");
    const report = run.report;
    expect(report).toBeDefined();
    if (!report) return;
    expect(report.confidence).toBe("repeatable");
    // Cost ceiling: the P6 fixtures plan at most two bounded schedules.
    expect(report.schedulesPlanned).toBeLessThanOrEqual(2);
    expect(report.schedulesRun).toBe(report.schedulesPlanned);
    expect(report.results.every((result) => result.outcome === "pass")).toBe(true);
    expect(report.results.every((result) => result.completed)).toBe(true);
  }

  test("Inbox -> Chat draft preservation passes within the bounded budget", async () => {
    test.setTimeout(180_000);
    const before = await service.api<ProjectAnswer>("GET", `/api/crew/projects/${projectId}/counterexamples`);
    expect(before.runner.available, before.runner.reason ?? "").toBe(true);
    expect(before.runner.capabilities?.fixtures?.map((one) => one.fixture)).toEqual(
      expect.arrayContaining(["inboxDraftPreservation", "chiefModelInheritance"]),
    );
    await runScenario("An unsent draft stays in the chat after visiting the Inbox", {
      fixture: "inboxDraftPreservation",
      items: [
        { key: "old", label: "#41", title: "First draft" },
        { key: "new", label: "#42", title: "Second draft" },
      ],
      rule: "preservation",
      steps: [
        { kind: "open" },
        { kind: "select", item: "new" },
        { kind: "waitFor", item: "new" },
      ],
      cache: "cold",
    });
  });

  test("Chief model and effort inheritance passes within the bounded budget", async () => {
    test.setTimeout(180_000);
    await runScenario("A new chat keeps the Chief model and effort as one pair", {
      fixture: "chiefModelInheritance",
      items: [
        { key: "default", label: "Sonnet 4.6", title: "Medium" },
        { key: "override", label: "Opus 4.6", title: "High" },
      ],
      rule: "inheritance",
      steps: [
        { kind: "open" },
        { kind: "select", item: "override" },
        { kind: "waitFor", item: "override" },
      ],
      cache: "cold",
    });
    const after = await service.api<ProjectAnswer>("GET", `/api/crew/projects/${projectId}/counterexamples`);
    expect(after.findings).toHaveLength(0);
  });
});
