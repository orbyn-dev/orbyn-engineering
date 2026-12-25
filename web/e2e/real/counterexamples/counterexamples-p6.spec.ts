import { expect, test } from "@playwright/test";
import type { Service } from "../service";
import {
  expectRepeatablePass,
  startCounterexamplesRunner,
  waitForCounterexampleRun,
  type CounterexampleRunAnswer,
  type CounterexampleScenarioAnswer,
} from "./runnerHarness";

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
    ({ service, projectId } = await startCounterexamplesRunner());
  });

  test.afterAll(async () => {
    await service.stop();
  });

  async function runScenario(title: string, spec: Record<string, unknown>) {
    const scenario = await service.api<CounterexampleScenarioAnswer>(
      "POST",
      `/api/crew/projects/${projectId}/counterexamples/scenarios`,
      { title, spec },
    );
    const started = await service.api<CounterexampleRunAnswer>(
      "POST",
      `/api/crew/projects/${projectId}/counterexamples/scenarios/${scenario.id}/run`,
      { digest: scenario.digest, threadId: null },
    );
    const run = await waitForCounterexampleRun(service, projectId, started, { timeoutMs: 120_000, pollMs: 500 });
    // Cost ceiling: the P6 fixtures plan at most two bounded schedules.
    expectRepeatablePass(run, { maxSchedules: 2, snippetLimit: 1200, checkSamples: false });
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
