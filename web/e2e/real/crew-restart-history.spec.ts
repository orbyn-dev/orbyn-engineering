import { execFileSync, spawn, type ChildProcess } from "node:child_process";
import { once } from "node:events";
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { expect, test } from "@playwright/test";
import type { AutopilotReviewQueue } from "../../src/generated/AutopilotReviewQueue";
import type { CrewDashboard } from "../../src/generated/CrewDashboard";
import type { CrewTaskLedger } from "../../src/generated/CrewTaskLedger";
import type { CrewTaskLedgerLine } from "../../src/generated/CrewTaskLedgerLine";
import type { FlowTaskDetail } from "../../src/generated/FlowTaskDetail";
import type { NeedsYouList } from "../../src/generated/NeedsYouList";
import { expectNoRawId, expectTitled } from "./needs-you-title";

/**
 * M28 (KC8), restart history, `GET /api/crew/tasks/{id}/ledger`, and the `worker_stopped_twice` Inbox row against the
 * real service and a real browser. A crew worker runs only on macOS, so this spec runs on a Mac and skips everywhere else.
 *
 * The worker is the fake Claude with `ORBYN_FAKE_HANG_ALL=1`, so the worker turn stays `running` across `SIGKILL`:
 * - Start `orbynd` #1 on a fresh `--data-dir`, start a worker task via `crew_start`, wait for `running`, kill #1 (`SIGKILL`).
 * - Restart `orbynd` #2 on the same `--data-dir`: recovery excuses downtime and resumes the task once (`round: 1`).
 * - Kill #2 (`SIGKILL`) and restart `orbynd` #3 on the same `--data-dir`: recovery excuses downtime and stops the task
 *   (`already_resumed` / `worker_stopped_twice`).
 * - Assert `GET /api/crew/tasks/{id}/ledger` (200 oldest-first safe fields, 404 `not_found` for unknown task id),
 *   Flow zoom `"Restart history"`, and the Inbox `"Stopped: its worker stopped twice"` row + `Dismiss` persistence.
 */

const WEB = resolve(import.meta.dirname, "../..");
const BIN = process.env.ORBYN_BIN ?? resolve(WEB, "../target/debug/orbynd");
const FAKE_ENGINE = resolve(BIN, "../orbyn-fake-engine");
const WINDOW = { width: 1500, height: 1000 };
const PAGE_READY = 30_000;
const OUTCOME =
  "Write restart.txt, commit it and report it. [crew-worker:restart.txt:the file is committed]";
const SAFE_LEDGER_FIELDS = new Set(["id", "at", "kind", "round", "secs", "why"]);

let root: string;
let library: string;
let project: string;
let dataDir: string;
const originalTmpdir = process.env.TMPDIR;

test.describe.configure({ mode: "serial" });
test.skip(process.platform !== "darwin", "A crew worker runs on macOS only.");

const git = (cwd: string, ...args: string[]) =>
  execFileSync("git", args, { cwd, encoding: "utf8" }).trim();

const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms));

function makeLibrary(dir: string): string {
  const lib = join(dir, "library");
  mkdirSync(join(lib, "skills/how"), { recursive: true });
  writeFileSync(join(lib, "AGENTS.md"), "# Library\n");
  writeFileSync(
    join(lib, "skills/catalog.json"),
    '{"skills":[{"name":"how","category":"Engineering practice"}]}\n',
  );
  writeFileSync(
    join(lib, "skills/how/SKILL.md"),
    '---\nname: how\ndescription: "Trace behavior"\n---\n\n# how\n',
  );
  for (const host of [".claude", ".agents"]) {
    mkdirSync(join(lib, host, "skills"), { recursive: true });
    symlinkSync("../../skills/how", join(lib, host, "skills/how"));
  }
  writeFileSync(join(lib, ".gitignore"), "repo/\n");
  git(lib, "init", "-q", "-b", "main");
  git(lib, "add", ".");
  git(
    lib,
    "-c",
    "user.name=Test",
    "-c",
    "user.email=test@example.com",
    "commit",
    "-qm",
    "Library",
  );
  return lib;
}

async function freePort(): Promise<number> {
  const server = createServer().listen(0, "127.0.0.1");
  await once(server, "listening");
  const address = server.address();
  if (address === null || typeof address === "string") {
    throw new Error("no port");
  }
  server.close();
  await once(server, "close");
  return address.port;
}

function viteReady(vite: ChildProcess, port: number): Promise<void> {
  return new Promise((done, fail) => {
    vite.once("exit", (code) =>
      fail(new Error(`vite on ${port} exited with ${code}`)),
    );
    if (!vite.stdout) throw new Error("vite has no output");
    createInterface({ input: vite.stdout }).on("line", (line) => {
      if (line.includes(`:${port}/`)) done();
    });
  });
}

interface DaemonHandle {
  url: string;
  token: string;
  page: string;
  api<T>(method: string, path: string, body?: unknown): Promise<T>;
  raw(
    method: string,
    path: string,
    body?: unknown,
  ): Promise<{ status: number; body: unknown }>;
  crash(): Promise<void>;
  stop(): Promise<void>;
}

async function startOrbynd(withUi: boolean): Promise<DaemonHandle> {
  if (!existsSync(BIN)) {
    throw new Error(`Build the service first: cargo build -p orbynd (${BIN})`);
  }
  const inherited: NodeJS.ProcessEnv = {};
  for (const name of [
    "PATH",
    "TMPDIR",
    "TEMP",
    "TMP",
    "LANG",
    "LC_ALL",
  ]) {
    if (process.env[name] !== undefined) inherited[name] = process.env[name];
  }
  const profile = {
    HOME: root,
    USERPROFILE: root,
    CFFIXED_USER_HOME: root,
    XDG_CONFIG_HOME: join(root, ".config"),
    XDG_CACHE_HOME: join(root, ".cache"),
    XDG_DATA_HOME: join(root, ".local/share"),
    XDG_STATE_HOME: join(root, ".local/state"),
    XDG_RUNTIME_DIR: join(root, ".run"),
    APPDATA: join(root, ".appdata/roaming"),
    LOCALAPPDATA: join(root, ".appdata/local"),
  };
  for (const path of Object.values(profile)) {
    mkdirSync(path, { recursive: true, mode: 0o700 });
  }
  for (const name of ["claude", "codex"]) {
    mkdirSync(join(root, name), { recursive: true });
  }
  const builtDist =
    withUi && process.env.ORBYN_E2E_BUILT_UI !== "0"
      ? resolve(WEB, "dist")
      : null;
  if (builtDist && !existsSync(join(builtDist, "index.html"))) {
    throw new Error(
      "Build this checkout's production UI first: npm run build (or set ORBYN_E2E_BUILT_UI=0)",
    );
  }
  const child = spawn(
    BIN,
    [
      "serve",
      "--data-dir",
      dataDir,
      "--workspace-url",
      library,
      ...(builtDist ? ["--ui-dir", builtDist] : []),
    ],
    {
      env: {
        ...inherited,
        ...profile,
        ORBYN_CLAUDE_BIN: FAKE_ENGINE,
        ORBYN_CODEX_BIN: FAKE_ENGINE,
        ORBYN_FAKE_CHECKOUT: project,
        ORBYN_FAKE_HANG_ALL: "1",
        ORBYN_CREW_PREVIEW: "1",
        ORBYN_KNOWN_ENGINE_IDS: "[]",
        ORBYN_BROWSER_HEADLESS: "1",
        ORBYN_OFFLINE: "1",
        ORBYN_DEV_DISABLE_PERSON_KEY: "1",
        GIT_AUTHOR_NAME: "Test",
        GIT_AUTHOR_EMAIL: "test@example.com",
        GIT_COMMITTER_NAME: "Test",
        GIT_COMMITTER_EMAIL: "test@example.com",
        CLAUDE_CONFIG_DIR: join(root, "claude"),
        CODEX_HOME: join(root, "codex"),
      },
      stdio: ["pipe", "pipe", "inherit"],
    },
  );
  const ready = await new Promise<{ url: string; token: string }>(
    (done, fail) => {
      child.once("exit", (code, signal) =>
        fail(new Error(`orbynd exited with code=${code} signal=${signal}`)),
      );
      createInterface({ input: child.stdout }).once("line", (line) =>
        done(JSON.parse(line) as { url: string; token: string }),
      );
    },
  );
  let vite: ChildProcess | null = null;
  let pageUrl = `${ready.url}/?token=${ready.token}`;
  if (withUi && !builtDist) {
    const port = await freePort();
    vite = spawn(
      process.execPath,
      [
        resolve(WEB, "node_modules/vite/bin/vite.js"),
        "--port",
        String(port),
        "--strictPort",
        "--bypass-lock",
      ],
      {
        cwd: WEB,
        env: { ...process.env, ORBYN_API: ready.url, NO_COLOR: "1" },
        stdio: ["ignore", "pipe", "ignore"],
      },
    );
    await viteReady(vite, port);
    pageUrl = `http://localhost:${port}/?token=${ready.token}`;
  }

  async function raw(method: string, path: string, body?: unknown) {
    const response = await fetch(`${ready.url}${path}`, {
      method,
      headers: {
        Authorization: `Bearer ${ready.token}`,
        ...(body === undefined ? {} : { "Content-Type": "application/json" }),
      },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    const text = await response.text();
    let parsed: unknown = undefined;
    if (text) {
      try {
        parsed = JSON.parse(text);
      } catch {
        parsed = text;
      }
    }
    return { status: response.status, body: parsed };
  }

  async function api<T>(
    method: string,
    path: string,
    body?: unknown,
  ): Promise<T> {
    const res = await raw(method, path, body);
    if (res.status < 200 || res.status >= 300) {
      throw new Error(
        `${method} ${path}: ${res.status} ${JSON.stringify(res.body)}`,
      );
    }
    return res.body as T;
  }

  async function terminate(signal: NodeJS.Signals) {
    const wait = [child, ...(vite ? [vite] : [])]
      .filter((proc) => proc.exitCode === null && proc.signalCode === null)
      .map((proc) => once(proc, "exit"));
    if (child.exitCode === null && child.signalCode === null) {
      child.kill(signal);
    }
    if (vite && vite.exitCode === null && vite.signalCode === null) {
      vite.kill();
    }
    await Promise.all(wait);
  }

  return {
    url: ready.url,
    token: ready.token,
    page: pageUrl,
    api,
    raw,
    crash: () => terminate("SIGKILL"),
    stop: () => terminate("SIGTERM"),
  };
}

let activeDaemon: DaemonHandle | null = null;

test.beforeAll(() => {
  process.env.TMPDIR = realpathSync(tmpdir());
  root = mkdtempSync(join(tmpdir(), "orbyn-m28-restart-"));
  dataDir = join(root, "data");
  library = makeLibrary(root);
  project = join(root, "project");
  mkdirSync(project);
  git(project, "init", "-q", "-b", "main");
  git(project, "config", "user.email", "test@example.com");
  git(project, "config", "user.name", "Test");
  git(project, "config", "commit.gpgsign", "false");
  writeFileSync(join(project, "base.txt"), "base\n");
  git(project, "add", ".");
  git(project, "commit", "-q", "-m", "base");
});

test.afterAll(async () => {
  await activeDaemon?.stop();
  activeDaemon = null;
  if (root) rmSync(root, { recursive: true, force: true });
  if (originalTmpdir === undefined) delete process.env.TMPDIR;
  else process.env.TMPDIR = originalTmpdir;
});

function assertSafeLedgerLine(line: CrewTaskLedgerLine) {
  for (const key of Object.keys(line)) {
    expect(SAFE_LEDGER_FIELDS.has(key), `unexpected ledger key ${key}`).toBe(
      true,
    );
  }
  expect(typeof line.id).toBe("number");
  expect(Number.isNaN(Date.parse(line.at))).toBe(false);
}

test("real worker resumes once, stops on second restart, renders Restart history, and dismisses worker_stopped_twice", async ({
  page,
}) => {
  test.setTimeout(240_000);
  await page.setViewportSize(WINDOW);

  // Start orbynd #1 on fresh dataDir.
  activeDaemon = await startOrbynd(false);
  const workspace = await activeDaemon.api<{
    library?: { snapshot?: boolean };
  }>("GET", "/api/workspace");
  if (workspace.library?.snapshot) {
    await activeDaemon.api("POST", "/api/workspace/setup", {});
  }
  const added = await activeDaemon.api<{ id: string }>(
    "POST",
    "/api/projects/add",
    { path: project },
  );
  await activeDaemon.api("POST", `/api/projects/${added.id}/trust`);
  await activeDaemon.api("PUT", "/api/crew/autopilot/mode", {
    scope: "default",
    mode: "off",
  });

  // Start a real worker task via the lead thread (Codex) calling crew_start.
  const lead = await activeDaemon.api<{ id: string }>("POST", "/api/threads", {
    project_id: added.id,
    engine: "codex",
    title: "Crew lead",
  });
  const call = {
    brief: {
      kind: "implement",
      outcome: OUTCOME,
      inputs: [],
      files: [{ path: "restart.txt", mode: "write" }],
      allowed_effects: ["read_repo", "write_leased"],
      stop_when: ["The file is committed."],
      budget: { turns: 10, minutes: 30 },
      engine: { id: "claude", model: "default", assigned_by: "lead" },
    },
    answer_key: {
      checks: [
        {
          id: "chk-ok",
          kind: "command",
          params: { run: "true" },
          proves: "The command exits 0.",
        },
      ],
      protected_paths: [],
    },
  };
  await activeDaemon.api("POST", `/api/threads/${lead.id}/runs`, {
    prompt: `[mcp-call:crew_start]${JSON.stringify(call)}[/mcp-call]`,
  });
  await expect
    .poll(
      async () =>
        (
          await activeDaemon!.api<{ last_run_state: string | null }>(
            "GET",
            `/api/threads/${lead.id}`,
          )
        ).last_run_state,
      { timeout: 30_000 },
    )
    .toBe("completed");

  const board = await activeDaemon.api<{
    columns: { cards: { id: string; name: string }[] }[];
  }>("GET", `/api/crew/flow/board?crew=${encodeURIComponent(lead.id)}`);
  const card = board.columns
    .flatMap((column) => column.cards)
    .find((one) => one.name === OUTCOME);
  expect(card, "task started by crew_start is on the board").toBeTruthy();
  const taskId = card!.id;

  // Wait until the worker is live and running (ORBYN_FAKE_HANG_ALL=1 holds the fake Claude turn open).
  await expect
    .poll(
      async () =>
        (
          await activeDaemon!.api<FlowTaskDetail>(
            "GET",
            `/api/crew/flow/tasks/${encodeURIComponent(taskId)}`,
          )
        ).row.state,
      { timeout: 30_000 },
    )
    .toBe("running");

  // Crash orbynd #1 with SIGKILL so shutdown does not cancel the active worker run.
  await activeDaemon.crash();
  activeDaemon = null;
  // Ensure at least 1 whole second of wall-clock downtime so downtime_excused is recorded.
  await sleep(2_000);

  // Restart #1 (orbynd #2) on the same dataDir: task should excuse downtime and resume once.
  activeDaemon = await startOrbynd(false);
  await expect
    .poll(
      async () => {
        const ledger = await activeDaemon!.api<CrewTaskLedger>(
          "GET",
          `/api/crew/tasks/${encodeURIComponent(taskId)}/ledger`,
        );
        return ledger.lines.map((line) => line.kind);
      },
      { timeout: 30_000 },
    )
    .toContain("resumed");

  const detailAfterFirstRestart = await activeDaemon.api<FlowTaskDetail>(
    "GET",
    `/api/crew/flow/tasks/${encodeURIComponent(taskId)}`,
  );
  expect(detailAfterFirstRestart.row.state).toBe("running");
  expect(detailAfterFirstRestart.row.resumed).toBe(true);

  const ledgerAfterFirstRestart = await activeDaemon.api<CrewTaskLedger>(
    "GET",
    `/api/crew/tasks/${encodeURIComponent(taskId)}/ledger`,
  );
  expect(ledgerAfterFirstRestart.lines.map((l) => l.kind)).toEqual([
    "downtime_excused",
    "resumed",
  ]);
  expect(ledgerAfterFirstRestart.lines[0]!.secs).toBeGreaterThanOrEqual(1);
  expect(ledgerAfterFirstRestart.lines[1]!.round).toBe(1);

  // Crash orbynd #2 with SIGKILL before the resumed worker turn ends.
  await activeDaemon.crash();
  activeDaemon = null;
  await sleep(2_000);

  // Restart #2 (orbynd #3) on the same dataDir (with UI): task should stop as worker_stopped_twice.
  activeDaemon = await startOrbynd(true);
  await expect
    .poll(
      async () => {
        const ledger = await activeDaemon!.api<CrewTaskLedger>(
          "GET",
          `/api/crew/tasks/${encodeURIComponent(taskId)}/ledger`,
        );
        return ledger.lines.map((line) => line.kind);
      },
      { timeout: 30_000 },
    )
    .toContain("restart_stopped");

  const detailAfterSecondRestart = await activeDaemon.api<FlowTaskDetail>(
    "GET",
    `/api/crew/flow/tasks/${encodeURIComponent(taskId)}`,
  );
  expect(detailAfterSecondRestart.row.state).toBe("stopped");
  expect(detailAfterSecondRestart.row.stop_detail).toBe("worker_stopped_twice");
  expect(detailAfterSecondRestart.row.resumed).toBe(true);

  // Verify GET /api/crew/tasks/{id}/ledger (200) oldest-first entries and safe fields only.
  const ledger = await activeDaemon.api<CrewTaskLedger>(
    "GET",
    `/api/crew/tasks/${encodeURIComponent(taskId)}/ledger`,
  );
  expect(ledger.task_id).toBe(taskId);
  expect(ledger.total).toBe(ledger.lines.length);
  expect(ledger.next_offset ?? null).toBeNull();
  const kinds = ledger.lines.map((line) => line.kind);
  expect(kinds).toEqual([
    "downtime_excused",
    "resumed",
    "downtime_excused",
    "restart_stopped",
  ]);
  for (let i = 0; i < ledger.lines.length; i += 1) {
    assertSafeLedgerLine(ledger.lines[i]!);
    if (i > 0) {
      expect(ledger.lines[i]!.id).toBeGreaterThan(ledger.lines[i - 1]!.id);
      expect(Date.parse(ledger.lines[i]!.at)).toBeGreaterThanOrEqual(
        Date.parse(ledger.lines[i - 1]!.at),
      );
    }
  }
  expect(ledger.lines[0]!.secs).toBeGreaterThanOrEqual(1);
  expect(ledger.lines[0]!.round ?? null).toBeNull();
  expect(ledger.lines[0]!.why ?? null).toBeNull();

  expect(ledger.lines[1]!.round).toBe(1);
  expect(ledger.lines[1]!.secs ?? null).toBeNull();
  expect(ledger.lines[1]!.why ?? null).toBeNull();

  expect(ledger.lines[2]!.secs).toBeGreaterThanOrEqual(1);
  expect(ledger.lines[2]!.round ?? null).toBeNull();
  expect(ledger.lines[2]!.why ?? null).toBeNull();

  expect(ledger.lines[3]!.why).toBe("already_resumed");
  expect(ledger.lines[3]!.round ?? null).toBeNull();
  expect(ledger.lines[3]!.secs ?? null).toBeNull();

  const serializedLedger = JSON.stringify(ledger);
  expect(serializedLedger).not.toContain("worker-");
  expect(serializedLedger).not.toContain(project);

  // Verify 404 not_found for an unknown task id.
  const unknownLedger = await activeDaemon.raw(
    "GET",
    `/api/crew/tasks/${encodeURIComponent(`sha256:${"0".repeat(64)}`)}/ledger`,
  );
  expect(unknownLedger.status).toBe(404);
  expect(unknownLedger.body).toMatchObject({ code: "not_found" });

  // Open the task's Flow zoom page in real Chromium and verify "Restart history".
  await page.goto(
    `${activeDaemon.page}#/crew/flow/task/${encodeURIComponent(taskId)}`,
  );
  const history = page.getByRole("region", { name: "Restart history" });
  await expect(history).toBeVisible({ timeout: PAGE_READY });
  await expect(history.locator("h3")).toHaveText("Restart history");
  const historyItems = history.getByRole("listitem");
  await expect(historyItems).toHaveCount(4);
  await expect(historyItems.nth(0)).toContainText(
    "Under a minute of downtime not counted.",
  );
  await expect(historyItems.nth(1)).toContainText(
    "Resumed after a restart from round 1.",
  );
  await expect(historyItems.nth(2)).toContainText(
    "Under a minute of downtime not counted.",
  );
  await expect(historyItems.nth(3)).toContainText(
    "Stopped after a second restart. A task resumes once.",
  );
  await expect(history).not.toContainText(taskId);
  await expect(history).not.toContainText("worker-");

  // Verify Needs you field and open Crew Inbox.
  const needs = await activeDaemon.api<NeedsYouList>(
    "GET",
    "/api/crew/needs-you",
  );
  expect(needs.items).toHaveLength(1);
  const item = needs.items[0]!;
  expect([item.kind, item.id, item.dismissible, item.reason]).toEqual([
    "worker_stopped_twice",
    taskId,
    true,
    "The worker stopped twice.",
  ]);
  expectTitled(item, OUTCOME);

  // Verify Board Needs you column (not on Stopped rail), Review waiting_elsewhere, and Dashboard before Inbox dismissal.
  await page.goto(`${activeDaemon.page}#/crew/board`);
  const needsColumn = page.getByRole("region", { name: /^Needs you, 1/ });
  const boardCard = needsColumn.locator(`[data-task="${taskId}"]`);
  await expect(boardCard).toBeVisible({ timeout: PAGE_READY });
  await expect(boardCard).toContainText("The worker stopped twice.");
  await expect(
    page
      .getByRole("region", { name: /^Stopped · Cancelled/ })
      .locator(`[data-task="${taskId}"]`),
  ).toHaveCount(0);

  const reviewBefore = await activeDaemon.api<AutopilotReviewQueue>(
    "GET",
    "/api/crew/autopilot/review?limit=50&offset=0",
  );
  expect(reviewBefore.waiting_elsewhere).toEqual([
    { kind: "worker_stopped_twice", count: 1 },
  ]);
  await page.goto(`${activeDaemon.page}#/crew/review`);
  await expect(page.getByTestId("waiting-elsewhere")).toHaveText(
    /^1 more waits for you in the Inbox/,
    { timeout: PAGE_READY },
  );

  const utcOffset = await page.evaluate(() => -new Date().getTimezoneOffset());
  const dashBefore = await activeDaemon.api<CrewDashboard>(
    "GET",
    `/api/crew/dashboard?project=${encodeURIComponent(added.id)}&days=60&utc_offset_minutes=${utcOffset}`,
  );
  expect(dashBefore.live.needs_you).toEqual([
    { kind: "worker_stopped_twice", count: 1 },
  ]);
  await page.goto(
    `${activeDaemon.page}#/crew/review/dashboard?repo=${encodeURIComponent(added.id)}`,
  );
  const tileBefore = page
    .getByRole("group", { name: "Right now" })
    .locator('[data-tile="Needs you"]');
  await expect(tileBefore).toContainText("A worker that stopped twice", {
    timeout: PAGE_READY,
  });
  await expect(tileBefore).not.toContainText("Nothing waits for you.");

  await page.goto(`${activeDaemon.page}#/crew/inbox`);
  const filterBar = page.getByRole("group", { name: "Filter the inbox" });
  const stopsChip = filterBar.getByRole("button", { name: "Stops 1" });
  await expect(stopsChip).toBeVisible({ timeout: PAGE_READY });
  await stopsChip.click();

  const rows = page
    .getByRole("list", { name: "Needs you" })
    .getByRole("listitem");
  await expect(rows).toHaveCount(1);
  const row = rows.first();
  await expect(row).toHaveAttribute("data-kind", "stopped");
  await expect(row).toContainText("Stopped: its worker stopped twice");
  await expect(row).toContainText("The worker stopped twice.");
  await expect(row).toContainText("Dismiss hides this stop on this device.");
  await expect(row).toContainText(
    OUTCOME.split(/\s+/).join(" ").slice(0, 60),
  );
  await expectNoRawId(rows, item);
  await expect(
    page.getByText(
      "A task that resumed after a restart is not listed: it is running again. Its card on the Board says so.",
    ),
  ).toBeVisible();
  await expect(page.locator(".fv-nav-count")).toHaveAttribute(
    "aria-label",
    "1 thing waits for you",
  );

  // Click Dismiss -> POST /api/crew/needs-you/dismiss { kind: "worker_stopped_twice", id } and verify persistence across reload.
  const dismissRequestPromise = page.waitForRequest(
    (req) =>
      req.method() === "POST" &&
      new URL(req.url()).pathname === "/api/crew/needs-you/dismiss",
  );
  const dismissResponsePromise = page.waitForResponse(
    (res) =>
      res.request().method() === "POST" &&
      new URL(res.url()).pathname === "/api/crew/needs-you/dismiss",
  );
  await row
    .getByRole("button", { name: "Dismiss: Stopped: its worker stopped twice" })
    .click();
  const dismissReq = await dismissRequestPromise;
  const dismissRes = await dismissResponsePromise;
  expect(dismissReq.postDataJSON()).toEqual({
    kind: "worker_stopped_twice",
    id: taskId,
  });
  expect(dismissRes.status()).toBe(200);
  expect(await dismissRes.json()).toEqual({ dismissed: true });

  await expect(
    page.getByText("Nothing needs you", { exact: true }),
  ).toBeVisible({ timeout: PAGE_READY });
  await expect(
    page.getByText("Stopped: its worker stopped twice"),
  ).toHaveCount(0);
  await expect(page.locator(".fv-nav-count")).toHaveCount(0);
  expect(
    await page.evaluate(() =>
      window.localStorage.getItem("orbyn.needsyou.dismissedStops"),
    ),
  ).toBeNull();

  // Confirm it stays dismissed across reload, and Review, Dashboard, and Board clear together.
  await page.reload();
  await expect(
    page.getByText("Nothing needs you", { exact: true }),
  ).toBeVisible({ timeout: PAGE_READY });
  await expect(
    page.getByText("Stopped: its worker stopped twice"),
  ).toHaveCount(0);
  await expect(page.locator(".fv-nav-count")).toHaveCount(0);
  expect(
    await page.evaluate(() =>
      window.localStorage.getItem("orbyn.needsyou.dismissedStops"),
    ),
  ).toBeNull();
  expect(
    (await activeDaemon.api<NeedsYouList>("GET", "/api/crew/needs-you")).items,
  ).toEqual([]);

  const reviewAfter = await activeDaemon.api<AutopilotReviewQueue>(
    "GET",
    "/api/crew/autopilot/review?limit=50&offset=0",
  );
  expect(reviewAfter.waiting_elsewhere ?? []).toEqual([]);
  await page.goto(`${activeDaemon.page}#/crew/review`);
  await expect(page.getByText("Nothing to review")).toBeVisible({
    timeout: PAGE_READY,
  });
  await expect(page.getByTestId("waiting-elsewhere")).toHaveCount(0);

  const dashAfter = await activeDaemon.api<CrewDashboard>(
    "GET",
    `/api/crew/dashboard?project=${encodeURIComponent(added.id)}&days=60&utc_offset_minutes=${utcOffset}`,
  );
  expect(dashAfter.live.needs_you).toEqual([]);
  await page.goto(
    `${activeDaemon.page}#/crew/review/dashboard?repo=${encodeURIComponent(added.id)}`,
  );
  await expect(
    page
      .getByRole("group", { name: "Right now" })
      .locator('[data-tile="Needs you"]'),
  ).toContainText("Nothing waits for you.", { timeout: PAGE_READY });

  await page.goto(`${activeDaemon.page}#/crew/board`);
  await expect(
    page.getByText(
      "Nothing waits for you. The Inbox, the Review queue and the sidebar say the same.",
    ),
  ).toBeVisible({ timeout: PAGE_READY });
  const rail = page.getByRole("region", { name: /^Stopped · Cancelled/ });
  await rail.getByRole("button", { name: /^Stopped · Cancelled/ }).click();
  const stopped = rail.locator(`[data-task="${taskId}"]`);
  await expect(stopped).toBeVisible();
  await expect(stopped).toContainText(
    "The worker’s engine stopped with an error. It had already resumed once, so it did not resume again.",
  );
});
