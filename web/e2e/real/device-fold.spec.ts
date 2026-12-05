import { expect, test, type Page } from "@playwright/test";
import { chmodSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { openPanelTab, startProject, type Service } from "./service";

/**
 * H24/H25: the fold, unfold, hinge angle and hinge preset controls against the real orbynd, with the shared fake
 * adb/emulator/xcrun fixture on the service PATH in its `foldable` mode. Each click is checked against the service's
 * own adb argv in the fixture's call log, and the controls are checked to be absent on a flat Android device and on
 * iOS. The fixture stands in for the emulator: a real foldable emulator is not run here.
 */

const FIXTURE = resolve(import.meta.dirname, "../../../crates/orbynd/tests/fixtures/devices-fake-tool.js");
const SERIAL = "emulator-5554";

let service: Service;
let bin = "";
let stateDir = "";
let threadId = "";

function writeTool(tool: string): void {
  const path = join(bin, tool);
  if (process.platform === "win32") {
    const node = process.execPath.replace(/%/g, "%%");
    const fixture = FIXTURE.replace(/%/g, "%%");
    const dir = stateDir.replace(/%/g, "%%");
    writeFileSync(`${path}.cmd`, `@echo off\r\n"${node}" "${fixture}" ${tool} "${dir}" %*\r\n`);
    return;
  }
  writeFileSync(path, `#!/bin/sh\nexec "${process.execPath}" "${FIXTURE}" ${tool} "${stateDir}" "$@"\n`);
  chmodSync(path, 0o755);
}

interface ToolCall {
  tool: string;
  args: string[];
}

function calls(): ToolCall[] {
  const path = join(stateDir, "calls.ndjson");
  if (!existsSync(path)) return [];
  return readFileSync(path, "utf8")
    .split("\n")
    .filter(Boolean)
    .flatMap((line) => {
      try {
        return [JSON.parse(line) as ToolCall];
      } catch {
        return [];
      }
    });
}

/** How many times the fixture ran `adb` with exactly these arguments. */
function adbCount(...args: string[]): number {
  return calls().filter((call) =>
    call.tool === "adb" && call.args.length === args.length && call.args.every((part, index) => part === args[index]),
  ).length;
}

/** Runs `click`, then waits for exactly one more adb call with these arguments: the service's own argv for that write. */
async function expectsAdb(click: () => Promise<void>, ...args: string[]): Promise<void> {
  const before = adbCount(...args);
  await click();
  await expect.poll(() => adbCount(...args), { timeout: 10_000 }).toBe(before + 1);
}

function resetDeviceState(mode: "flat" | "foldable"): void {
  writeFileSync(join(stateDir, "android_mode"), mode);
  writeFileSync(join(stateDir, "fold"), "opened");
  writeFileSync(join(stateDir, "hinge"), "180");
  writeFileSync(join(stateDir, "booted"), "1");
  writeFileSync(join(stateDir, "calls.ndjson"), "");
}

async function openDevices(page: Page) {
  await page.goto(`${service.page}#/threads/${threadId}`);
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible();
  await page.addStyleTag({ content: ".dev-live{width:162px!important;height:360px!important}.dev-live-shot{width:100%!important;height:100%!important}" });
  return openPanelTab(page, "Devices");
}

test.beforeAll(async () => {
  bin = mkdtempSync(join(tmpdir(), "orbyn-device-fold-bin-"));
  stateDir = mkdtempSync(join(tmpdir(), "orbyn-device-fold-state-"));
  for (const tool of ["adb", "emulator", "xcrun"]) writeTool(tool);
  writeFileSync(join(stateDir, "ios_mode"), "normal");
  writeFileSync(join(stateDir, "wm_size"), "1080x2400");
  writeFileSync(join(stateDir, "screenshot_text"), "\0ORBYN_FOLD_FRAME");
  writeFileSync(join(stateDir, "screenshot_bytes"), "4096");
  resetDeviceState("foldable");

  const started = await startProject({ path: [bin], fakeEngines: true });
  service = started.service;
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: started.projectId,
    engine: started.engines[0]?.id,
    model: null,
    title: "Device fold",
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

// H25 and H24: Fold and Unfold, then the hinge angle and the three presets, each as the service's own adb argv.
test("a foldable device folds, unfolds, takes a hinge angle and the presets", async ({ page }) => {
  test.setTimeout(90_000);
  resetDeviceState("foldable");
  await page.setViewportSize({ width: 1500, height: 900 });
  const panel = await openDevices(page);
  await panel.getByRole("list", { name: "Devices" }).getByRole("button", { name: /Pixel_Fold/ }).click();
  const toolbar = panel.getByRole("toolbar", { name: "Device controls" });
  await expect(toolbar).toBeVisible({ timeout: 20_000 });
  const posture = panel.getByLabel("Posture", { exact: true });
  await expect(posture).toContainText("180°");

  // Open: Fold is offered, Unfold is not.
  await expect(toolbar.getByRole("button", { name: "Fold", exact: true })).toBeVisible();
  await expect(toolbar.getByRole("button", { name: "Unfold", exact: true })).toHaveCount(0);
  await expectsAdb(() => toolbar.getByRole("button", { name: "Fold", exact: true }).click(), "-s", SERIAL, "emu", "fold");
  await expect(toolbar.getByRole("button", { name: "Unfold", exact: true })).toBeVisible();
  await expect(toolbar.getByRole("button", { name: "Fold", exact: true })).toHaveCount(0);
  await expect(posture).toContainText("0°");
  await expectsAdb(() => toolbar.getByRole("button", { name: "Unfold", exact: true }).click(), "-s", SERIAL, "emu", "unfold");
  await expect(toolbar.getByRole("button", { name: "Fold", exact: true })).toBeVisible();
  await expect(posture).toContainText("180°");

  // A free hinge angle: the slider's value is what the service sends.
  await toolbar.getByRole("button", { name: "Hinge angle", exact: true }).click();
  const dialog = panel.getByRole("dialog", { name: "Hinge angle" });
  await expect(dialog).toBeVisible();
  await dialog.getByRole("slider", { name: "Angle in degrees" }).fill("90");
  await expect(dialog).toContainText("90°");
  await expectsAdb(
    () => dialog.getByRole("button", { name: "Set angle", exact: true }).click(),
    "-s", SERIAL, "emu", "sensor", "set", "hinge-angle0", "90",
  );
  await expect(dialog).toBeHidden();
  await expect(posture).toContainText("90°");

  // The presets: Closed folds, Half open is 130 degrees, Open unfolds.
  const preset = async (name: string, ...argv: string[]) => {
    await toolbar.getByRole("button", { name: "Hinge angle", exact: true }).click();
    const open = panel.getByRole("dialog", { name: "Hinge angle" });
    await expect(open).toBeVisible();
    await expectsAdb(() => open.getByRole("button", { name, exact: true }).click(), "-s", SERIAL, ...argv);
    await expect(open).toBeHidden();
  };
  await preset("Closed", "emu", "fold");
  await expect(posture).toContainText("0°");
  await preset("Half open", "emu", "sensor", "set", "hinge-angle0", "130");
  await expect(posture).toContainText("130°");
  await preset("Open", "emu", "unfold");
  await expect(posture).toContainText("180°");
});

// H24 and H25: no fold controls on a flat Android device or on iOS, and the service refuses a fold on a flat one.
test("a flat Android device and an iOS simulator have no fold controls", async ({ page }) => {
  test.setTimeout(60_000);
  resetDeviceState("flat");
  await page.setViewportSize({ width: 1500, height: 900 });
  const panel = await openDevices(page);
  const list = panel.getByRole("list", { name: "Devices" });
  await expect(list.getByRole("button", { name: /Pixel_8/ })).toContainText("Running");
  await expect(list.getByRole("button", { name: /iPhone 17 Pro/ })).toBeVisible();

  const noFold = async () => {
    for (const name of ["Fold", "Unfold", "Hinge angle"]) {
      await expect(panel.getByRole("button", { name, exact: true })).toHaveCount(0);
    }
    await expect(panel.getByLabel("Posture", { exact: true })).toHaveCount(0);
  };

  await list.getByRole("button", { name: /Pixel_8/ }).click();
  await expect(panel.getByRole("tab", { name: "Pixel_8", exact: true })).toHaveAttribute("aria-selected", "true");
  // The rest of the rail is drawn (so the absence below is not just a rail that never loaded).
  await expect(panel.getByRole("toolbar", { name: "Device controls" }).getByRole("button", { name: "Home", exact: true })).toBeVisible({ timeout: 20_000 });
  await noFold();

  await panel.getByRole("button", { name: "Open another device" }).click();
  await page.getByRole("menuitem", { name: /iPhone 17 Pro/ }).click();
  await expect(panel.getByRole("tab", { name: "iPhone 17 Pro", exact: true })).toHaveAttribute("aria-selected", "true");
  await expect(panel.getByRole("toolbar", { name: "Device controls" })).toBeVisible({ timeout: 20_000 });
  await noFold();

  // The service says so too: a fold sent to the flat device is refused and never reaches adb.
  const before = adbCount("-s", SERIAL, "emu", "fold");
  await expect(service.api("POST", "/api/devices/android:Pixel_8/actions", { type: "fold" })).rejects.toThrow(/422.*not_foldable/s);
  expect(adbCount("-s", SERIAL, "emu", "fold")).toBe(before);
});
