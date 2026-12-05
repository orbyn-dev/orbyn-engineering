import { expect, test, type Page } from "@playwright/test";
import { chmodSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { openPanelTab, startProject, type Service } from "./service";

/**
 * H21/H27: the Devices setup hub's own steps against the real orbynd, with the shared fake adb/emulator fixture
 * (crates/orbynd/tests/fixtures/devices-fake-tool.js) first on PATH. The Tools step reads its rows from the service's
 * own `GET /api/devices/tools`, Check again re-reads them, and the stepper runs to the ready summary. A Missing row and
 * its note are not run here: the Devices tab only opens while Android is available, and the box has a real adb on PATH. The Devices menu and the device
 * tab menu then open the hub straight on its Agent access step. The switch's own click is
 * `agent-access-hub.spec.ts`'s subject.
 */
test.describe.configure({ mode: "serial" });

const FIXTURE = resolve(import.meta.dirname, "../../../crates/orbynd/tests/fixtures/devices-fake-tool.js");
const OFF = "Off. Agents cannot use devices.";

let service: Service;
let bin = "";
let stateDir = "";
let threadId = "";

function writeTool(tool: string): void {
  const path = join(bin, tool);
  if (process.platform === "win32") {
    const node = process.execPath.replace(/%/g, "%%");
    writeFileSync(`${path}.cmd`, `@echo off\r\n"${node}" "${FIXTURE.replace(/%/g, "%%")}" ${tool} "${stateDir.replace(/%/g, "%%")}" %*\r\n`);
    return;
  }
  writeFileSync(path, `#!/bin/sh\nexec "${process.execPath}" "${FIXTURE}" ${tool} "${stateDir}" "$@"\n`);
  chmodSync(path, 0o755);
}

test.beforeAll(async () => {
  bin = mkdtempSync(join(tmpdir(), "orbyn-setup-hub-bin-"));
  stateDir = mkdtempSync(join(tmpdir(), "orbyn-setup-hub-state-"));
  writeFileSync(join(stateDir, "android_mode"), "flat");
  writeFileSync(join(stateDir, "booted"), "1");
  writeFileSync(join(stateDir, "orientation"), "0");
  writeFileSync(join(stateDir, "calls.ndjson"), "");
  writeTool("adb");
  writeTool("emulator");
  // builtUi: false: the tool rows and Check again need the dev-preview person key, which a production build lacks without a desktop shell
  const started = await startProject({ path: [bin], fakeEngines: true, builtUi: false });
  service = started.service;
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: started.projectId,
    engine: started.engines[0]?.id,
    model: null,
    title: "Setup hub",
    worktree: null,
    skill_profile: null,
  });
  threadId = thread.id;
});

test.afterAll(async () => {
  await service?.stop();
  if (bin) rmSync(bin, { recursive: true, force: true });
  if (stateDir) rmSync(stateDir, { recursive: true, force: true });
});

async function openThread(page: Page) {
  await page.setViewportSize({ width: 1500, height: 900 });
  await page.goto(`${service.page}#/threads/${threadId}`);
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible();
  return openPanelTab(page, "Devices");
}

test("the tool rows read from the service, Check again re-reads them, and the stepper ends at the ready summary", async ({ page }) => {
  test.setTimeout(90_000);
  const panel = await openThread(page);
  await panel.getByRole("button", { name: "Devices menu", exact: true }).click();
  await page.getByRole("menuitem", { name: /Setup and tools/ }).click();

  // Platform: off a Mac the iOS card is disabled and Android stays choosable.
  await expect(page.getByRole("heading", { name: "Choose a platform" })).toBeVisible();
  const ios = page.getByRole("radio", { name: /iOS Simulator/ });
  if (process.platform !== "darwin") {
    await expect(ios).toBeDisabled();
    await expect(ios).toHaveAttribute("aria-checked", "false");
  }
  const android = page.getByRole("radio", { name: /Android Emulator/ });
  await android.click();
  await expect(android).toHaveAttribute("aria-checked", "true");
  await page.getByRole("button", { name: "Continue", exact: true }).click();

  // Tools: the rows are the service's own, with no vendor steps offered; Check again re-reads them.
  await expect(page.getByRole("heading", { name: "Tools for the Android Emulator" })).toBeVisible();
  const tools = page.getByRole("list", { name: "Tools" });
  for (const id of ["adb", "emulator"]) {
    const row = tools.getByRole("listitem").filter({ hasText: id }).first();
    await expect(row).toContainText("Ready");
    await expect(row.getByRole("button", { name: /steps/ })).toHaveCount(0);
  }
  const listed = await service.api<{ tools: { id: string; required: boolean; state: string }[] }>("GET", "/api/devices/tools");
  expect(listed.tools.filter((tool) => tool.required && tool.state === "ready").map((tool) => tool.id)).toEqual(expect.arrayContaining(["adb", "emulator"]));
  const reread = page.waitForResponse((response) => new URL(response.url()).pathname === "/api/devices/tools");
  await page.getByRole("button", { name: "Check again", exact: true }).click();
  expect((await reread).status()).toBe(200);
  await expect(page.getByText(/2 of 3 ready · agent-device is optional/)).toBeVisible();
  const next = page.getByRole("button", { name: "Continue", exact: true });
  await expect(next).toBeEnabled();
  await next.click();

  // Agent access: off by default with the switch unchecked and the service's own sentence.
  await expect(page.getByRole("heading", { name: "Agent access", exact: true, level: 3 })).toBeVisible();
  await expect(page.getByRole("list", { name: "Device setup steps" }).getByRole("button", { name: /Agent access/ })).toHaveAttribute("aria-current", "step");
  await expect(page.locator("section.ag-access").getByRole("status")).toHaveText(OFF);
  await expect(page.getByRole("switch", { name: "Let agents use devices" })).toHaveAttribute("aria-checked", "false");
  expect((await service.api<{ enabled: boolean }>("GET", "/api/devices/agent-access")).enabled).toBe(false);
  await page.getByRole("button", { name: "Finish", exact: true }).click();

  // Ready summary: the platform line, the required rows, the access line, and Change goes back to step 3.
  const done = page.getByRole("region", { name: "Devices are ready" });
  await expect(done.getByRole("heading", { name: "Devices are ready" })).toBeVisible();
  await expect(done).toContainText("Android Emulator is set up on this computer.");
  await expect(done.getByRole("listitem").filter({ hasText: "adb" }).first()).toContainText("Ready");
  await expect(done.getByText(OFF)).toBeVisible();
  await done.getByRole("button", { name: "Change", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Agent access", exact: true, level: 3 })).toBeVisible();
  await page.getByRole("button", { name: "Finish", exact: true }).click();
  await page.getByRole("button", { name: "Open Pixel_8", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Devices are ready" })).toHaveCount(0);
  await expect(panel.getByRole("tab", { name: "Pixel_8", exact: true })).toHaveAttribute("aria-selected", "true");
});

test("the Devices menu and the device tab menu both open the hub on Agent access", async ({ page }) => {
  test.setTimeout(60_000);
  let panel = await openThread(page);
  await panel.getByRole("button", { name: "Devices menu", exact: true }).click();
  await page.getByRole("menuitem", { name: "Agent access…", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Agent access", exact: true, level: 3 })).toBeVisible();
  await expect(page.locator("section.ag-access").getByRole("status")).toHaveText(OFF);
  await page.getByRole("button", { name: "Back to devices", exact: true }).first().click();
  await expect(page.getByRole("heading", { name: "Agent access", exact: true, level: 3 })).toHaveCount(0);

  panel = await openPanelTab(page, "Devices");
  await panel.getByRole("list", { name: "Devices" }).getByRole("button", { name: /Pixel_8/ }).click();
  await expect(panel.getByRole("tab", { name: "Pixel_8", exact: true })).toHaveAttribute("aria-selected", "true");
  await panel.getByRole("button", { name: "Device tab menu" }).click();
  await page.getByRole("menuitem", { name: "Agent access…", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Agent access", exact: true, level: 3 })).toBeVisible();
  await expect(page.locator("section.ag-access").getByRole("status")).toHaveText(OFF);
});
