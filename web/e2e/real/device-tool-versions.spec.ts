import { expect, test, type Locator, type Page } from "@playwright/test";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import type { DeviceToolList } from "../../src/generated/DeviceToolList";
import { openPanelTab, startProject, type Service } from "./service";

/**
 * H31 (#2316): the Devices > "Tool versions…" page against a real orbynd. Stand-in `adb`, `emulator` and `node` programs
 * sit on the service PATH, a pinned agent-device folder is placed in the service's data directory, and the page reads
 * `GET /api/devices/tools` for real; no browser route is mocked. The run checks the three states the page draws:
 *   - Ready: `adb` and `emulator` print their own version lines, and the rows read "Version 35.0.2-12147458" and
 *     "Version 35.1.20.0";
 *   - Missing: `xcrun` is on no stand-in PATH, so its row reads "Not found on this computer" (skipped on a host with a
 *     real `xcrun`, such as a Mac);
 *   - Failed: the installed agent-device row whose `node --version` exits non-zero draws the service's own sentence
 *     ("agent-device needs Node.js."), never the stand-in's stderr text.
 * It also checks the "Checked HH:MM" line, that "Check again" sends exactly one more `GET /api/devices/tools` and
 * redraws the same rows, and that nothing in the page claims an update, a latest version or install steps.
 *
 * Not covered: real adb, emulator, xcrun or Node.js (every tool here is a shell stand-in that prints a fixed line, no
 * device or SDK is touched), the Planned note an older service gets on a 404 (the jsdom test owns it), the offline
 * wording, the exact local time zone of the Checked line (only its shape is asserted), and a platform tool that
 * resolves but prints no readable version.
 */

const TOOLS_PATH = "/api/devices/tools";
const ADB_VERSION = "35.0.2-12147458";
const EMULATOR_VERSION = "35.1.20.0";
const NODE_STDERR = "stand-in node refuses to run";
const AGENT_NOTE = "agent-device needs Node.js.";
/** The pinned agent-device version the service looks for under its data directory. */
const AGENT_DEVICE_VERSION = "0.21.44";
/** Words the page must never draw: a comparison, an update claim, the vendor's install steps or an install button. */
const FORBIDDEN = /Update available|latest|tested with|Show steps|Hide steps|Steps from|Copy command|opens in your browser|Install|download/i;

let service: Service;
let bin = "";
let threadId = "";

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

/** True when a program of this name is already on the host PATH, where the service would find it behind the stand-ins. */
function onHostPath(program: string): boolean {
  const names = process.platform === "win32" ? [`${program}.exe`, `${program}.cmd`, `${program}.bat`] : [program];
  return (process.env.PATH ?? "").split(delimiter).some((dir) => dir && names.some((name) => existsSync(join(dir, name))));
}

test.beforeAll(async () => {
  bin = mkdtempSync(join(tmpdir(), "orbyn-tool-versions-"));
  // adb answers `devices` so Android is available and the Devices tab opens; `version` prints two lines, and only the
  // second one ("Version ...") is the tool's own version.
  writeTool(
    "adb",
    `#!/bin/sh
if [ "$1" = "devices" ]; then printf 'List of devices attached\\n'; fi
if [ "$1" = "version" ]; then printf 'Android Debug Bridge version 1.0.41\\nVersion ${ADB_VERSION}\\nInstalled as /stand-in/adb\\n'; fi
exit 0
`,
    `@echo off\r\nif "%~1"=="devices" echo List of devices attached\r\nif "%~1"=="version" (echo Android Debug Bridge version 1.0.41& echo Version ${ADB_VERSION})\r\nexit /b 0\r\n`,
  );
  writeTool(
    "emulator",
    `#!/bin/sh
if [ "$1" = "-version" ]; then printf 'Android emulator version ${EMULATOR_VERSION} (build_id 12345678) (CL:N/A)\\n'; fi
exit 0
`,
    `@echo off\r\nif "%~1"=="-version" echo Android emulator version ${EMULATOR_VERSION} (build_id 12345678) (CL:N/A)\r\nexit /b 0\r\n`,
  );
  // The service asks Node.js for `--version` before it calls an installed agent-device ready. This stand-in fails only
  // that one question and hands everything else to the real Node.js, so nothing else that runs `node` is disturbed.
  writeTool(
    "node",
    `#!/bin/sh\nif [ "$1" = "--version" ]; then printf '${NODE_STDERR}\\n' >&2; exit 1; fi\nexec "${process.execPath}" "$@"\n`,
    `@echo off\r\nif "%~1"=="--version" (echo ${NODE_STDERR} 1>&2& exit /b 1)\r\n"${process.execPath.replace(/%/g, "%%")}" %*\r\n`,
  );

  const started = await startProject({ path: [bin], fakeEngines: true });
  service = started.service;
  // An installed agent-device is a pinned folder under the data directory; with the failing node, its row is Failed.
  mkdirSync(join(service.dataDir, "devices", "agent-device", AGENT_DEVICE_VERSION, "bin"), { recursive: true });
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: started.projectId,
    engine: started.engines[0]?.id,
    model: null,
    title: "Tool versions",
    worktree: null,
    skill_profile: null,
  });
  threadId = thread.id;
});

test.afterAll(async () => {
  await service?.stop();
  if (bin) rmSync(bin, { recursive: true, force: true });
});

test.beforeEach(async ({ page }) => {
  test.setTimeout(60_000);
  await page.setViewportSize({ width: 1500, height: 900 });
});

/** Every `GET /api/devices/tools` the page sends, by exact path, so the agent-device install route never counts. */
function countToolReads(page: Page): { count(): number } {
  let reads = 0;
  page.on("request", (request) => {
    if (request.method() === "GET" && new URL(request.url()).pathname === TOOLS_PATH) reads += 1;
  });
  return { count: () => reads };
}

/** Opens the thread, the Devices tab, its "⋯" menu and "Tool versions…", and returns the Devices section. */
async function openVersions(page: Page): Promise<Locator> {
  await page.goto(`${service.page}#/threads/${threadId}`);
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible();
  const panel = await openPanelTab(page, "Devices");
  await panel.getByRole("button", { name: "Devices menu", exact: true }).click();
  await page.getByRole("menuitem", { name: /Tool versions/ }).click();
  await expect(panel.getByRole("heading", { name: "Tool versions", exact: true })).toBeVisible();
  return panel.getByRole("region", { name: "Devices", exact: true });
}

/** One row of the versions list, found by the tool name it draws. */
function row(devices: Locator, name: string): Locator {
  return devices.getByRole("list", { name: "Tool versions", exact: true }).getByRole("listitem")
    .filter({ has: devices.page().getByText(name, { exact: true }) });
}

test("Ready rows show the version each stand-in prints and the Failed row shows the service's note", async ({ page }) => {
  const devices = await openVersions(page);
  const list = devices.getByRole("list", { name: "Tool versions", exact: true });
  await expect(list.getByRole("listitem")).toHaveCount(4);

  const adb = row(devices, "adb");
  await expect(adb.getByText("Ready", { exact: true })).toBeVisible();
  await expect(adb.getByText(`Version ${ADB_VERSION}`, { exact: true })).toBeVisible();
  const emulator = row(devices, "emulator");
  await expect(emulator.getByText("Ready", { exact: true })).toBeVisible();
  await expect(emulator.getByText(`Version ${EMULATOR_VERSION}`, { exact: true })).toBeVisible();

  const agent = row(devices, "agent-device");
  await expect(agent.getByText("Failed", { exact: true })).toBeVisible();
  await expect(agent.getByText(AGENT_NOTE, { exact: true })).toBeVisible();
  // The service answers with its own sentence; the stand-in's stderr never reaches a row.
  await expect(devices).not.toContainText(NODE_STDERR);
  await expect(agent.getByText("Not found on this computer")).toHaveCount(0);

  // The page draws what the service answered, so cross-check the same rows over the service.
  const listed = await service.api<DeviceToolList>("GET", TOOLS_PATH);
  // xcrun is left out: a host with its own xcrun reads it ready, which the Missing test below skips for.
  expect(listed.tools.filter((tool) => tool.id !== "xcrun").map((tool) => [tool.id, tool.state, tool.version ?? null])).toEqual([
    ["adb", "ready", ADB_VERSION],
    ["emulator", "ready", EMULATOR_VERSION],
    ["agent-device", "failed", AGENT_DEVICE_VERSION],
  ]);
  expect(listed.tools.find((tool) => tool.id === "agent-device")?.note).toBe(AGENT_NOTE);
});

test("a tool that is not on the computer says it was not found", async ({ page }) => {
  test.skip(onHostPath("xcrun"), "This host has its own xcrun on PATH, so the service cannot read it as missing.");
  const devices = await openVersions(page);
  const xcrun = row(devices, "xcrun");
  await expect(xcrun.getByText("Missing", { exact: true })).toBeVisible();
  await expect(xcrun.getByText("Not found on this computer", { exact: true })).toBeVisible();
  await expect(xcrun.getByText(/^Version /)).toHaveCount(0);
});

test("the Checked line shows a time, and the page claims no update, latest version or install steps", async ({ page }) => {
  const devices = await openVersions(page);
  await expect(row(devices, "adb")).toBeVisible();
  await expect(devices.getByText(/^Checked \d\d:\d\d$/)).toBeVisible();
  await expect(devices.getByText("Not checked yet")).toHaveCount(0);
  await expect(devices.getByText(/Tool versions are not available on this service yet/)).toHaveCount(0);
  await expect(devices.getByRole("button", { name: "Check again", exact: true })).toBeVisible();

  await expect(devices).not.toContainText(FORBIDDEN);
  for (const name of [/Install/, /Show steps|Hide steps/, /Update/, /Copy command/]) {
    await expect(devices.getByRole("button", { name })).toHaveCount(0);
  }
  await expect(devices.getByRole("link")).toHaveCount(0);
});

test("Check again sends exactly one more tools read and redraws the same rows", async ({ page }) => {
  const reads = countToolReads(page);
  const devices = await openVersions(page);
  await expect(row(devices, "adb").getByText(`Version ${ADB_VERSION}`, { exact: true })).toBeVisible();
  await expect(devices.getByText(/^Checked \d\d:\d\d$/)).toBeVisible();
  const again = devices.getByRole("button", { name: "Check again", exact: true });
  await expect(again).toBeEnabled();
  // Let any read the page's own mount still has in flight settle before the count is taken.
  await page.waitForTimeout(500);
  const before = reads.count();
  expect(before).toBeGreaterThan(0);

  const answered = page.waitForResponse((response) =>
    response.request().method() === "GET" && new URL(response.url()).pathname === TOOLS_PATH);
  await again.click();
  expect((await answered).status()).toBe(200);
  await expect(devices.getByRole("button", { name: "Check again", exact: true })).toBeEnabled();
  await expect(devices.getByRole("status").filter({ hasText: "Checking…" })).toHaveCount(0);
  await page.waitForTimeout(500);

  expect(reads.count()).toBe(before + 1);
  await expect(row(devices, "adb").getByText(`Version ${ADB_VERSION}`, { exact: true })).toBeVisible();
  await expect(row(devices, "emulator").getByText(`Version ${EMULATOR_VERSION}`, { exact: true })).toBeVisible();
  await expect(row(devices, "agent-device").getByText(AGENT_NOTE, { exact: true })).toBeVisible();
  await expect(devices.getByText(/^Checked \d\d:\d\d$/)).toBeVisible();
  await expect(devices).not.toContainText(FORBIDDEN);
});
