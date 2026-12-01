import { expect, test, type Page, type Request, type Response } from "@playwright/test";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { AgentAccessSetting } from "../../src/generated/AgentAccessSetting";
import type { AgentAccessState } from "../../src/generated/AgentAccessState";
import { desktopPerson } from "./desktop-person";
import { openPanelTab, startProject, type Service } from "./service";

/**
 * H27 (#2129 wiring, #2130 mounting): the agent-access switch in step 3 of the Devices setup hub, against a real
 * orbynd. Step 3 is reached through the hub's own stepper: the Devices ⋯ menu's "Setup and tools" entry, Android on
 * Platform, Continue, then Continue on Tools. Since #2157 the Tools step follows the service's own platform tool rows,
 * so its Continue enables once `GET /api/devices/tools` lists `adb` and `emulator` as ready. Stand-in `adb` and
 * `emulator` programs make both rows ready and Android available, so the Devices tab opens. The service runs the
 * debug-only `ORBYN_E2E_AGENT_DEVICE_ACCESS=1` override (it is compiled out of release builds) and the pinned install
 * folder `<data>/devices/agent-device/0.21.44` is created empty; with the host's Node on PATH that folder is the
 * service's whole install, so no npm tarball or agent-device CLI runs. The missing-CLI state is seeded with this
 * launch's person key through the environment preferences route before the page opens, because the service carries
 * "Install agent-device first." only while the setting is on; the switch's own route then sees exactly the page's two
 * clicks.
 *
 * Covers: the stepper path Platform -> Tools -> Agent access (Continue enabled on Tools only once the service's rows
 * are ready), the GET on opening step 3 answering 200, step 3 drawing the switch off with the service's reason, one PUT
 * `{enabled:true}` -> 200 with the whole state and the `x-orbyn-person` header, the row turning on, the following GET
 * saying enabled true, then one PUT `{enabled:false}` -> 200 and the GET saying enabled false.
 *
 * Not covered: a waiting agent request or its answer, any grants list or revoke (both stay null here), a real Android
 * SDK/device or a real agent-device install (the adb/emulator programs and the install folder are stand-ins), a PATH
 * agent-device, and a release build (the override is debug-only). The Tools step's rows, install button and Check again
 * are the existing H21 spec's subject; the Devices menu's own "Agent access…" entry is not exercised here.
 */
test.describe.configure({ mode: "serial" });

const ACCESS_PATH = "/api/devices/agent-access";
const REASON = "Install agent-device first.";
const OFF = "Off. Agents cannot use devices.";
const ON = "On. An agent can use a device when a run asks.";
const SET_ON: AgentAccessSetting = { enabled: true };
const SET_OFF: AgentAccessSetting = { enabled: false };

let service: Service;
let bin = "";
let threadId = "";
let personKey = "";
let installed = "";

/** A tiny program beside the fixture's other tools. Linux runs it directly; Windows runs the matching `.cmd`. */
function writeTool(name: string, shell: string, windows: string): void {
  const path = join(bin, name);
  if (process.platform === "win32") {
    writeFileSync(`${path}.cmd`, windows);
    return;
  }
  writeFileSync(path, shell);
  chmodSync(path, 0o755);
}

const isAccessWrite = (request: Request): boolean =>
  request.method() === "PUT" && new URL(request.url()).pathname === ACCESS_PATH;
const isAccessRead = (response: Response): boolean =>
  response.request().method() === "GET" && new URL(response.url()).pathname === ACCESS_PATH;

/** The launch token the page's URL carries; every `/api` call needs it. */
const launchToken = (): string => new URL(service.page).searchParams.get("token") ?? "";

/** Seeds the missing-CLI state through the Person preferences route, as this launch's desktop shell would. */
async function seedSetting(): Promise<void> {
  const response = await fetch(`${service.url}/api/preferences`, {
    method: "PUT",
    headers: {
      Authorization: `Bearer ${launchToken()}`,
      "Content-Type": "application/json",
      "x-orbyn-person": personKey,
    },
    body: JSON.stringify({ values: { enable_agent_device_access: true } }),
  });
  expect(response.status).toBe(200);
  await response.text();
}

test.beforeAll(async () => {
  bin = mkdtempSync(join(tmpdir(), "orbyn-agent-access-hub-"));
  // The service reports Android available only when both programs resolve and answer.
  writeTool(
    "adb",
    '#!/bin/sh\nif [ "$1" = "devices" ]; then printf \'List of devices attached\\n\'; fi\nexit 0\n',
    '@echo off\r\nif "%~1"=="devices" echo List of devices attached\r\nexit /b 0\r\n',
  );
  writeTool("emulator", "#!/bin/sh\nexit 0\n", "@echo off\r\nexit /b 0\r\n");

  const started = await startProject({
    path: [bin],
    fakeEngines: true,
    parentStdin: true,
    env: { ORBYN_E2E_AGENT_DEVICE_ACCESS: "1" },
  });
  service = started.service;
  personKey = service.personKey ?? "";
  if (!personKey) throw new Error("The desktop fixture did not receive a person key.");
  installed = join(service.dataDir, "devices", "agent-device", "0.21.44");

  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: started.projectId,
    engine: started.engines[0]?.id,
    model: null,
    title: "Agent access",
    worktree: null,
    skill_profile: null,
  });
  threadId = thread.id;

  // The service reports the reason only while the setting is on and the CLI is missing. Seed that real state through
  // the Person preferences route, so the switch route below sees no write the page did not make.
  await seedSetting();
  expect(await service.api<AgentAccessState>("GET", ACCESS_PATH))
    .toEqual({ enabled: false, request: null, grant: null, reason: REASON });
});

test.afterAll(async () => {
  await service?.stop();
  if (bin) rmSync(bin, { recursive: true, force: true });
});

/** Opens the fixture thread as this launch's desktop person, so the real Person write can carry the key. */
async function preparePage(page: Page): Promise<void> {
  await page.setViewportSize({ width: 1500, height: 900 });
  await desktopPerson(page, personKey);
  await page.goto(`${service.page}#/threads/${threadId}`);
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible();
}

/**
 * Opens the Devices tab and walks the hub's stepper to step 3: "Setup and tools", Android, Continue, Continue. Returns
 * the switch's section, the switch and the state read the mount of step 3 made; starts no write.
 */
async function openAgentAccess(page: Page) {
  const panel = await openPanelTab(page, "Devices");
  await panel.getByRole("button", { name: "Devices menu", exact: true }).click();
  await page.getByRole("menuitem", { name: /Setup and tools/ }).click();

  // Platform: the hub preselects the host's platform; this spec uses Android on every host.
  await expect(page.getByRole("heading", { name: "Choose a platform" })).toBeVisible();
  const android = page.getByRole("radio", { name: /Android Emulator/ });
  await android.click();
  await expect(android).toHaveAttribute("aria-checked", "true");
  await page.getByRole("button", { name: "Continue", exact: true }).click();

  // Tools: Continue stays disabled until the service's adb and emulator rows read ready.
  await expect(page.getByRole("heading", { name: "Tools for the Android Emulator" })).toBeVisible();
  const tools = page.getByRole("list", { name: "Tools" });
  await expect(tools.getByRole("listitem").filter({ hasText: "adb" })).toBeVisible();
  const next = page.getByRole("button", { name: "Continue", exact: true });
  await expect(next).toBeEnabled();
  const read = page.waitForResponse(isAccessRead);
  await next.click();
  const response = await read;
  expect(response.status()).toBe(200);
  await expect(page.getByRole("heading", { name: "Agent access", exact: true, level: 3 })).toBeVisible();

  const row = page.locator("section.ag-access");
  const toggle = row.getByRole("switch", { name: "Let agents use devices" });
  await expect(toggle).toBeVisible();
  await expect(toggle).toBeEnabled();
  return { row, toggle, response };
}

/** Reads the whole state the page just received from the service. */
async function readState(response: Response): Promise<AgentAccessState> {
  return (await response.json()) as AgentAccessState;
}

test("the hub reads agent access off with the service's reason when agent-device is missing", async ({ page }) => {
  test.setTimeout(60_000);
  await preparePage(page);
  const writes: Request[] = [];
  page.on("request", (request) => {
    if (isAccessWrite(request)) writes.push(request);
  });

  const { row, toggle, response } = await openAgentAccess(page);
  expect(await readState(response)).toEqual({ enabled: false, request: null, grant: null, reason: REASON });
  await expect(toggle).toHaveAttribute("aria-checked", "false");
  await expect(row.getByRole("status")).toHaveText(OFF);
  await expect(row.getByRole("alert")).toHaveText(REASON);
  expect(existsSync(installed)).toBe(false);
  // Reading the state never turns it on and sends no write.
  expect(writes).toHaveLength(0);
});

test("one click turns agent access on after the pinned install folder exists", async ({ page }) => {
  test.setTimeout(60_000);
  await preparePage(page);
  const { row, toggle, response } = await openAgentAccess(page);
  // The page read the real missing state and holds it while the folder appears, so its click asks for on.
  expect(await readState(response)).toEqual({ enabled: false, request: null, grant: null, reason: REASON });
  await expect(toggle).toHaveAttribute("aria-checked", "false");
  expect(existsSync(installed)).toBe(false);
  // The real service treats a directory at the pinned version as the installed CLI once Node runs; this empty folder
  // stands in for the tarball's files.
  mkdirSync(installed, { recursive: true });

  const writes: Request[] = [];
  page.on("request", (request) => {
    if (isAccessWrite(request)) writes.push(request);
  });
  const sent = page.waitForRequest(isAccessWrite);
  const answered = page.waitForResponse((response) => isAccessWrite(response.request()));
  await toggle.click();

  const request = await sent;
  expect(request.postDataJSON()).toEqual(SET_ON);
  expect((await request.allHeaders())["x-orbyn-person"]).toBe(personKey);
  const answer = await answered;
  expect(answer.status()).toBe(200);
  expect(await readState(answer)).toEqual({ enabled: true, request: null, grant: null });

  await expect(toggle).toHaveAttribute("aria-checked", "true");
  await expect(row.getByRole("status")).toHaveText(ON);
  await expect(row.getByRole("alert")).toHaveCount(0);
  expect(writes).toHaveLength(1);

  expect(await service.api<AgentAccessState>("GET", ACCESS_PATH))
    .toEqual({ enabled: true, request: null, grant: null });
});

test("one click turns agent access off and the service keeps it off", async ({ page }) => {
  test.setTimeout(60_000);
  // The previous test leaves the pinned install and the setting on; seed both so this test can also run alone.
  mkdirSync(installed, { recursive: true });
  await seedSetting();
  await preparePage(page);
  const { row, toggle, response } = await openAgentAccess(page);
  expect(await readState(response)).toEqual({ enabled: true, request: null, grant: null });
  await expect(toggle).toHaveAttribute("aria-checked", "true");
  await expect(row.getByRole("status")).toHaveText(ON);

  const writes: Request[] = [];
  page.on("request", (request) => {
    if (isAccessWrite(request)) writes.push(request);
  });
  const sent = page.waitForRequest(isAccessWrite);
  const answered = page.waitForResponse((response) => isAccessWrite(response.request()));
  await toggle.click();

  const request = await sent;
  expect(request.postDataJSON()).toEqual(SET_OFF);
  expect((await request.allHeaders())["x-orbyn-person"]).toBe(personKey);
  const answer = await answered;
  expect(answer.status()).toBe(200);
  expect(await readState(answer)).toEqual({ enabled: false, request: null, grant: null });

  await expect(toggle).toHaveAttribute("aria-checked", "false");
  await expect(row.getByRole("status")).toHaveText(OFF);
  await expect(row.getByRole("alert")).toHaveCount(0);
  expect(writes).toHaveLength(1);

  expect(await service.api<AgentAccessState>("GET", ACCESS_PATH))
    .toEqual({ enabled: false, request: null, grant: null });
});
