import { execFileSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { expect, test, type Page } from "@playwright/test";
import type { CrewEvalSamples } from "../../src/generated/CrewEvalSamples";
import type { CrewResult } from "../../src/generated/CrewResult";
import type { FlowRunPage } from "../../src/generated/FlowRunPage";
import type { FlowTaskArtifacts } from "../../src/generated/FlowTaskArtifacts";
import type { FlowTaskDetail } from "../../src/generated/FlowTaskDetail";
import { libraryReady, startService, type Service } from "./service";

/**
 * #2854: `licence_scan` through the real `orbynd` service, fake Claude worker and real browser UI.
 *
 * The worker commits in the project checkout; the service reads `.orbyn/crew.json` (`licences.allowed`) at the task's
 * starting commit and runs `licence_scan` offline against installed dependencies in the checkout, then records `Evidence`,
 * `Result`, `FlowTaskArtifacts` and `FlowRunPage` and delivers `<crew-result>` to the lead thread.
 *
 * Covered here:
 * - Pass: only licences allowed by `.orbyn/crew.json` (`MIT`, `MIT OR GPL-3.0-only` with `MIT` allowed) -> check outcome
 *   `pass`, task reaches `passed`, `not_verified` is empty, lead receives final `CrewResult` with `state: "passed"`, and
 *   the Flow task, Artifacts and Run pages render it.
 * - Fail: a disallowed (`GPL-3.0-only`) and an unknown/missing-licence dependency present -> check outcome `fail` with a
 *   retained `log` artifact on `Evidence`, the worker's retry prompt carries the failure reason naming the offending
 *   packages, repeated failure stops the task (`stop_reason: "repeated_failure"`), lead receives final `CrewResult` with
 *   `state: "stopped"`, and the Flow task, Artifacts (including the `log` artifact hash) and Run pages render it.
 *
 * The unconfigured case (no `licences.allowed` -> `skipped` / `needs_person`) is covered in `crew-needs-you-mac.spec.ts`.
 * Crew workers run on macOS only, so this spec skips elsewhere.
 */

test.describe.configure({ mode: "serial" });
test.skip(process.platform !== "darwin", "A crew worker runs on macOS only.");

const WINDOW = { width: 1500, height: 1000 };
const PAGE_READY = 30_000;
const CHECK_ID = "chk-licence";
const PROVES = "Every dependency licence is allowed.";

let root: string;
let project: string;
let launchLog: string;
let service: Service;
let projectId: string;
let originalTmpdir: string | undefined;

interface LaunchEntry {
  mode: string;
  args: string[];
  thread_id?: string | null;
}

const git = (cwd: string, ...args: string[]) =>
  execFileSync("git", args, { cwd, encoding: "utf8" }).trim();

function writeJson(path: string, value: unknown): void {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, JSON.stringify(value, null, 2));
}

function readLaunches(): LaunchEntry[] {
  if (!existsSync(launchLog)) return [];
  return readFileSync(launchLog, "utf8")
    .split("\n")
    .filter((line) => line.trim() !== "")
    .map((line) => JSON.parse(line) as LaunchEntry);
}

test.beforeAll(async () => {
  // A worker is restricted to paths that resolve without a link, and macOS reaches the temp folder through /var -> /private/var.
  originalTmpdir = process.env.TMPDIR;
  process.env.TMPDIR = realpathSync(tmpdir());
  root = mkdtempSync(join(tmpdir(), "orbyn-licence-scan-"));
  project = join(root, "project");
  launchLog = join(root, "launches.jsonl");
  mkdirSync(project);

  git(project, "init", "-q", "-b", "main");
  git(project, "config", "user.email", "test@example.com");
  git(project, "config", "user.name", "Test");
  git(project, "config", "commit.gpgsign", "false");

  writeJson(join(project, ".orbyn/crew.json"), {
    licences: { allowed: ["MIT", "Apache-2.0"] },
  });
  writeJson(join(project, "package.json"), {
    name: "licence-scan-fixture",
    version: "1.0.0",
    dependencies: {
      "good-mit": "1.0.0",
      "good-or": "1.0.0",
    },
  });
  writeJson(join(project, "node_modules/good-mit/package.json"), {
    name: "good-mit",
    version: "1.0.0",
    license: "MIT",
  });
  writeJson(join(project, "node_modules/good-or/package.json"), {
    name: "good-or",
    version: "1.0.0",
    license: "(MIT OR GPL-3.0-only)",
  });
  git(project, "add", "-f", ".");
  git(project, "commit", "-q", "-m", "base allowed dependencies");

  service = await startService({
    crewPreview: true,
    fakeEngines: true,
    engineLaunchLog: launchLog,
    env: { ORBYN_FAKE_CHECKOUT: project },
  });
  for (const name of ["claude", "codex"]) {
    mkdirSync(join(dirname(service.dataDir), name), { recursive: true });
  }
  await libraryReady(service);

  const added = await service.api<{ id: string }>("POST", "/api/projects/add", {
    path: project,
  });
  projectId = added.id;
  await service.api("POST", `/api/projects/${projectId}/trust`);
  await service.api("PUT", "/api/crew/autopilot/mode", {
    scope: "default",
    mode: "off",
  });
});

test.afterAll(async () => {
  await service?.stop();
  if (root) rmSync(root, { recursive: true, force: true });
  if (originalTmpdir === undefined) delete process.env.TMPDIR;
  else process.env.TMPDIR = originalTmpdir;
});

async function startLicenceTask(
  outcome: string,
  file: string,
  turns: number,
): Promise<{ task: string; crew: string }> {
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId,
    engine: "codex",
    title: "Licence scan lead",
  });
  const call = {
    brief: {
      kind: "implement",
      outcome,
      inputs: [],
      files: [{ path: file, mode: "write" }],
      allowed_effects: ["read_repo", "write_leased"],
      stop_when: ["The file is committed."],
      budget: { turns, minutes: 10 },
      engine: { id: "claude", model: "default", assigned_by: "lead" },
    },
    answer_key: {
      checks: [
        {
          id: CHECK_ID,
          kind: "licence_scan",
          params: {},
          proves: PROVES,
        },
      ],
      protected_paths: [],
    },
  };
  await service.api("POST", `/api/threads/${thread.id}/runs`, {
    prompt: `[mcp-call:crew_start]${JSON.stringify(call)}[/mcp-call]`,
  });
  await expect
    .poll(
      async () =>
        (
          await service.api<{ last_run_state: string | null }>(
            "GET",
            `/api/threads/${thread.id}`,
          )
        ).last_run_state,
      { timeout: 30_000 },
    )
    .toBe("completed");

  const board = await service.api<{
    columns: { cards: { id: string; name: string }[] }[];
  }>("GET", `/api/crew/flow/board?crew=${encodeURIComponent(thread.id)}`);
  const card = board.columns
    .flatMap((column) => column.cards)
    .find((one) => one.name === outcome);
  expect(card, "the started task appears on its crew's board").toBeTruthy();
  return { task: card!.id, crew: thread.id };
}

async function waitForCrewResult(crew: string, task: string): Promise<CrewResult> {
  let matched: CrewResult | null = null;
  await expect
    .poll(
      () => {
        for (const entry of readLaunches()) {
          if (entry.mode !== "codex-turn" || entry.thread_id !== crew) continue;
          const params = JSON.parse(entry.args[0] ?? "{}") as {
            input?: { text?: string }[];
          };
          const text = params.input?.[0]?.text ?? "";
          const marker = `brief="${task}"`;
          if (!text.includes("<crew-result") || !text.includes(marker)) continue;
          const start = text.indexOf(">", text.indexOf("<crew-result"));
          const end = text.indexOf("</crew-result>", start);
          if (start === -1 || end === -1) continue;
          const json = text
            .slice(start + 1, end)
            .trim()
            .replaceAll("&lt;", "<")
            .replaceAll("&amp;", "&");
          matched = JSON.parse(json) as CrewResult;
          return true;
        }
        return false;
      },
      { timeout: 30_000 },
    )
    .toBe(true);
  return matched!;
}

async function waitForSample(task: string): Promise<CrewEvalSamples> {
  let latest: CrewEvalSamples | undefined;
  await expect
    .poll(
      async () => {
        latest = await service.api<CrewEvalSamples>(
          "GET",
          `/api/crew/tasks/${encodeURIComponent(task)}/samples`,
        );
        return latest.samples[0]?.outcome ?? null;
      },
      { timeout: 30_000 },
    )
    .not.toBeNull();
  return latest!;
}

async function verifyTaskScreens(
  page: Page,
  task: string,
  opts: {
    taskState: "passed" | "stopped";
    runStateWord: "Passed" | "Stopped";
    stageText: "1 of 1" | "BuildFailed";
    gateReason: string;
    checkOutcome: "pass" | "fail";
    runSummary: "1 of 1 passed" | "No check result yet.";
    commit: string;
    expectLogArtifact: boolean;
  },
): Promise<void> {
  await page.goto(`${service.page}#/crew/flow/task/${encodeURIComponent(task)}`);
  const flow = page.getByRole("region", { name: "Flow" });
  try {
    await expect(flow).toBeVisible({ timeout: 10_000 });
  } catch {
    // Under ORBYN_E2E_BUILT_UI=0, Vite can answer 504 (Outdated Optimize Dep) on cold start while re-bundling deps.
    await page.reload();
    await expect(flow).toBeVisible({ timeout: PAGE_READY });
  }
  await expect(flow.locator(".fv-crumb")).toContainText(opts.taskState, {
    timeout: PAGE_READY,
  });
  await expect(
    flow.getByRole("list", { name: "Stages" }),
  ).toContainText(opts.stageText);
  await expect(flow.getByRole("region", { name: "Gates" })).toContainText(
    opts.gateReason,
  );

  // Evidence / Check results on the Artifacts screen
  await flow.getByRole("button", { name: "Artifacts", exact: true }).click();
  const checkResults = page.getByRole("region", { name: "Check results" });
  await expect(checkResults).toBeVisible({ timeout: PAGE_READY });
  await expect(checkResults).toContainText(
    `licence scan · ${CHECK_ID} · ${opts.checkOutcome}`,
  );
  if (opts.expectLogArtifact) {
    const artifacts = checkResults
      .getByRole("list", { name: "Artifacts this check named" })
      .first();
    await expect(artifacts).toBeVisible();
    await expect(artifacts).toContainText(/log.*sha256:/);
  } else {
    await expect(checkResults).toContainText("No check named an artifact.");
  }

  // Run page screen
  await page.getByRole("button", { name: "Task", exact: true }).click();
  await flow.getByRole("button", { name: "Run page", exact: true }).click();
  const runPage = page.getByRole("region", { name: "Run page" });
  await expect(runPage).toBeVisible({ timeout: PAGE_READY });
  await expect(runPage).toContainText(opts.runStateWord, {
    timeout: PAGE_READY,
  });
  if (opts.runStateWord === "Stopped") {
    await expect(runPage.getByRole("alert")).toContainText(
      "Stopped: this run did not pass.",
    );
  }
  await expect(runPage).toContainText(opts.runSummary);
  await expect(runPage).toContainText(
    `${opts.checkOutcome} licence_scan: ${CHECK_ID}`,
  );
  await expect(runPage).toContainText(`Proves: ${PROVES}`);
  await expect(runPage).toContainText("Nothing was recorded as not verified.");
  await expect(runPage).toContainText(opts.commit);
}

test("licence_scan passes against .orbyn/crew.json licences.allowed and reports Result, Evidence and Run end to end", async ({
  page,
}) => {
  test.setTimeout(240_000);
  await page.setViewportSize(WINDOW);

  const outcome =
    "Write pass.txt, commit it and report it. [crew-worker:pass.txt:added pass.txt]";
  const { task, crew } = await startLicenceTask(outcome, "pass.txt", 10);

  let runPage!: FlowRunPage;
  await expect
    .poll(
      async () => {
        runPage = await service.api<FlowRunPage>(
          "GET",
          `/api/crew/flow/tasks/${encodeURIComponent(task)}/run`,
        );
        return runPage.state === "passed" && Boolean(runPage.commit);
      },
      { timeout: 90_000 },
    )
    .toBe(true);

  expect(runPage.finished).toBe(true);
  expect(runPage.not_verified).toEqual([]);
  expect(runPage.checks).toHaveLength(1);
  expect(runPage.checks[0]).toMatchObject({
    label: `licence_scan: ${CHECK_ID}`,
    outcome: "pass",
    proves: PROVES,
    commit: runPage.commit,
  });

  const result = await waitForCrewResult(crew, task);
  expect(result.state).toBe("passed");
  expect(result.final).toBe(true);
  expect(result.not_verified).toEqual([]);
  expect(result.commit).toBe(runPage.commit);
  expect(result.checks).toHaveLength(1);
  expect(result.checks[0]!.check).toBe(CHECK_ID);
  expect(result.checks[0]!.outcome).toBe("pass");
  expect(result.checks[0]!.evidence).toMatch(/^sha256:/);

  const detail = await service.api<FlowTaskDetail>(
    "GET",
    `/api/crew/flow/tasks/${encodeURIComponent(task)}`,
  );
  expect(detail.row.state).toBe("passed");
  expect(
    detail.gates.some(
      (gate) =>
        gate.stage === "checks" &&
        gate.decision === "pass" &&
        gate.reason === "All 1 runnable checks passed.",
    ),
  ).toBe(true);

  const artifacts = await service.api<FlowTaskArtifacts>(
    "GET",
    `/api/crew/flow/tasks/${encodeURIComponent(task)}/artifacts`,
  );
  expect(artifacts.checks).toHaveLength(1);
  expect(artifacts.checks[0]).toMatchObject({
    id: CHECK_ID,
    kind: "licence_scan",
    outcome: "pass",
    commit: runPage.commit,
    artifacts: [],
  });

  const samples = await waitForSample(task);
  expect(samples.samples[0]?.outcome).toBe("passed");

  await verifyTaskScreens(page, task, {
    taskState: "passed",
    runStateWord: "Passed",
    stageText: "1 of 1",
    gateReason: "All 1 runnable checks passed.",
    checkOutcome: "pass",
    runSummary: "1 of 1 passed",
    commit: runPage.commit!,
    expectLogArtifact: false,
  });
});

test("licence_scan fails when a disallowed or unknown licence appears and reports Result, Evidence and Run end to end", async ({
  page,
}) => {
  test.setTimeout(240_000);
  await page.setViewportSize(WINDOW);

  // Add a disallowed (GPL-3.0-only) and an unknown/missing-licence dependency to the project before starting the task.
  writeJson(join(project, "package.json"), {
    name: "licence-scan-fixture",
    version: "1.0.0",
    dependencies: {
      "good-mit": "1.0.0",
      "good-or": "1.0.0",
      copyleft: "3.0.0",
      unlicensed: "1.0.0",
    },
  });
  writeJson(join(project, "node_modules/copyleft/package.json"), {
    name: "copyleft",
    version: "3.0.0",
    license: "GPL-3.0-only",
  });
  writeJson(join(project, "node_modules/unlicensed/package.json"), {
    name: "unlicensed",
    version: "1.0.0",
  });
  git(project, "add", "-f", ".");
  git(project, "commit", "-q", "-m", "add disallowed and unlicensed dependencies");

  const outcome =
    "Write fail.txt, commit it and report it. [crew-worker:fail.txt:added fail.txt]";
  const { task, crew } = await startLicenceTask(outcome, "fail.txt", 10);

  let runPage!: FlowRunPage;
  await expect
    .poll(
      async () => {
        runPage = await service.api<FlowRunPage>(
          "GET",
          `/api/crew/flow/tasks/${encodeURIComponent(task)}/run`,
        );
        return runPage.state === "stopped" && Boolean(runPage.commit);
      },
      { timeout: 120_000 },
    )
    .toBe(true);

  expect(runPage.finished).toBe(true);
  expect(runPage.not_verified).toEqual([]);
  expect(runPage.checks).toHaveLength(1);
  expect(runPage.checks[0]).toMatchObject({
    label: `licence_scan: ${CHECK_ID}`,
    outcome: "fail",
    proves: PROVES,
    commit: runPage.commit,
  });

  const result = await waitForCrewResult(crew, task);
  expect(result.state).toBe("stopped");
  expect(result.final).toBe(true);
  expect(result.stop_reason).toBe("repeated_failure");
  expect(result.not_verified).toEqual([]);
  expect(result.commit).toBe(runPage.commit);
  expect(result.checks).toHaveLength(1);
  expect(result.checks[0]!.check).toBe(CHECK_ID);
  expect(result.checks[0]!.outcome).toBe("fail");
  expect(result.checks[0]!.evidence).toMatch(/^sha256:/);

  // The retry prompt delivered to the worker reports the disallowed/unknown dependency findings without leaking crew.json.
  const claudePrompts = readLaunches()
    .filter((entry) => entry.mode === "claude-prompt")
    .map((entry) => entry.args[0] ?? "");
  const retryPrompt = claudePrompts.find((prompt) =>
    prompt.includes("Verification failed. Fix this and call crew_report again."),
  );
  expect(retryPrompt, `claude prompts: ${JSON.stringify(claudePrompts)}`).toBeDefined();
  expect(retryPrompt).toContain(
    "2 dependency licence(s) are unknown or not allowed",
  );
  expect(retryPrompt).toContain("npm:copyleft@3.0.0");
  expect(retryPrompt).toContain("npm:unlicensed@1.0.0");

  const detail = await service.api<FlowTaskDetail>(
    "GET",
    `/api/crew/flow/tasks/${encodeURIComponent(task)}`,
  );
  expect(detail.row.state).toBe("stopped");
  expect(
    detail.gates.some(
      (gate) =>
        gate.stage === "checks" &&
        gate.decision === "fail" &&
        gate.reason === "1 of 1 checks did not pass.",
    ),
  ).toBe(true);

  const artifacts = await service.api<FlowTaskArtifacts>(
    "GET",
    `/api/crew/flow/tasks/${encodeURIComponent(task)}/artifacts`,
  );
  expect(artifacts.checks.length).toBeGreaterThanOrEqual(1);
  for (const check of artifacts.checks) {
    expect(check).toMatchObject({
      id: CHECK_ID,
      kind: "licence_scan",
      outcome: "fail",
    });
    expect(
      check.artifacts.some(
        (artifact) =>
          artifact.kind === "log" && /^sha256:/.test(artifact.hash),
      ),
    ).toBe(true);
  }

  const samples = await waitForSample(task);
  expect(samples.samples[0]?.outcome).toBe("stopped");
  expect(samples.samples[0]?.stop_reason).toBe("repeated_failure");

  await verifyTaskScreens(page, task, {
    taskState: "stopped",
    runStateWord: "Stopped",
    stageText: "BuildFailed",
    gateReason: "1 of 1 checks did not pass.",
    checkOutcome: "fail",
    runSummary: "No check result yet.",
    commit: runPage.commit!,
    expectLogArtifact: true,
  });
});
