/**
 * Counterexamples discovery demonstration (calibration fixture).
 *
 * A real product run over the code-owned calibration fixture: the browser runner serves the
 * hand-authored broken Reviews page (`fixtures/reviews.html`, mode `broken`) through the same
 * frame observer and runner protocol as the clean real Reviews page. The page's header moves to
 * #42 one frame batch before its body and enabled actions follow, then settles correctly; the
 * product must find that transient mismatch, shrink it, repeat it, create one finding and inline
 * event, and render the finding card in the thread.
 *
 * This is calibration / negative-control scaffolding, not a production app or a claim that the
 * shipped Reviews page is broken: the healthy page is proven by
 * `counterexamples-runner.spec.ts`, which must keep passing.
 */
import { expect, test } from "@playwright/test";
import { mkdirSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";
import type { WireThreadEvent } from "../../../src/api/types";
import { REVIEWS_CALIBRATION_FIXTURE_DIGEST } from "./fixtures";
import { startProject, type Service } from "../service";

const WEB = resolve(import.meta.dirname, "../../..");
const RUNNER = resolve(WEB, "e2e/counterexamples/runner/runner.mjs");
const EVIDENCE_DIR = resolve(import.meta.dirname, "../../../test-results/discovery-demo");
const FIXTURE_WIRE = "reviewsSwitchIdentityFixture";

interface Sample {
  seq: number;
  tMs: number;
  phase: string;
  selected?: string;
  detail?: string;
  body?: string;
  actions: string[];
  loading: boolean;
  completed: boolean;
}

interface ScheduleResult {
  id: number;
  label: string;
  outcome: string;
  replyOrder: string[];
  violation?: string;
  reason?: string;
  samples: number;
  durationMs: number;
  completed: boolean;
}

interface RunReport {
  confidence: string;
  schedulesPlanned: number;
  schedulesRun: number;
  elapsedMs: number;
  budgetMs: number;
  results: ScheduleResult[];
  reduced?: {
    steps: { kind: string; item?: string }[];
    replyOrder: string[];
    repeats: number;
    failures: number;
    violation?: string;
    earliest?: Sample;
    timeline: Sample[];
  };
}

interface RunAnswer {
  id: string;
  status: string;
  error?: string;
  fixture: string;
  fixtureDigest: string;
  report?: RunReport;
  threadId?: string;
  startedAt?: string;
  finishedAt?: string;
}

interface FindingAnswer {
  id: string;
  digest: string;
  state: string;
  confidence: string;
  violation: string;
  summary: string;
  title: string;
  scenarioId: string;
  scenarioVersion: number;
  scenarioDigest: string;
  runId: string;
  threadId?: string;
  reduced?: { timeline?: Sample[] };
  earliest?: Sample;
}

interface ScenarioAnswer {
  id: string;
  version: number;
  digest: string;
  status: string;
  fixtureDigest: string;
  spec: { fixture: string };
}

interface ProjectAnswer {
  runner: {
    available: boolean;
    reason?: string;
    capabilities?: {
      name: string;
      version: string;
      maxSchedules: number;
      budgetMs: number;
      fixtures: { fixture: string; version: string; digest: string }[];
    };
  };
  findings: FindingAnswer[];
  scenarios: ScenarioAnswer[];
  runs: RunAnswer[];
}

interface DecisionsAnswer {
  decisions: unknown[];
}

function writeEvidence(name: string, value: unknown): void {
  mkdirSync(EVIDENCE_DIR, { recursive: true });
  writeFileSync(join(EVIDENCE_DIR, name), JSON.stringify(value, null, 2) + "\n");
}

test.describe("Counterexamples discovery demonstration", () => {
  let service: Service;
  let projectId = "";

  test.beforeAll(async () => {
    const started = await startProject({
      crewPreview: true,
      fakeEngines: true,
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
    await service?.stop();
  });

  test("a real run finds the calibration fixture's transient mismatch and renders the finding card", async ({ page }) => {
    test.setTimeout(300_000);
    const thread = await service.api<{ id: string }>("POST", "/api/threads", {
      project_id: projectId,
      engine: "codex",
      title: "Counterexample discovery demo",
      model: null,
      worktree: null,
      skill_profile: null,
    });

    const draft = {
      title: "Switching reviews keeps the detail and enabled actions on the selected pull request",
      spec: {
        fixture: FIXTURE_WIRE,
        items: [
          { key: "old", label: "#41", title: "First review" },
          { key: "new", label: "#42", title: "Second review" },
        ],
        rule: "identity",
        steps: [{ kind: "open" }, { kind: "select", item: "old" }, { kind: "select", item: "new" }],
        cache: "cold",
      },
    };
    const scenario = await service.api<ScenarioAnswer>(
      "POST",
      `/api/crew/projects/${projectId}/counterexamples/scenarios`,
      draft,
    );
    expect(scenario.version).toBe(1);
    expect(scenario.status).toBe("active");
    expect(scenario.spec.fixture).toBe(FIXTURE_WIRE);
    expect(scenario.fixtureDigest).toBe(REVIEWS_CALIBRATION_FIXTURE_DIGEST);

    // The runner advertises the calibration fixture under the same digest the core binds.
    const before = await service.api<ProjectAnswer>("GET", `/api/crew/projects/${projectId}/counterexamples`);
    expect(before.runner.available, before.runner.reason ?? "").toBe(true);
    expect(before.runner.capabilities?.name).toBe("orbyn-browser-runner");
    expect(before.runner.capabilities?.maxSchedules).toBe(8);
    expect(before.runner.capabilities?.budgetMs).toBe(120_000);
    const advertised = before.runner.capabilities?.fixtures.find((one) => one.fixture === FIXTURE_WIRE);
    expect(advertised?.digest).toBe(REVIEWS_CALIBRATION_FIXTURE_DIGEST);

    const started = await service.api<RunAnswer>(
      "POST",
      `/api/crew/projects/${projectId}/counterexamples/scenarios/${scenario.id}/run`,
      { digest: scenario.digest, threadId: thread.id },
    );
    expect(started.status).toBe("running");
    const pollStarted = Date.now();
    let run: RunAnswer = started;
    while (Date.now() - pollStarted < 150_000) {
      run = await service.api<RunAnswer>("GET", `/api/crew/projects/${projectId}/counterexamples/runs/${started.id}`);
      if (run.status !== "running" && run.status !== "proposed") break;
      await new Promise((done) => setTimeout(done, 1000));
    }
    const polledMs = Date.now() - pollStarted;
    const report = run.report;
    writeEvidence("run-report.json", {
      capturedAt: new Date().toISOString(),
      threadId: thread.id,
      scenario: {
        id: scenario.id,
        version: scenario.version,
        digest: scenario.digest,
        fixture: scenario.spec.fixture,
        fixtureDigest: scenario.fixtureDigest,
      },
      run: { id: run.id, status: run.status, error: run.error, startedAt: run.startedAt, finishedAt: run.finishedAt, polledMs },
      timings: report
        ? {
            budgetMs: report.budgetMs,
            elapsedMs: report.elapsedMs,
            schedulesPlanned: report.schedulesPlanned,
            schedulesRun: report.schedulesRun,
            scheduleDurationsMs: report.results.map((result) => ({
              id: result.id,
              label: result.label,
              durationMs: result.durationMs,
              outcome: result.outcome,
            })),
            totalScheduleDurationsMs: report.results.reduce((sum, result) => sum + result.durationMs, 0),
          }
        : null,
      report,
    });

    expect(
      run.status,
      JSON.stringify({ status: run.status, error: run.error, report: report ? { elapsedMs: report.elapsedMs, planned: report.schedulesPlanned, ran: report.schedulesRun, results: report.results.map((one) => [one.label, one.outcome, one.reason]) } : null }),
    ).toBe("failed");
    expect(run.error).toBeUndefined();
    expect(run.fixture).toBe(FIXTURE_WIRE);
    expect(run.fixtureDigest).toBe(REVIEWS_CALIBRATION_FIXTURE_DIGEST);
    expect(report).toBeDefined();
    if (!report) return;
    expect(report.confidence).toBe("repeatable");
    expect(report.budgetMs).toBe(120_000);
    expect(report.elapsedMs).toBeLessThanOrEqual(120_000);
    expect(report.schedulesPlanned).toBeGreaterThan(1);
    expect(report.schedulesRun).toBe(report.schedulesPlanned);
    expect(report.results.some((result) => result.outcome === "fail")).toBe(true);
    expect(report.results.every((result) => result.samples > 0)).toBe(true);
    // The out-of-order schedule released the requested item first and the earlier reply last.
    expect(
      report.results.some((result) => result.replyOrder[0] === "new" && result.replyOrder[1] === "old"),
      JSON.stringify(report.results.map((result) => [result.label, result.replyOrder])),
    ).toBe(true);

    // The failure was reduced to the single selection that still breaks identity, then repeated.
    const reduced = report.reduced;
    expect(reduced).toBeDefined();
    if (!reduced) return;
    expect(reduced.violation).toBe("bodyMismatch");
    expect(reduced.repeats).toBe(3);
    expect(reduced.failures).toBe(3);
    expect(reduced.steps).toEqual([{ kind: "open" }, { kind: "select", item: "new" }]);
    expect(reduced.earliest?.detail).toBe("new");
    expect(reduced.earliest?.body).toBe("old");
    expect(reduced.timeline.length).toBeGreaterThan(0);
    const mismatch = reduced.timeline.find((frame) => frame.detail === "new" && frame.body === "old");
    expect(mismatch, JSON.stringify(reduced.timeline.slice(0, 8))).toBeDefined();
    expect(mismatch?.selected).toBe("new");
    expect(mismatch?.actions).toEqual(["old"]);
    expect(mismatch?.loading).toBe(false);
    expect(mismatch?.completed).toBe(false);

    // Exactly one open finding in the project view; nothing in the decision log.
    await expect
      .poll(async () => (await service.api<ProjectAnswer>("GET", `/api/crew/projects/${projectId}/counterexamples`)).findings.length, { timeout: 20_000 })
      .toBe(1);
    const after = await service.api<ProjectAnswer>("GET", `/api/crew/projects/${projectId}/counterexamples`);
    expect(after.findings).toHaveLength(1);
    const finding = after.findings[0]!;
    expect(finding.state).toBe("open");
    expect(finding.confidence).toBe("repeatable");
    expect(finding.violation).toBe("bodyMismatch");
    expect(finding.runId).toBe(run.id);
    expect(finding.scenarioId).toBe(scenario.id);
    expect(finding.scenarioVersion).toBe(1);
    expect(finding.scenarioDigest).toBe(scenario.digest);
    expect(finding.threadId).toBe(thread.id);
    expect(finding.summary).toContain("#42");
    expect(finding.summary).toContain("#41");
    expect(finding.summary).toMatch(/detail header named #42/);
    expect(finding.summary).toMatch(/visible body belonged to #41/);
    expect(finding.reduced?.timeline?.some((frame) => frame.detail === "new" && frame.body === "old")).toBe(true);
    writeEvidence("finding.json", {
      finding,
      projectView: {
        findingCount: after.findings.length,
        scenarioCount: after.scenarios.length,
        scenarioIds: after.scenarios.map((one) => one.id),
      },
    });

    const decisions = await service.api<DecisionsAnswer>("GET", `/api/crew/projects/${projectId}/decisions`);
    expect(decisions.decisions).toHaveLength(0);

    // The persisted thread event carries the finding ids and a plain fallback message.
    const fallbackId = `crew-counterexample-${finding.id}`;
    const events = await service.events(
      thread.id,
      (wire) => wire.event.type === "TEXT_MESSAGE_END" && wire.event.messageId === fallbackId,
      30_000,
    );
    writeEvidence("thread-events.json", events);
    const custom = events.filter(
      (wire): wire is WireThreadEvent & { event: { type: "CUSTOM"; name: string; value: Record<string, unknown> } } =>
        wire.event.type === "CUSTOM" && wire.event.name === "crew.counterexample_finding",
    );
    expect(custom).toHaveLength(1);
    const payload = custom[0]!.event.value;
    expect(payload.findingId).toBe(finding.id);
    expect(payload.projectId).toBe(projectId);
    expect(payload.scenarioId).toBe(scenario.id);
    expect(payload.scenarioVersion).toBe(1);
    expect(payload.runId).toBe(run.id);
    expect(payload.violation).toBe("bodyMismatch");
    expect(payload.confidence).toBe("repeatable");
    expect(payload.summary).toBe(finding.summary);
    expect(payload.reducedSteps).toBe(2);
    expect(payload.messageId).toBe(fallbackId);
    const fallbackText = events
      .filter((wire) => wire.event.type === "TEXT_MESSAGE_CONTENT" && wire.event.messageId === fallbackId)
      .map((wire) => (wire.event.type === "TEXT_MESSAGE_CONTENT" ? wire.event.delta : ""))
      .join("");
    expect(events.some((wire) => wire.event.type === "TEXT_MESSAGE_START" && wire.event.messageId === fallbackId)).toBe(true);
    expect(fallbackText).toContain("**Counterexample**");
    expect(fallbackText).toContain(finding.title);
    expect(fallbackText).toContain(finding.summary);

    // Reopen the thread: the persisted event renders the inline card and its recorded replay.
    await page.goto(`${service.page}#/threads/${thread.id}`);
    const card = page.getByRole("article", { name: /Counterexample finding/ });
    await expect(card).toBeVisible({ timeout: 30_000 });
    await expect(card.getByRole("heading", { name: draft.title })).toBeVisible();
    await expect(card.getByText("Fails", { exact: true })).toBeVisible();
    await expect(card.getByText(finding.summary)).toBeVisible();
    await expect(card.getByText("3 of 3 repeats").first()).toBeVisible();
    const replayButton = card.getByRole("button", { name: /Play 3 s replay/ });
    await expect(replayButton).toHaveAttribute("aria-expanded", "false");
    await replayButton.click();
    const replay = card.getByRole("region", { name: "Replay" });
    await expect(replay).toBeVisible();
    const frame = replay.getByRole("img", { name: /Mismatch: the header says #42/ });
    await expect(frame).toBeVisible();
    await expect(frame).toHaveAttribute("aria-label", /the body belongs to #41/);
    await expect(replay.getByRole("group", { name: "Replay controls" })).toBeVisible();
    const caption = replay.getByRole("status");
    await expect(caption).toContainText("Mismatch: the header says #42");
    await expect(caption).toContainText("the body belongs to #41");
    await expect(replay.getByText("The replay as text")).toBeVisible();
    mkdirSync(EVIDENCE_DIR, { recursive: true });
    // Capture the card before the long text list is expanded, so the evidence shows the pill,
    // title, summary, mismatch frame and controls in one readable image.
    await card.screenshot({ path: join(EVIDENCE_DIR, "finding-card.png") });
    await page.screenshot({ path: join(EVIDENCE_DIR, "thread-page.png") });
    await replay.getByText("The replay as text").click();
    const textFrames = replay.locator("details.ce-text ol li");
    await expect(textFrames.filter({ hasText: "the body belongs to #41" }).first()).toBeVisible();
    await expect(textFrames.filter({ hasText: /header says #42/ }).first()).toBeVisible();
    await page.screenshot({ path: join(EVIDENCE_DIR, "thread-replay-text.png") });
  });
});
