import { expect, test, type Page, type Request, type Response } from "@playwright/test";
import { chmodSync, copyFileSync, existsSync, mkdtempSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { sendsPersonKey } from "../../src/api/personKey";
import { desktopPerson } from "./desktop-person";
import { settled, startService, threadIdOf, type Service } from "./service";

/**
 * I45, permission-mode matrix per provider against a real `orbynd` service and real Chromium:
 * - Per-provider offered modes in the composer permissions menu (`codex` offers all 4; `opencode` omits `Auto`;
 *   `fx` capabilities report `managed: true` and `["supervised", "auto", "full_access"]`).
 * - Fallback display (`opencode` saved as `auto` shows `Supervised`) and draft clamping on `#/new/{projectId}` when
 *   switching from `codex` (`Auto`) to `opencode` (`Supervised`).
 * - Notice-acknowledged `omp` (`capabilities.permission_modes: ["no_approvals"]`) saved as `supervised` refuses run
 *   start with `409 engine_mode_refused`, renders `ModeRefusedCard`, and sends one turn via
 *   `POST /api/threads/{id}/send-without-approvals` with the person key while keeping the saved mode `supervised`.
 * - Runtime fallback (`a_saved_mode_the_engine_lacks_runs_supervised`) via real HTTP: an `opencode` thread saved with
 *   `auto` runs `Supervised` (requests command approval instead of auto-approving) while keeping `auto` saved, whereas
 *   the same thread saved with `full_access` auto-approves without asking.
 */
test.describe.configure({ mode: "serial" });

interface EngineRow {
  id: string;
  name: string;
  installed: boolean;
  capabilities: {
    managed: boolean;
    permission_modes: string[];
  };
}

interface ThreadRow {
  id: string;
  engine: string;
  title: string;
  active_run: { id: string; state: string } | null;
  lifecycle?: { permission_mode: string };
}

interface ApprovalRow {
  id: string;
  run_id: string;
  kind: string;
  summary: string;
  state: string;
}

const suffix = process.platform === "win32" ? ".exe" : "";
const fakeEngine = join(
  dirname(process.env.ORBYN_BIN ?? resolve(import.meta.dirname, "../../../target/debug/orbynd")),
  `orbyn-fake-engine${suffix}`,
);

let service: Service;
let binDir = "";
let projectId = "";
let personKey = "";

function linkEngine(name: string): string {
  const target = join(binDir, `${name}${suffix}`);
  if (!existsSync(target)) {
    try {
      symlinkSync(fakeEngine, target);
    } catch (error) {
      const code = (error as NodeJS.ErrnoException).code;
      if (process.platform !== "win32" || (code !== "EPERM" && code !== "EACCES")) throw error;
      copyFileSync(fakeEngine, target);
    }
  }
  chmodSync(target, 0o755);
  return target;
}

const launchToken = () => new URL(service.page).searchParams.get("token") ?? "";

async function rawPersonRequest(method: string, path: string, body?: unknown): Promise<{ status: number; json: unknown }> {
  const response = await fetch(`${service.url}${path}`, {
    method,
    headers: {
      Authorization: `Bearer ${launchToken()}`,
      ...(sendsPersonKey(method, path) ? { "x-orbyn-person": personKey } : {}),
      ...(body === undefined ? {} : { "Content-Type": "application/json" }),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const text = await response.text();
  return { status: response.status, json: text ? (JSON.parse(text) as unknown) : undefined };
}

async function personApi<T>(method: string, path: string, body?: unknown): Promise<T> {
  const result = await rawPersonRequest(method, path, body);
  if (result.status < 200 || result.status >= 300) {
    throw new Error(`${method} ${path}: ${result.status} ${JSON.stringify(result.json)}`);
  }
  return result.json as T;
}

async function createThread(engine: string, title: string): Promise<ThreadRow> {
  return personApi<ThreadRow>("POST", "/api/threads", {
    project_id: projectId,
    engine,
    model: null,
    title,
    worktree: null,
    skill_profile: null,
  });
}

async function openThreadPage(page: Page, threadId: string): Promise<void> {
  await page.setViewportSize({ width: 1400, height: 900 });
  await page.goto(`${service.page}#/threads/${threadId}`);
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible({ timeout: 30_000 });
}

async function readOfferedPermissionLabels(page: Page): Promise<string[]> {
  await page.getByRole("button", { name: "Composer actions" }).click();
  const trigger = page.getByRole("menuitem", { name: /^Permissions: / });
  await expect(trigger).toBeVisible();
  await trigger.click();
  const group = page.getByRole("group", { name: "Permissions" });
  await expect(group).toBeVisible();
  const labels = await group
    .getByRole("menuitemradio")
    .evaluateAll((buttons) => buttons.map((button) => button.getAttribute("aria-label") ?? ""));
  return labels;
}

test.beforeAll(async () => {
  binDir = mkdtempSync(join(tmpdir(), "orbyn-permission-modes-"));
  linkEngine("opencode");
  linkEngine("fx");
  linkEngine("omp");
  service = await startService({
    fakeEngines: true,
    discoverKnownEngines: true,
    path: [binDir],
    parentStdin: true,
    enforcePersonKey: true,
  });
  personKey = service.personKey ?? "";
  if (!personKey) throw new Error("Expected parentStdin service to provide a person key.");

  const workspace = await personApi<{ library?: { snapshot?: boolean } }>("GET", "/api/workspace");
  if (workspace.library?.snapshot) await personApi("POST", "/api/workspace/setup", {});
  const project = await personApi<{ id: string }>("POST", "/api/projects/add", { path: service.repo });
  projectId = project.id;
  await personApi("POST", `/api/projects/${projectId}/trust`);
  await personApi("PUT", "/api/preferences", { values: { auto_thread_titles: false } });
});

test.afterAll(async () => {
  await service?.stop();
  if (binDir) rmSync(binDir, { recursive: true, force: true });
});

test("per-provider offered permission modes in the composer menu", async ({ page }) => {
  test.setTimeout(60_000);
  const engines = await service.api<EngineRow[]>("GET", "/api/engines");
  expect(engines.find((entry) => entry.id === "codex")?.capabilities.permission_modes).toEqual([
    "supervised",
    "auto_edits",
    "auto",
    "full_access",
  ]);
  expect(engines.find((entry) => entry.id === "opencode")?.capabilities.permission_modes).toEqual([
    "supervised",
    "auto_edits",
    "full_access",
  ]);
  expect(engines.find((entry) => entry.id === "fx")?.capabilities).toMatchObject({
    managed: true,
    permission_modes: ["supervised", "auto", "full_access"],
  });

  const codexThread = await createThread("codex", "Codex modes");
  const opencodeThread = await createThread("opencode", "OpenCode modes");

  await openThreadPage(page, codexThread.id);
  expect(await readOfferedPermissionLabels(page)).toEqual([
    "Supervised",
    "Auto-accept edits",
    "Auto",
    "Full access",
  ]);
  await page.keyboard.press("Escape");

  await openThreadPage(page, opencodeThread.id);
  expect(await readOfferedPermissionLabels(page)).toEqual([
    "Supervised",
    "Auto-accept edits",
    "Full access",
  ]);
  await expect(page.getByRole("menuitemradio", { name: "Auto", exact: true })).toHaveCount(0);
  await page.keyboard.press("Escape");
});

test("saved unsupported mode displays Supervised and switching draft engine from codex Auto to opencode clamps to Supervised", async ({ page }) => {
  test.setTimeout(60_000);
  await desktopPerson(page, personKey);
  const savedAutoThread = await createThread("opencode", "OpenCode saved auto");
  const patched = await personApi<ThreadRow>("PATCH", `/api/threads/${savedAutoThread.id}`, {
    permission_mode: "auto",
  });
  expect(patched.lifecycle?.permission_mode).toBe("auto");

  await openThreadPage(page, savedAutoThread.id);
  await page.getByRole("button", { name: "Composer actions" }).click();
  const trigger = page.getByRole("menuitem", { name: "Permissions: Supervised", exact: true });
  await expect(trigger).toBeVisible();
  await expect(trigger).toContainText("Supervised");
  // Displaying Supervised does not overwrite the thread's stored mode.
  const reloaded = await service.api<ThreadRow>("GET", `/api/threads/${savedAutoThread.id}`);
  expect(reloaded.lifecycle?.permission_mode).toBe("auto");

  // Draft view: pick Codex -> Auto, then switch to OpenCode and verify clamping + saved thread mode.
  await page.goto(`${service.page}#/new/${projectId}`);
  const box = page.getByRole("textbox", { name: /^Message/ });
  await expect(box).toBeVisible({ timeout: 30_000 });

  await page.locator("[data-model-trigger]").click();
  const codexPicker = page.getByRole("dialog", { name: "Choose a model" });
  await expect(codexPicker).toBeVisible();
  await codexPicker.getByRole("option", { name: /Fake Big/ }).click();

  await page.getByRole("button", { name: /^Permissions: / }).click();
  const autoItem = page.getByRole("menuitemradio", { name: "Auto", exact: true });
  await expect(autoItem).toBeVisible();
  await autoItem.click();
  await page.keyboard.press("Escape");
  await expect(page.getByRole("button", { name: "Permissions: Auto", exact: true })).toBeVisible();

  await page.locator("[data-model-trigger]").click();
  const opencodePicker = page.getByRole("dialog", { name: "Choose a model" });
  await expect(opencodePicker).toBeVisible();
  await opencodePicker.getByRole("toolbar", { name: "Provider" }).getByRole("button", { name: "OpenCode", exact: true }).click();
  await opencodePicker.getByRole("option", { name: /ACP Small/ }).click();

  await expect(page.getByRole("button", { name: "Permissions: Supervised", exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Permissions: Supervised", exact: true }).click();
  await expect(page.getByRole("menuitemradio", { name: "Supervised", exact: true })).toHaveAttribute("aria-checked", "true");
  await expect(page.getByRole("menuitemradio", { name: "Auto", exact: true })).toHaveCount(0);
  await page.keyboard.press("Escape");

  await box.fill("hello clamped draft");
  const sendBtn = page.locator('form.composer button.send-btn[type="submit"]');
  await expect(sendBtn).toBeEnabled();

  const threadCreateWait = page.waitForResponse(
    (response: Response) =>
      response.request().method() === "POST" && new URL(response.url()).pathname === "/api/threads",
  );
  const runStartWait = page.waitForRequest(
    (request: Request) =>
      request.method() === "POST" && /^\/api\/threads\/[^/]+\/runs$/.test(new URL(request.url()).pathname),
  );
  await box.press("Enter");

  const threadResponse = await threadCreateWait;
  expect(threadResponse.status()).toBe(201);
  const createdThread = (await threadResponse.json()) as ThreadRow;
  expect(createdThread.engine).toBe("opencode");
  expect(createdThread.lifecycle?.permission_mode).toBe("full_access");

  const runRequest = await runStartWait;
  expect((runRequest.postDataJSON() as { permission_mode?: string }).permission_mode).toBe("supervised");

  await expect(page).toHaveURL(/#\/threads\//);
  const createdId = threadIdOf(page);
  await settled(service, createdId);
  const persisted = await service.api<ThreadRow>("GET", `/api/threads/${createdId}`);
  expect(persisted.lifecycle?.permission_mode).toBe("supervised");
});

test("notice-acknowledged omp thread saved as supervised refuses run start and sends one turn without changing saved mode", async ({ page }) => {
  test.setTimeout(60_000);
  const engines = await service.api<EngineRow[]>("GET", "/api/engines");
  expect(engines.find((entry) => entry.id === "omp")?.capabilities).toMatchObject({
    managed: false,
    permission_modes: ["no_approvals"],
  });

  await personApi("POST", `/api/projects/${projectId}/engines/omp/notice/acknowledge`, {});
  const createdOmp = await createThread("omp", "omp supervised");
  const ompThread = await personApi<ThreadRow>("PATCH", `/api/threads/${createdOmp.id}`, { permission_mode: "supervised" });
  expect(ompThread.lifecycle?.permission_mode).toBe("supervised");

  await desktopPerson(page, personKey);
  await openThreadPage(page, ompThread.id);

  const box = page.getByRole("textbox", { name: /^Message/ });
  await box.fill("hello omp once");

  const refusedWait = page.waitForResponse(
    (response: Response) =>
      response.request().method() === "POST"
      && new URL(response.url()).pathname === `/api/threads/${ompThread.id}/runs`,
  );
  await page.getByRole("button", { name: "Send", exact: true }).click();

  const refused = await refusedWait;
  expect(refused.status()).toBe(409);
  expect(await refused.json()).toMatchObject({
    code: "engine_mode_refused",
    engine: "omp",
    thread_id: ompThread.id,
    mode: "supervised",
    allowed: ["no_approvals"],
  });

  const card = page.getByRole("group", { name: "Oh My Pi can’t start in Supervised mode" });
  await expect(card).toBeVisible();
  await expect(card).toContainText("Orbyn cannot ask before Oh My Pi acts. It can’t run where approvals are required.");
  await expect(card).toContainText("Running without approvals applies to this thread only. Orbyn does not remember it.");
  await expect(page.getByRole("button", { name: "Send", exact: true })).toBeDisabled();
  await expect(box).toHaveValue("hello omp once");

  const bypassReqWait = page.waitForRequest(
    (request: Request) =>
      request.method() === "POST"
      && new URL(request.url()).pathname === `/api/threads/${ompThread.id}/send-without-approvals`,
  );
  const bypassResWait = page.waitForResponse(
    (response: Response) =>
      response.request().method() === "POST"
      && new URL(response.url()).pathname === `/api/threads/${ompThread.id}/send-without-approvals`,
  );
  await card.getByRole("button", { name: "Run this thread without approvals" }).click();

  const bypassReq = await bypassReqWait;
  expect((await bypassReq.allHeaders())["x-orbyn-person"]).toBe(personKey);
  expect(bypassReq.postDataJSON()).toEqual({ prompt: "hello omp once", attachment_ids: [] });
  const bypassRes = await bypassResWait;
  expect(bypassRes.status()).toBe(202);

  await expect(card).toBeHidden();
  await expect(box).toHaveValue("");
  await expect(page.locator(".msg-assistant").first()).toContainText("hello from acp", { timeout: 15_000 });
  await settled(service, ompThread.id);

  const afterBypass = await service.api<ThreadRow>("GET", `/api/threads/${ompThread.id}`);
  expect(afterBypass.lifecycle?.permission_mode).toBe("supervised");
});

test("opencode thread saved as auto runs supervised over real HTTP while keeping auto saved", async () => {
  test.setTimeout(60_000);
  const thread = await createThread("opencode", "OpenCode runtime fallback");
  await personApi("PATCH", `/api/threads/${thread.id}`, { permission_mode: "auto" });

  // `[approve]` makes fake ACP emit `session/request_permission` (ActionKind::Command).
  // Auto would auto-approve Command, whereas Supervised creates a pending approval.
  const firstRun = await rawPersonRequest("POST", `/api/threads/${thread.id}/runs`, {
    prompt: "[approve] command",
  });
  expect(firstRun.status).toBe(202);
  const firstRunId = (firstRun.json as { id: string }).id;

  let pendingApproval: ApprovalRow | undefined;
  await expect
    .poll(async () => {
      const list = await service.api<ApprovalRow[]>("GET", `/api/approvals?thread_id=${thread.id}`);
      pendingApproval = list.find((item) => item.run_id === firstRunId && item.state === "pending");
      return pendingApproval?.state ?? null;
    }, { timeout: 15_000 })
    .toBe("pending");
  expect(pendingApproval?.kind).toBe("command");
  expect(pendingApproval?.summary).toBe("List files");

  const waiting = await service.api<ThreadRow>("GET", `/api/threads/${thread.id}`);
  expect(waiting.active_run?.state).toBe("awaiting_approval");

  await personApi("POST", `/api/approvals/${pendingApproval!.id}/decide`, { allow: true, remember: false });
  await settled(service, thread.id);

  const eventsAfterFirst = await service.events(
    thread.id,
    (frame) => frame.event.type === "RUN_FINISHED" && frame.run_id === firstRunId,
  );
  expect(JSON.stringify(eventsAfterFirst)).toContain("option once");

  const stillAuto = await service.api<ThreadRow>("GET", `/api/threads/${thread.id}`);
  expect(stillAuto.lifecycle?.permission_mode).toBe("auto");

  // Contrast: a mode OpenCode does offer (`full_access`) auto-approves Command without asking.
  await personApi("PATCH", `/api/threads/${thread.id}`, { permission_mode: "full_access" });
  const secondRun = await rawPersonRequest("POST", `/api/threads/${thread.id}/runs`, {
    prompt: "[approve] command",
  });
  expect(secondRun.status).toBe(202);
  const secondRunId = (secondRun.json as { id: string }).id;
  await settled(service, thread.id);

  const approvalsAfterSecond = await service.api<ApprovalRow[]>("GET", `/api/approvals?thread_id=${thread.id}`);
  expect(approvalsAfterSecond.filter((item) => item.run_id === secondRunId)).toEqual([]);
  const eventsAfterSecond = await service.events(
    thread.id,
    (frame) => frame.event.type === "RUN_FINISHED" && frame.run_id === secondRunId,
  );
  expect(JSON.stringify(eventsAfterSecond)).toContain("option once");
});
