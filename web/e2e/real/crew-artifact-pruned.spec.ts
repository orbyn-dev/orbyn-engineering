import { execFileSync } from "node:child_process";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { expect, test } from "@playwright/test";
import type { FlowRunPage } from "../../src/generated/FlowRunPage";
import type { FlowTaskArtifacts } from "../../src/generated/FlowTaskArtifacts";
import { startService, type Service } from "./service";

/**
 * #2742 (`flow-artifact-pruned`): closed-task artifact pruning end to end against the real
 * `orbynd` service, fake Claude worker, and Playwright UI.
 *
 * Crew workers run only on macOS, so this spec skips on every other platform.
 */

test.describe.configure({ mode: "serial" });
test.skip(process.platform !== "darwin", "A crew worker runs on macOS only.");

const WINDOW = { width: 1500, height: 1000 };
const PAGE_READY = 30_000;

let root: string;
let project: string;
let service: Service;
let projectId: string;
let token: string;
let originalTmpdir: string | undefined;

const git = (cwd: string, ...args: string[]) =>
  execFileSync("git", args, { cwd, encoding: "utf8" }).trim();

async function rawCall(
  method: string,
  path: string,
  opts: { body?: unknown; personKey?: string | null } = {},
): Promise<{ status: number; body: Record<string, unknown> }> {
  const headers: Record<string, string> = {
    Authorization: `Bearer ${token}`,
  };
  if (opts.body !== undefined) headers["Content-Type"] = "application/json";
  if (opts.personKey) headers["x-orbyn-person"] = opts.personKey;
  const response = await fetch(`${service.url}${path}`, {
    method,
    headers,
    body: opts.body === undefined ? undefined : JSON.stringify(opts.body),
  });
  const text = await response.text();
  return {
    status: response.status,
    body: (text ? JSON.parse(text) : {}) as Record<string, unknown>,
  };
}

async function personApi<T = unknown>(method: string, path: string, body?: unknown): Promise<T> {
  const res = await rawCall(method, path, { body, personKey: service.personKey });
  if (res.status < 200 || res.status >= 300) {
    throw new Error(`${method} ${path}: ${res.status} ${JSON.stringify(res.body)}`);
  }
  return res.body as T;
}

test.beforeAll(async () => {
  originalTmpdir = process.env.TMPDIR;
  process.env.TMPDIR = realpathSync(tmpdir());
  root = mkdtempSync(join(tmpdir(), "orbyn-artifact-pruned-"));
  project = join(root, "project");
  mkdirSync(join(project, ".orbyn"), { recursive: true });

  git(project, "init", "-q", "-b", "main");
  git(project, "config", "user.email", "test@example.com");
  git(project, "config", "user.name", "Test");
  git(project, "config", "commit.gpgsign", "false");
  writeFileSync(join(project, "README.md"), "# Artifact retention test\n");
  writeFileSync(join(project, ".orbyn/crew.json"), JSON.stringify({}));
  git(project, "add", "-f", ".");
  git(project, "commit", "-q", "-m", "initial commit");

  service = await startService({
    crewPreview: true,
    fakeEngines: true,
    parentStdin: true,
    enforcePersonKey: true,
    env: { ORBYN_FAKE_CHECKOUT: project },
  });
  token = new URL(service.page).searchParams.get("token") ?? "";
  expect(token).not.toBe("");
  expect(service.personKey).toBeTruthy();

  for (const name of ["claude", "codex"]) {
    mkdirSync(join(dirname(service.dataDir), name), { recursive: true });
  }
  const workspace = await service.api<{ library?: { snapshot?: boolean } }>(
    "GET",
    "/api/workspace",
  );
  if (workspace.library?.snapshot) {
    await personApi("POST", "/api/workspace/setup", {});
  }

  const added = await personApi<{ id: string }>("POST", "/api/projects/add", {
    path: project,
  });
  projectId = added.id;
  await personApi("POST", `/api/projects/${projectId}/trust`);
  await personApi("PUT", "/api/crew/autopilot/mode", {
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

async function startTask(
  outcome: string,
  file: string,
  check: { id: string; run: string; proves: string },
): Promise<string> {
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId,
    engine: "codex",
    title: "Artifact prune lead",
  });
  const call = {
    brief: {
      kind: "implement",
      outcome,
      inputs: [],
      files: [{ path: file, mode: "write" }],
      allowed_effects: ["read_repo", "write_leased"],
      stop_when: ["The file is committed."],
      budget: { turns: 10, minutes: 10 },
      engine: { id: "claude", model: "default", assigned_by: "lead" },
    },
    answer_key: {
      checks: [
        {
          id: check.id,
          kind: "command",
          params: { run: check.run },
          proves: check.proves,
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
  expect(card, "started task appears on crew board").toBeTruthy();
  return card!.id;
}

test("retains log artifact on closed task, enforces person key on manual prune, deletes local blob while keeping hash, and shows pruned state in Flow Artifacts", async ({
  page,
}) => {
  test.setTimeout(240_000);
  await page.setViewportSize(WINDOW);

  const outcome =
    "Write fail.txt and report. [crew-worker:fail.txt:added fail.txt]";
  const task = await startTask(outcome, "fail.txt", {
    id: "chk-fail-log",
    run: "printf 'artifact-pruned-e2e-log\\n' && exit 1",
    proves: "Failing check records a log artifact.",
  });

  await expect
    .poll(
      async () =>
        (
          await service.api<FlowRunPage>(
            "GET",
            `/api/crew/flow/tasks/${encodeURIComponent(task)}/run`,
          )
        ).state,
      { timeout: 90_000 },
    )
    .toBe("stopped");

  const before = await service.api<FlowTaskArtifacts>(
    "GET",
    `/api/crew/flow/tasks/${encodeURIComponent(task)}/artifacts`,
  );
  expect(before.finished).toBe(true);
  expect(before.checks.length).toBeGreaterThanOrEqual(1);
  expect(before.checks[0]!.artifacts).toHaveLength(1);
  const artifact = before.checks[0]!.artifacts[0]!;
  expect(artifact.kind).toBe("log");
  expect(artifact.hash).toMatch(/^sha256:[0-9a-f]{64}$/);
  expect(artifact.pruned_at ?? null).toBeNull();
  expect(artifact.pruned_reason ?? null).toBeNull();

  const hex = artifact.hash.slice("sha256:".length);
  const blobPath = join(
    service.dataDir,
    "crew-evidence",
    task,
    "objects",
    `${hex}.log`,
  );
  expect(existsSync(blobPath)).toBe(true);

  await page.goto(`${service.page}#/crew/flow/task/${encodeURIComponent(task)}`);
  const flow = page.getByRole("region", { name: "Flow" });
  await expect(flow).toBeVisible({ timeout: PAGE_READY });
  await flow.getByRole("button", { name: "Artifacts", exact: true }).click();
  const checkResults = page.getByRole("region", { name: "Check results" });
  await expect(checkResults).toBeVisible({ timeout: PAGE_READY });
  await expect(checkResults).toContainText("command · chk-fail-log · fail");
  await expect(checkResults).toContainText(artifact.hash);
  await expect(checkResults).toContainText(
    "An artifact keeps its hash only; its bytes are not served.",
  );
  await expect(checkResults).not.toContainText(
    "Pruned after 30 days (not stored on this device)",
  );

  // Person key required: calling without x-orbyn-person is refused with 403 person_required.
  const denied = await rawCall(
    "POST",
    `/api/crew/flow/tasks/${encodeURIComponent(task)}/artifacts/prune`,
  );
  expect(denied.status).toBe(403);
  expect(denied.body.code).toBe("person_required");
  expect(existsSync(blobPath)).toBe(true);

  // Manual prune with person key deletes blob and is idempotent.
  const pruned = await personApi<{ pruned: number }>(
    "POST",
    `/api/crew/flow/tasks/${encodeURIComponent(task)}/artifacts/prune`,
  );
  expect(pruned.pruned).toBe(1);
  expect(existsSync(blobPath)).toBe(false);

  const second = await personApi<{ pruned: number }>(
    "POST",
    `/api/crew/flow/tasks/${encodeURIComponent(task)}/artifacts/prune`,
  );
  expect(second.pruned).toBe(0);

  const after = await service.api<FlowTaskArtifacts>(
    "GET",
    `/api/crew/flow/tasks/${encodeURIComponent(task)}/artifacts`,
  );
  const prunedArtifact = after.checks[0]!.artifacts[0]!;
  expect(prunedArtifact.hash).toBe(artifact.hash);
  expect(prunedArtifact.pruned_at).toBeTruthy();
  expect(prunedArtifact.pruned_reason).toBe("manual");

  // Reload Flow Artifacts and verify neutral muted pruned notice.
  await page.reload();
  await expect(flow).toBeVisible({ timeout: PAGE_READY });
  await flow.getByRole("button", { name: "Artifacts", exact: true }).click();
  const notices = checkResults.getByText(
    "Pruned after 30 days (not stored on this device)",
    { exact: true },
  );
  await expect(notices).toHaveCount(before.checks.length, { timeout: PAGE_READY });
  await expect(notices.first()).toBeVisible();
  await expect(notices.first()).toHaveClass(/fv-muted/);
  await expect(notices.first()).toHaveClass(/fv-artifact-pruned/);
  await expect(notices.first()).toHaveAttribute(
    "title",
    `Pruned ${prunedArtifact.pruned_at} (manual)`,
  );
  await expect(checkResults).toContainText(artifact.hash);
  await expect(checkResults.getByRole("alert")).toHaveCount(0);
});

test("shows 'No artifact captured' when a closed task's check produced no artifacts", async ({
  page,
}) => {
  test.setTimeout(180_000);
  await page.setViewportSize(WINDOW);

  const outcome =
    "Write pass.txt and report. [crew-worker:pass.txt:added pass.txt]";
  const task = await startTask(outcome, "pass.txt", {
    id: "chk-no-artifact",
    run: "true",
    proves: "Passing check emits no artifact.",
  });

  await expect
    .poll(
      async () =>
        (
          await service.api<FlowRunPage>(
            "GET",
            `/api/crew/flow/tasks/${encodeURIComponent(task)}/run`,
          )
        ).state,
      { timeout: 90_000 },
    )
    .toBe("passed");

  await page.goto(`${service.page}#/crew/flow/task/${encodeURIComponent(task)}`);
  const flow = page.getByRole("region", { name: "Flow" });
  await expect(flow).toBeVisible({ timeout: PAGE_READY });
  await flow.getByRole("button", { name: "Artifacts", exact: true }).click();
  const checkResults = page.getByRole("region", { name: "Check results" });
  await expect(checkResults).toBeVisible({ timeout: PAGE_READY });
  await expect(checkResults).toContainText("No artifact captured");
  await expect(checkResults).not.toContainText("No check named an artifact.");
});
