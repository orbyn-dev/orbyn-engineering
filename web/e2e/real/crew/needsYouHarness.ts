import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { tmpdir } from "node:os";
import { expect, type Locator, type Page } from "@playwright/test";
import type { AutopilotReviewQueue } from "../../../src/generated/AutopilotReviewQueue";
import type { CrewDashboard } from "../../../src/generated/CrewDashboard";
import type { FlowMap } from "../../../src/generated/FlowMap";
import type { NeedsYouList } from "../../../src/generated/NeedsYouList";
import { libraryReady, startService, type Service, type ServiceOptions } from "../service";

export const git = (cwd: string, ...args: string[]) =>
  execFileSync("git", args, { cwd, encoding: "utf8" }).trim();

export interface CrewWorkerHarness {
  root: string;
  project: string;
  service: Service;
  projectId: string;
  stop: () => Promise<void>;
}

export interface BootCrewWorkerOptions {
  prefix: string;
  /** Optional custom repo initializer; receives `(root, project)` after `git init` and git user config. */
  setupRepo?: (root: string, project: string) => void;
  /** Extra options merged into `startService`, computed after `setupRepo` runs. */
  serviceOptions?: (root: string, project: string) => Partial<ServiceOptions>;
  /** When set, writes `PUT /api/crew/autopilot/mode` for the default scope. */
  autopilotMode?: "off" | "on" | "full";
}

/**
 * Boots a confined real Crew worker service against a fresh git repository in a symlink-free `TMPDIR`.
 * Cleans up the service, temp directory, and original `TMPDIR` on `stop()`.
 */
export async function bootCrewWorkerProject(
  options: BootCrewWorkerOptions,
): Promise<CrewWorkerHarness> {
  const originalTmpdir = process.env.TMPDIR;
  let root: string | undefined;
  let service: Service | undefined;
  let cleaned = false;
  const cleanup = async () => {
    if (cleaned) return;
    cleaned = true;
    try {
      await service?.stop();
    } finally {
      if (root) rmSync(root, { recursive: true, force: true });
      if (originalTmpdir === undefined) delete process.env.TMPDIR;
      else process.env.TMPDIR = originalTmpdir;
    }
  };

  try {
    // A worker is restricted to paths that resolve without a link, and macOS reaches the temp folder through /var -> /private/var.
    process.env.TMPDIR = realpathSync(tmpdir());
    root = mkdtempSync(join(tmpdir(), options.prefix));
    const project = join(root, "project");
    mkdirSync(project, { recursive: true });
    git(project, "init", "-q", "-b", "main");
    git(project, "config", "user.email", "test@example.com");
    git(project, "config", "user.name", "Test");
    git(project, "config", "commit.gpgsign", "false");

    if (options.setupRepo) {
      options.setupRepo(root, project);
    } else {
      writeFileSync(join(project, "base.txt"), "base\n");
      git(project, "add", ".");
      git(project, "commit", "-q", "-m", "base");
    }

    const extra = options.serviceOptions?.(root, project) ?? {};
    service = await startService({
      crewPreview: true,
      fakeEngines: true,
      ...extra,
      env: { ORBYN_FAKE_CHECKOUT: project, ...extra.env },
    });
    // The service's engine config folders. A worker is restricted against them, so they must exist; the harness only names them.
    for (const name of ["claude", "codex"]) {
      mkdirSync(join(dirname(service.dataDir), name), { recursive: true });
    }
    await libraryReady(service);
    const added = await service.api<{ id: string }>("POST", "/api/projects/add", { path: project });
    const projectId = added.id;
    await service.api("POST", `/api/projects/${projectId}/trust`);
    if (options.autopilotMode) {
      await service.api("PUT", "/api/crew/autopilot/mode", { scope: "default", mode: options.autopilotMode });
    }

    return { root, project, service, projectId, stop: cleanup };
  } catch (err) {
    await cleanup();
    throw err;
  }
}

export interface CrewWorkerCheck {
  id: string;
  kind: string;
  params: Record<string, unknown>;
  proves: string;
}

export interface StartCrewWorkerOptions {
  outcome: string;
  file: string;
  checks: CrewWorkerCheck[];
  turns?: number;
  stopWhen?: string;
  leadTitle?: string;
  /** Existing lead thread to reuse instead of creating a new one. */
  leadThread?: string;
  /** False when the brief's marker is not the task's name (the one card of a new crew is the task). */
  titled?: boolean;
}

/** Has a Codex lead thread call `crew_start` with a fake-Claude worker brief and returns the task and crew ids. */
export async function startCrewWorkerTask(
  service: Service,
  projectId: string,
  options: StartCrewWorkerOptions,
): Promise<{ task: string; crew: string }> {
  const crew =
    options.leadThread ??
    (
      await service.api<{ id: string }>("POST", "/api/threads", {
        project_id: projectId,
        engine: "codex",
        title: options.leadTitle ?? "Crew lead",
      })
    ).id;
  const call = {
    brief: {
      kind: "implement",
      outcome: options.outcome,
      inputs: [],
      files: [{ path: options.file, mode: "write" }],
      allowed_effects: ["read_repo", "write_leased"],
      stop_when: [options.stopWhen ?? "The note is committed."],
      budget: { turns: options.turns ?? 10, minutes: 10 },
      // Codex workers are refused; the fake Claude lists `default`, not the router's worker word.
      engine: { id: "claude", model: "default", assigned_by: "lead" },
    },
    answer_key: { checks: options.checks, protected_paths: [] },
  };
  await service.api("POST", `/api/threads/${crew}/runs`, {
    prompt: `[mcp-call:crew_start]${JSON.stringify(call)}[/mcp-call]`,
  });
  await expect
    .poll(
      async () =>
        (await service.api<{ last_run_state: string | null }>("GET", `/api/threads/${crew}`)).last_run_state,
      { timeout: 30_000 },
    )
    .toBe("completed");
  const board = await service.api<{ columns: { cards: { id: string; name: string }[] }[] }>(
    "GET",
    `/api/crew/flow/board?crew=${encodeURIComponent(crew)}`,
  );
  const cards = board.columns.flatMap((column) => column.cards);
  const card =
    options.titled === false
      ? cards.length === 1
        ? cards[0]
        : undefined
      : cards.find((one) => one.name === options.outcome);
  expect(card, "the task this lead started is on its board").toBeTruthy();
  return { task: card!.id, crew };
}

export const crewTaskRun = <T = { state: string; commit: string | null }>(service: Service, task: string) =>
  service.api<T>("GET", `/api/crew/flow/tasks/${task}/run`);

export const crewNeedsYou = (service: Service) =>
  service.api<NeedsYouList>("GET", "/api/crew/needs-you");

export const crewReviewQueue = (service: Service) =>
  service.api<AutopilotReviewQueue>("GET", "/api/crew/autopilot/review?limit=50&offset=0");

export const crewFlowMap = (service: Service, crew: string) =>
  service.api<FlowMap>("GET", `/api/crew/flow/map?crew=${encodeURIComponent(crew)}`);

export const crewDashboard = (service: Service, projectId: string, page: Page) =>
  page
    .evaluate(() => -new Date().getTimezoneOffset())
    .then((offset) =>
      service.api<CrewDashboard>(
        "GET",
        `/api/crew/dashboard?project=${encodeURIComponent(projectId)}&days=60&utc_offset_minutes=${offset}`,
      ),
    );

export const crewCount = (page: Page) => page.locator(".fv-nav-count");

/** The drawer also renders filenames and evidence paths as code. */
export async function expectTaskReference(drawer: Locator, task: string) {
  await drawer.getByText("Technical details", { exact: true }).click();
  const reference = drawer.getByText(/^Task reference:/).locator("code");
  await expect(reference).toBeVisible();
  await expect(reference).toHaveText(task);
}

/** Dismisses the single Inbox row via UI, asserts the service call + null localStorage, and verifies Inbox + sidebar clear together. */
export async function dismissNeedsYouInInbox(
  service: Service,
  page: Page,
  kind: string,
  id: string,
  timeout = 60_000,
) {
  await page.goto(`${service.page}#/crew/inbox`);
  const rows = page.getByRole("list", { name: "Needs you" }).getByRole("listitem");
  await expect(rows).toHaveCount(1, { timeout });
  const { items } = await crewNeedsYou(service);
  expect(items).toHaveLength(1);
  const wait = items[0]!;
  expect(wait).toMatchObject({ kind, id, dismissible: true });
  expect(wait.since).toBeTruthy();
  expect(wait.version).toBeTruthy();
  const dismissRequest = page.waitForRequest(
    (req) => req.method() === "POST" && new URL(req.url()).pathname === "/api/crew/needs-you/dismiss",
  );
  const dismissResponse = page.waitForResponse(
    (res) => res.request().method() === "POST" && new URL(res.url()).pathname === "/api/crew/needs-you/dismiss",
  );
  await rows.first().getByRole("button", { name: /^Dismiss/ }).click();
  const req = await dismissRequest;
  const res = await dismissResponse;
  expect(req.postDataJSON()).toEqual({
    kind, id, expected_since: wait.since, expected_version: wait.version,
  });
  expect(res.status()).toBe(200);
  expect(await res.json()).toEqual({ dismissed: true });
  expect(await page.evaluate(() => window.localStorage.getItem("orbyn.needsyou.dismissedStops"))).toBeNull();
  await expect(page.getByText("No pending requests", { exact: true })).toBeVisible({ timeout });
  await expect(crewCount(page)).toHaveCount(0);
  expect((await crewNeedsYou(service)).items).toEqual([]);
}
