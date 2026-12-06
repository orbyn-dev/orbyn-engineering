import { expect, test, type Locator, type Page, type Request } from "@playwright/test";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import type { AgentAccessSetting } from "../../src/generated/AgentAccessSetting";
import type { AgentAccessState } from "../../src/generated/AgentAccessState";
import type { AgentDeviceDecision } from "../../src/generated/AgentDeviceDecision";
import type { AgentDeviceGrant } from "../../src/generated/AgentDeviceGrant";
import type { AgentDeviceOpened } from "../../src/generated/AgentDeviceOpened";
import type { AgentDeviceRequestInput } from "../../src/generated/AgentDeviceRequestInput";
import type { DeviceList } from "../../src/generated/DeviceList";
import { desktopPerson } from "./desktop-person";
import { openPanelTab, settled, startProject, type Service } from "./service";

/**
 * H27 step 1 (#2837): the waiting agent-device request card and tab count in the Devices panel against a real
 * orbynd and real browser. Stand-in `adb`, `emulator` and `xcrun` programs wrap the shared device fixture so
 * `GET /api/devices` deterministically lists `android:Pixel_8`, and the pinned `devices/agent-device/0.21.44` folder
 * stands in for the H21 install. A hanging fake Claude run (`[hang]`) provides a real `<dataDir>/runs/<run>/agent-device-token`,
 * and `POST /api/devices/agent-access/requests` with `x-orbyn-agent-token` opens a real waiting request.
 *
 * Covers:
 * - The Devices tab showing `Devices, 1 request waiting` with `.ctx-count` `1` while waiting (both on focus refresh
 *   when another panel tab is active, and on fresh panel open).
 * - Opening the Devices panel drawing `Device permission request` (`Needs you`, `Let Claude Code use the
 *   android:Pixel_8 simulator?`, `Deny`, `Allow once`, `Allow for this thread`) above the device list.
 * - Answering `Deny`, `Allow once`, and `Allow for this thread` with `x-orbyn-person`, clearing the card and tab
 *   count, and updating `GET /api/devices/agent-access` (`grant: null` for `deny`/`once`, and `{ scope: "thread", ... }`
 *   for `thread`).
 * - A separate `orbynd` launch without `ORBYN_E2E_AGENT_DEVICE_ACCESS` refusing `PUT /api/devices/agent-access` with the
 *   service's refusal sentence, keeping the switch off and refusing `POST /api/devices/agent-access/requests`.
 */

const FIXTURE = resolve(import.meta.dirname, "../../../crates/orbynd/tests/fixtures/devices-fake-tool.js");
const ACCESS_PATH = "/api/devices/agent-access";
const REQUESTS_PATH = "/api/devices/agent-access/requests";
const AGENT_DEVICE_VERSION = "0.21.44";
const TARGET_DEVICE = "android:Pixel_8";
const TARGET_AGENT = "Claude Code";
const OFF_STATUS = "Off. Agents cannot use devices.";
const REFUSED_MESSAGE =
  "Agent device access is built, but this build keeps it off. It has not run on a real device yet.";

interface StartedFixture {
  root: string;
  service: Service;
  personKey: string;
  threadId: string;
}

/** Creates a temp PATH directory with stand-in `adb`, `emulator` and `xcrun` scripts backed by `devices-fake-tool.js`. */
function createDeviceFixture(): { root: string; bin: string } {
  const root = mkdtempSync(join(tmpdir(), "orbyn-agent-access-requests-"));
  const bin = join(root, "bin");
  const stateDir = join(root, "state");
  mkdirSync(bin, { recursive: true });
  mkdirSync(stateDir, { recursive: true });

  for (const tool of ["adb", "emulator", "xcrun"]) {
    const path = join(bin, tool);
    if (process.platform === "win32") {
      const node = process.execPath.replace(/%/g, "%%");
      const fixture = FIXTURE.replace(/%/g, "%%");
      const dir = stateDir.replace(/%/g, "%%");
      writeFileSync(`${path}.cmd`, `@echo off\r\n"${node}" "${fixture}" ${tool} "${dir}" %*\r\n`);
    } else {
      writeFileSync(path, `#!/bin/sh\nexec "${process.execPath}" "${FIXTURE}" ${tool} "${stateDir}" "$@"\n`);
      chmodSync(path, 0o755);
    }
  }
  return { root, bin };
}

/** Starts an isolated `orbynd` project with stand-in devices, pinned `agent-device` folder, and a Claude thread. */
async function startAgentAccessProject(options: { allowAccessOverride: boolean; title: string }): Promise<StartedFixture> {
  const { root, bin } = createDeviceFixture();
  let service: Service | undefined;
  try {
    const started = await startProject({
      path: [bin],
      fakeEngines: true,
      parentStdin: true,
      ...(options.allowAccessOverride ? { env: { ORBYN_E2E_AGENT_DEVICE_ACCESS: "1" } } : {}),
    });
    service = started.service;
    const personKey = service.personKey ?? "";
    if (!personKey) throw new Error("The desktop fixture did not receive a person key.");

    mkdirSync(join(service.dataDir, "devices", "agent-device", AGENT_DEVICE_VERSION), { recursive: true });

    const devices = await service.api<DeviceList>("GET", "/api/devices");
    expect(devices.devices.some((one) => one.id === TARGET_DEVICE)).toBe(true);

    const claudeEngine = started.engines.find((one) => one.id === "claude")?.id ?? started.engines[0]?.id;
    const thread = await service.api<{ id: string }>("POST", "/api/threads", {
      project_id: started.projectId,
      engine: claudeEngine,
      model: null,
      title: options.title,
      worktree: null,
      skill_profile: null,
    });
    return { root, service, personKey, threadId: thread.id };
  } catch (error) {
    await service?.stop();
    rmSync(root, { recursive: true, force: true });
    throw error;
  }
}

/** The launch token the page URL carries; every `/api` call needs it. */
const launchToken = (service: Service): string => new URL(service.page).searchParams.get("token") ?? "";

/** Writes the agent-access switch via `PUT /api/devices/agent-access` with `x-orbyn-person`. */
async function putAgentAccess(
  service: Service,
  personKey: string,
  enabled: boolean,
): Promise<{ status: number; body: Record<string, unknown> }> {
  const response = await fetch(`${service.url}${ACCESS_PATH}`, {
    method: "PUT",
    headers: {
      Authorization: `Bearer ${launchToken(service)}`,
      "Content-Type": "application/json",
      "x-orbyn-person": personKey,
    },
    body: JSON.stringify({ enabled } satisfies AgentAccessSetting),
  });
  return {
    status: response.status,
    body: (await response.json()) as Record<string, unknown>,
  };
}

/** Opens the fixture thread as this launch's desktop person so Person writes carry `x-orbyn-person`. */
async function preparePage(page: Page, service: Service, personKey: string, threadId: string): Promise<void> {
  await page.setViewportSize({ width: 1500, height: 900 });
  await desktopPerson(page, personKey);
  await page.goto(`${service.page}#/threads/${threadId}`);
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible();
}

/** Starts a hanging fake Claude run, waits for its `agent-device-token` file, and posts a device request. */
async function startRunAndOpenRequest(
  service: Service,
  threadId: string,
): Promise<{ runId: string; status: number; body: unknown }> {
  const run = await service.api<{ id: string }>("POST", `/api/threads/${threadId}/runs`, { prompt: "[hang]" });
  const tokenPath = join(service.dataDir, "runs", run.id, "agent-device-token");
  await expect
    .poll(() => (existsSync(tokenPath) ? readFileSync(tokenPath, "utf8") : ""), { timeout: 15_000 })
    .not.toBe("");
  const agentToken = readFileSync(tokenPath, "utf8");

  const response = await fetch(`${service.url}${REQUESTS_PATH}`, {
    method: "POST",
    headers: {
      "Content-Type": "application/json",
      "x-orbyn-agent-token": agentToken,
    },
    body: JSON.stringify({ device: TARGET_DEVICE, agent: TARGET_AGENT } satisfies AgentDeviceRequestInput),
  });
  return {
    runId: run.id,
    status: response.status,
    body: await response.json(),
  };
}

/** Cancels a hanging run and waits until the thread becomes idle. */
async function cancelRun(service: Service, threadId: string, runId: string): Promise<void> {
  await service.api("POST", `/api/runs/${runId}/cancel`);
  await settled(service, threadId);
}

/** Opens the panel, launches Devices while a request is waiting, and asserts the tab badge `1`. */
async function openDevicesTabWithWaitingBadge(
  page: Page,
  service: Service,
  personKey: string,
  threadId: string,
): Promise<Locator> {
  await preparePage(page, service, personKey, threadId);
  const panel = await openPanelTab(page);
  await panel.getByRole("button", { name: "Open a tab", exact: true }).click();
  await page.getByRole("menuitem", { name: "Devices" }).click();

  const waitingTab = panel.getByRole("tab", { name: "Devices, 1 request waiting", exact: true });
  await expect(waitingTab).toBeVisible();
  await expect(waitingTab.locator(".ctx-count")).toHaveText("1");
  return panel;
}

/** Asserts the `Device permission request` card sits at the top of the Devices panel above the device list. */
async function expectWaitingCardAboveDevices(panel: Locator): Promise<Locator> {
  const devSection = panel.getByRole("region", { name: "Devices" });
  const card = devSection.getByRole("group", { name: "Device permission request" });
  await expect(card).toBeVisible();
  await expect(card).toContainText("Needs you");
  await expect(card).toContainText(`Let ${TARGET_AGENT} use the ${TARGET_DEVICE} simulator?`);
  await expect(card.getByRole("button", { name: "Deny", exact: true })).toBeVisible();
  await expect(card.getByRole("button", { name: "Allow once", exact: true })).toBeVisible();
  await expect(card.getByRole("button", { name: "Allow for this thread", exact: true })).toBeVisible();

  const list = devSection.getByRole("list", { name: "Devices" });
  await expect(list).toBeVisible();
  const isBefore = await devSection.evaluate((section) => {
    const ask = section.querySelector('[role="group"][aria-label="Device permission request"]');
    const deviceList = section.querySelector('[role="list"][aria-label="Devices"]');
    return Boolean(ask && deviceList && (ask.compareDocumentPosition(deviceList) & Node.DOCUMENT_POSITION_FOLLOWING));
  });
  expect(isBefore).toBe(true);
  const cardBox = await card.boundingBox();
  const listBox = await list.boundingBox();
  if (!cardBox || !listBox) throw new Error("Expected card and device list bounding boxes.");
  expect(cardBox.y).toBeLessThan(listBox.y);
  return card;
}

/** Clicks an answer button on the waiting card and verifies the request, response, cleared UI, and stored state. */
async function answerAndVerify(
  page: Page,
  panel: Locator,
  card: Locator,
  service: Service,
  personKey: string,
  requestId: string,
  options: {
    buttonName: "Deny" | "Allow once" | "Allow for this thread";
    decision: AgentDeviceDecision;
    expectedGrant: AgentDeviceGrant | null;
  },
): Promise<void> {
  const answerPath = `/api/devices/agent-access/requests/${encodeURIComponent(requestId)}/answer`;
  const isAnswerWrite = (request: Request): boolean =>
    request.method() === "POST" && new URL(request.url()).pathname === answerPath;

  const sent = page.waitForRequest(isAnswerWrite);
  const answered = page.waitForResponse((response) => isAnswerWrite(response.request()));
  await card.getByRole("button", { name: options.buttonName, exact: true }).click();

  const request = await sent;
  expect((await request.allHeaders())["x-orbyn-person"]).toBe(personKey);
  expect(request.postDataJSON()).toEqual({ decision: options.decision });

  const response = await answered;
  expect(response.status()).toBe(200);
  const expectedState: AgentAccessState = {
    enabled: true,
    request: null,
    grant: options.expectedGrant,
  };
  expect((await response.json()) as AgentAccessState).toEqual(expectedState);

  await expect(panel.getByRole("group", { name: "Device permission request" })).toHaveCount(0);
  await expect(panel.getByRole("tab", { name: "Devices", exact: true })).toBeVisible();
  await expect(panel.getByRole("tab", { name: /request waiting/ })).toHaveCount(0);
  await expect(panel.locator('[data-tab="devices"] .ctx-count')).toHaveCount(0);
  await expect(panel.getByText(/Lead allowed/)).toHaveCount(0);

  expect(await service.api<AgentAccessState>("GET", ACCESS_PATH)).toEqual(expectedState);
}

test.describe("H27 step 1: waiting agent-device request card and tab count in the Devices panel", () => {
  test.describe.configure({ mode: "serial" });

  let fixture: StartedFixture;

  test.beforeAll(async () => {
    fixture = await startAgentAccessProject({
      allowAccessOverride: true,
      title: "Agent device requests",
    });
    const enabled = await putAgentAccess(fixture.service, fixture.personKey, true);
    expect(enabled.status).toBe(200);
    expect(enabled.body).toEqual({ enabled: true, request: null, grant: null });
  });

  test.beforeEach(async () => {
    // Clearing access via off -> on drops any leftover grant or pending request so each test starts clean.
    const off = await putAgentAccess(fixture.service, fixture.personKey, false);
    expect(off.status).toBe(200);
    const on = await putAgentAccess(fixture.service, fixture.personKey, true);
    expect(on.status).toBe(200);
    expect(await fixture.service.api<AgentAccessState>("GET", ACCESS_PATH)).toEqual({
      enabled: true,
      request: null,
      grant: null,
    });
  });

  test.afterAll(async () => {
    await fixture?.service.stop();
    if (fixture?.root) rmSync(fixture.root, { recursive: true, force: true });
  });

  test("shows count 1 on the unselected Devices tab, draws the card above devices, and Deny clears both", async ({
    page,
  }) => {
    test.setTimeout(60_000);
    await preparePage(page, fixture.service, fixture.personKey, fixture.threadId);

    // Open Devices first so it stays in the tab strip, then switch to Changes so Devices is unselected.
    const panel = await openPanelTab(page, "Devices");
    await expect(panel.getByRole("list", { name: "Devices" })).toContainText("Pixel_8");
    await expect(panel.getByRole("group", { name: "Device permission request" })).toHaveCount(0);
    await openPanelTab(page, "Diff");

    const opened = await startRunAndOpenRequest(fixture.service, fixture.threadId);
    try {
      expect(opened.status).toBe(200);
      const request = opened.body as AgentDeviceOpened;
      expect(request.status).toBe("waiting");
      expect(request.id).toBeTruthy();

      expect(await fixture.service.api<AgentAccessState>("GET", ACCESS_PATH)).toEqual({
        enabled: true,
        request: { id: request.id, agent: TARGET_AGENT, device: TARGET_DEVICE, thread: fixture.threadId },
        grant: null,
      });

      // Focusing the window refreshes `useAgentAccess` on the open panel host.
      await page.evaluate(() => window.dispatchEvent(new Event("focus")));
      const waitingTab = panel.getByRole("tab", { name: "Devices, 1 request waiting", exact: true });
      await expect(waitingTab).toBeVisible();
      await expect(waitingTab).toHaveAttribute("aria-selected", "false");
      await expect(waitingTab.locator(".ctx-count")).toHaveText("1");

      await waitingTab.click();
      await expect(waitingTab).toHaveAttribute("aria-selected", "true");

      const card = await expectWaitingCardAboveDevices(panel);
      await answerAndVerify(page, panel, card, fixture.service, fixture.personKey, request.id, {
        buttonName: "Deny",
        decision: "deny",
        expectedGrant: null,
      });
    } finally {
      await cancelRun(fixture.service, fixture.threadId, opened.runId);
    }
  });

  test("Allow once answers the waiting request, clears the card and tab count, and stores no thread grant", async ({
    page,
  }) => {
    test.setTimeout(60_000);
    const opened = await startRunAndOpenRequest(fixture.service, fixture.threadId);
    try {
      expect(opened.status).toBe(200);
      const request = opened.body as AgentDeviceOpened;
      expect(request.status).toBe("waiting");

      const panel = await openDevicesTabWithWaitingBadge(page, fixture.service, fixture.personKey, fixture.threadId);
      const card = await expectWaitingCardAboveDevices(panel);
      await answerAndVerify(page, panel, card, fixture.service, fixture.personKey, request.id, {
        buttonName: "Allow once",
        decision: "once",
        expectedGrant: null,
      });
    } finally {
      await cancelRun(fixture.service, fixture.threadId, opened.runId);
    }
  });

  test("Allow for this thread answers the waiting request, clears the card and tab count, and stores a thread grant", async ({
    page,
  }) => {
    test.setTimeout(60_000);
    const opened = await startRunAndOpenRequest(fixture.service, fixture.threadId);
    try {
      expect(opened.status).toBe(200);
      const request = opened.body as AgentDeviceOpened;
      expect(request.status).toBe("waiting");

      const panel = await openDevicesTabWithWaitingBadge(page, fixture.service, fixture.personKey, fixture.threadId);
      const card = await expectWaitingCardAboveDevices(panel);
      await answerAndVerify(page, panel, card, fixture.service, fixture.personKey, request.id, {
        buttonName: "Allow for this thread",
        decision: "thread",
        expectedGrant: {
          agent: TARGET_AGENT,
          device: TARGET_DEVICE,
          scope: "thread",
          thread: fixture.threadId,
          paused: false,
        },
      });
    } finally {
      await cancelRun(fixture.service, fixture.threadId, opened.runId);
    }
  });
});

test.describe("H27 setting refused without ORBYN_E2E_AGENT_DEVICE_ACCESS", () => {
  test.describe.configure({ mode: "serial" });

  let fixture: StartedFixture;

  test.beforeAll(async () => {
    fixture = await startAgentAccessProject({
      allowAccessOverride: false,
      title: "Agent access refused",
    });
  });

  test.afterAll(async () => {
    await fixture?.service.stop();
    if (fixture?.root) rmSync(fixture.root, { recursive: true, force: true });
  });

  test("keeps the switch off with the service's refusal reason and refuses agent device requests", async ({ page }) => {
    test.setTimeout(60_000);
    await preparePage(page, fixture.service, fixture.personKey, fixture.threadId);

    const panel = await openPanelTab(page, "Devices");
    await panel.getByRole("button", { name: "Devices menu", exact: true }).click();
    await page.getByRole("menuitem", { name: "Agent access…" }).click();

    await expect(page.getByRole("heading", { name: "Agent access", exact: true, level: 3 })).toBeVisible();
    const row = page.locator("section.ag-access");
    const toggle = row.getByRole("switch", { name: "Let agents use devices" });
    await expect(toggle).toBeVisible();
    await expect(toggle).toBeEnabled();
    await expect(toggle).toHaveAttribute("aria-checked", "false");
    await expect(row.getByRole("status")).toHaveText(OFF_STATUS);

    const isAccessWrite = (request: Request): boolean =>
      request.method() === "PUT" && new URL(request.url()).pathname === ACCESS_PATH;
    const sent = page.waitForRequest(isAccessWrite);
    const answered = page.waitForResponse((response) => isAccessWrite(response.request()));
    await toggle.click();

    const request = await sent;
    expect((await request.allHeaders())["x-orbyn-person"]).toBe(fixture.personKey);
    expect(request.postDataJSON()).toEqual({ enabled: true } satisfies AgentAccessSetting);

    const response = await answered;
    expect(response.status()).toBe(400);
    const failure = (await response.json()) as { code?: string; message?: string };
    expect(failure.code).toBe("invalid_input");
    expect(failure.message).toBe(REFUSED_MESSAGE);

    await expect(toggle).toHaveAttribute("aria-checked", "false");
    await expect(row.getByRole("status")).toHaveText(OFF_STATUS);
    await expect(row.getByRole("alert")).toHaveText(REFUSED_MESSAGE);

    expect(await fixture.service.api<AgentAccessState>("GET", ACCESS_PATH)).toEqual({
      enabled: false,
      request: null,
      grant: null,
    });

    const opened = await startRunAndOpenRequest(fixture.service, fixture.threadId);
    try {
      expect(opened.status).toBe(403);
      expect((opened.body as { code?: string }).code).toBe("agent_access_off");
    } finally {
      await cancelRun(fixture.service, fixture.threadId, opened.runId);
    }
  });
});
