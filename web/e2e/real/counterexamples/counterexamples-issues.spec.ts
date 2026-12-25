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

// Positive control for the Issues browser fixture: the real Issues page is clean under the same
// frame rule and bounded schedules. The negative controls live in issues-fixtures.spec.ts.
test.describe("Counterexamples Issues browser runner", () => {
  let service: Service;
  let projectId = "";

  test.beforeAll(async () => {
    ({ service, projectId } = await startCounterexamplesRunner());
  });

  test.afterAll(async () => {
    await service.stop();
  });

  test("a clean Issues page passes every bounded schedule with repeatable evidence", async () => {
    test.setTimeout(240_000);
    const before = await service.api<ProjectAnswer>("GET", `/api/crew/projects/${projectId}/counterexamples`);
    expect(before.runner.available, before.runner.reason ?? "").toBe(true);
    expect(before.runner.capabilities?.fixtures?.map((one) => one.fixture)).toContain("issuesSwitchIdentity");
    const scenario = await service.api<CounterexampleScenarioAnswer>(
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
    const started = await service.api<CounterexampleRunAnswer>(
      "POST",
      `/api/crew/projects/${projectId}/counterexamples/scenarios/${scenario.id}/run`,
      { digest: scenario.digest, threadId: null },
    );
    expect(started.status).toBe("running");
    const run = await waitForCounterexampleRun(service, projectId, started);
    expectRepeatablePass(run, { minSchedules: 2 });
    const after = await service.api<ProjectAnswer>("GET", `/api/crew/projects/${projectId}/counterexamples`);
    expect(after.findings).toHaveLength(0);
  });
});
