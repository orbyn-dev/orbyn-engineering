import { expect, test } from "@playwright/test";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { openPanelTab, startProject, type Service } from "./service";

/**
 * H21: the setup hub's optional agent-device row and its one install against the real orbynd. Stand-in `adb` and
 * `emulator` programs make Android available, so the Devices tab opens; a stand-in `agent-device` on PATH proves the
 * service never runs the PATH copy. The Tools step reads every row from the service (#2157). The agent-access switch is
 * drawn only where the page can send the person key, and a browser tab has no shell to send it, so this spec stops at
 * the Tools step.
 */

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

test.beforeAll(async () => {
  bin = mkdtempSync(join(tmpdir(), "orbyn-device-setup-"));
  // The service reports Android available only when both programs resolve and answer.
  writeTool(
    "adb",
    '#!/bin/sh\nif [ "$1" = "devices" ]; then printf \'List of devices attached\\n\'; fi\nexit 0\n',
    '@echo off\r\nif "%~1"=="devices" echo List of devices attached\r\nexit /b 0\r\n',
  );
  writeTool("emulator", "#!/bin/sh\nexit 0\n", "@echo off\r\nexit /b 0\r\n");
  // Orbyn inspects its own installed copy; it must never run an agent-device that happens to be on PATH.
  writeTool(
    "agent-device",
    '#!/bin/sh\nprintf \'called\\n\' >> "$(dirname "$0")/agent-device.calls"\nprintf \'0.21.44\\n\'\n',
    '@echo off\r\necho called>>"%~dp0agent-device.calls"\r\necho 0.21.44\r\n',
  );

  const started = await startProject({ path: [bin], fakeEngines: true });
  service = started.service;
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: started.projectId,
    engine: started.engines[0]?.id,
    model: null,
    title: "Device setup",
    worktree: null,
    skill_profile: null,
  });
  threadId = thread.id;
});

test.afterAll(async () => {
  await service?.stop();
  if (bin) rmSync(bin, { recursive: true, force: true });
});

test("the setup hub reads the real tool rows and sends one agent-device install", async ({ page }) => {
  test.setTimeout(60_000);
  await page.setViewportSize({ width: 1500, height: 900 });
  await page.goto(`${service.page}#/threads/${threadId}`);
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible();

  const panel = await openPanelTab(page, "Devices");
  await panel.getByRole("button", { name: "Devices menu", exact: true }).click();
  await page.getByRole("menuitem", { name: /Setup and tools/ }).click();

  // Platform choice: the hub preselects the host's platform; this spec uses Android on every host.
  await expect(page.getByRole("heading", { name: "Choose a platform" })).toBeVisible();
  if (process.platform !== "darwin") {
    await expect(page.getByRole("radio", { name: /iOS Simulator/ })).toBeDisabled();
  }
  const android = page.getByRole("radio", { name: /Android Emulator/ });
  await android.click();
  await expect(android).toHaveAttribute("aria-checked", "true");
  await page.getByRole("button", { name: "Continue" }).click();

  // The Tools step reads its platform rows and the agent-device row from the service, so no Planned notice shows.
  await expect(page.getByRole("heading", { name: "Tools for the Android Emulator" })).toBeVisible();
  await expect(page.getByText(/Tool checks and setup are not available on this service yet/)).toHaveCount(0);
  const tools = page.getByRole("list", { name: "Tools" });
  for (const id of ["adb", "emulator"]) {
    await expect(tools.getByRole("listitem").filter({ hasText: id }).first()).toBeVisible();
  }
  const agent = tools.getByRole("listitem").filter({ hasText: "agent-device" });
  await expect(agent).toBeVisible();
  await expect(agent.getByText("Missing")).toBeVisible();
  await expect(agent).toContainText("Installs into Orbyn’s own folder");
  await expect(agent).toContainText("Install downloads agent-device 0.21.44");
  await expect(agent).toContainText("Nothing is run and nothing is added to your PATH.");
  await expect(agent.getByRole("button", { name: "Install" })).toBeVisible();

  // The same read over the service, where the stand-in PATH tools are the platform rows and agent-device is optional.
  const listed = await service.api<{ tools: { id: string; required: boolean; state: string }[] }>("GET", "/api/devices/tools");
  expect(listed.tools.map((tool) => tool.id)).toEqual(["adb", "emulator", "xcrun", "agent-device"]);
  expect(listed.tools.filter((tool) => tool.required && tool.state === "ready").map((tool) => tool.id))
    .toEqual(expect.arrayContaining(["adb", "emulator"]));
  expect(listed.tools.find((tool) => tool.id === "agent-device")).toMatchObject({ required: false, state: "missing" });
  expect(existsSync(join(bin, "agent-device.calls"))).toBe(false);

  // The route treats an already present pinned version as an idempotent install. Its answer and the read-back are the
  // real service's; the tarball download and unpack are covered by the service's own route tests, not by this browser.
  const installed = join(service.dataDir, "devices", "agent-device", "0.21.44");
  expect(existsSync(installed)).toBe(false);
  mkdirSync(join(installed, "bin"), { recursive: true });
  writeFileSync(join(installed, "bin", "agent-device.mjs"), "console.log('0.21.44');\n");

  const installs: string[] = [];
  page.on("request", (request) => {
    if (request.method() === "POST" && new URL(request.url()).pathname === "/api/devices/tools/agent-device/install") {
      installs.push(request.url());
    }
  });
  const answered = page.waitForResponse((response) =>
    response.request().method() === "POST" &&
    new URL(response.url()).pathname === "/api/devices/tools/agent-device/install",
  );
  await agent.getByRole("button", { name: "Install" }).click();
  const response = await answered;
  expect(response.status()).toBe(200);
  expect(await response.json()).toEqual({ state: "done", version: "0.21.44" });

  // The done answer makes the hub read the rows again rather than assume the row is ready.
  await expect(agent.getByText("Ready")).toBeVisible();
  await expect(agent).toContainText("Version 0.21.44");
  await expect(agent.getByRole("button", { name: "Install" })).toHaveCount(0);
  expect(installs).toHaveLength(1);
  expect(existsSync(join(bin, "agent-device.calls"))).toBe(false);

  const after = await service.api<{ tools: { id: string; required: boolean; state: string; version?: string }[] }>("GET", "/api/devices/tools");
  expect(after.tools.find((tool) => tool.id === "agent-device"))
    .toMatchObject({ required: false, state: "ready", version: "0.21.44" });
});
