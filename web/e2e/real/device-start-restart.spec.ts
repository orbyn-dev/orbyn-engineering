import { expect, test } from "@playwright/test";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { openPanelTab, startProject, type Service } from "./service";

/**
 * Device restart and start against the real orbynd. Stand-in `adb` and `emulator` programs (POSIX shell, one state
 * folder beside them) put an emulator in each state the service can read: it is listed but answers nothing for ten
 * seconds (frozen); Restart device asks `adb emu kill` and spawns `emulator -avd`, which here exits with code 3 at
 * once (crashed, with its exit code); Start it again spawns an emulator that stays up and answers (booted). The
 * state is read from the service, so nothing about the device is faked in the page.
 */

type Row = { id: string; name: string; state: string; exit_code?: number; unresponsive_secs?: number };

let service: Service;
let bin = "";
let state = "";
let threadId = "";

const ADB = `#!/bin/sh
S="$(dirname "$0")/state"
printf '%s\\n' "$*" >> "$S/adb.calls"
case "$*" in
  "devices")
    printf 'List of devices attached\\n'
    [ -e "$S/listed" ] && printf 'emulator-5554\\tdevice\\n'
    exit 0 ;;
  *"emu avd name"*) printf 'Pixel_8\\nOK\\n'; exit 0 ;;
  *"emu kill"*) rm -f "$S/listed" "$S/silent"; touch "$S/killed"; exit 0 ;;
  *"getprop sys.boot_completed"*)
    [ -e "$S/silent" ] && exit 2
    printf '1\\n'; exit 0 ;;
esac
exit 0
`;

const EMULATOR = `#!/bin/sh
S="$(dirname "$0")/state"
case "$1" in
  -version) exit 0 ;;
  -list-avds) printf 'Pixel_8\\n'; exit 0 ;;
  -avd)
    printf '%s\\n' "$*" >> "$S/emulator.calls"
    if [ -e "$S/crash" ]; then exit 3; fi
    touch "$S/listed"
    while [ -e "$S/listed" ]; do sleep 0.2; done
    exit 0 ;;
esac
exit 0
`;

function writeTool(name: string, body: string): void {
  const path = join(bin, name);
  writeFileSync(path, body);
  chmodSync(path, 0o755);
}

async function rows(): Promise<Row[]> {
  const listed = await service.api<{ devices: Row[] }>("GET", "/api/devices");
  return listed.devices;
}

async function until(read: () => Promise<boolean>, what: string, ms = 30_000): Promise<void> {
  const end = Date.now() + ms;
  while (Date.now() < end) {
    if (await read()) return;
    await new Promise((resolve) => setTimeout(resolve, 500));
  }
  const calls = existsSync(join(state, "emulator.calls")) ? readFileSync(join(state, "emulator.calls"), "utf8") : "";
  throw new Error(`timed out waiting for ${what}: ${JSON.stringify(await rows())} ${calls} listed=${existsSync(join(state, "listed"))}`);
}

test.skip(process.platform === "win32", "the stand-in tools are POSIX shell programs");

test.beforeAll(async () => {
  bin = mkdtempSync(join(tmpdir(), "orbyn-device-start-"));
  state = join(bin, "state");
  mkdirSync(state);
  writeTool("adb", ADB);
  writeTool("emulator", EMULATOR);
  writeFileSync(join(state, "listed"), "");
  writeFileSync(join(state, "silent"), "");
  writeFileSync(join(state, "crash"), "");

  const started = await startProject({ path: [bin], fakeEngines: true, enforcePersonKey: false });
  service = started.service;
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: started.projectId,
    engine: started.engines[0]?.id,
    model: null,
    title: "Device restart",
    worktree: null,
    skill_profile: null,
  });
  threadId = thread.id;
  // The service starts the silence clock on its first read, so keep reading until the emulator counts as frozen.
  await until(async () => (await rows()).some((row) => row.state === "frozen"), "the emulator to read as frozen");
});

test.afterAll(async () => {
  await service?.stop();
  if (bin) rmSync(bin, { recursive: true, force: true });
});

test("a frozen emulator restarts, reads as stopped with its exit code, and starts again", async ({ page }) => {
  test.setTimeout(120_000);
  await page.setViewportSize({ width: 1500, height: 900 });
  await page.goto(`${service.page}#/threads/${threadId}`);
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible();

  const panel = await openPanelTab(page, "Devices");
  await panel.getByRole("button", { name: /Pixel_8/ }).click();

  // Frozen: the service's own seconds, then a confirm before anything is stopped.
  const overlay = page.getByRole("alert").filter({ hasText: "Not responding" });
  await expect(overlay).toContainText(/The emulator has not answered for \d+ seconds?\./);
  await overlay.getByRole("button", { name: "Restart device" }).click();
  const dialog = page.getByRole("dialog", { name: "Restart this device?" });
  await expect(dialog).toContainText("It is stopped and started again. Anything open on it is lost.");
  expect(existsSync(join(state, "killed"))).toBe(false);
  await dialog.getByRole("button", { name: "Restart device" }).click();

  // The service asked adb to kill the listed serial, then spawned the emulator for that AVD; it exited with code 3.
  await expect(page.getByRole("alert").filter({ hasText: "The device stopped" })).toContainText("Exit code 3");
  expect(readFileSync(join(state, "adb.calls"), "utf8")).toContain("-s emulator-5554 emu kill");
  expect(readFileSync(join(state, "emulator.calls"), "utf8")).toContain("-avd Pixel_8");
  const crashed = (await rows()).find((row) => row.name === "Pixel_8");
  expect(crashed).toMatchObject({ state: "crashed", exit_code: 3 });

  // Start it again has no confirm; this emulator stays up and answers.
  rmSync(join(state, "crash"));
  await page.getByRole("button", { name: "Start it again" }).click();
  // The restart was accepted a moment ago, so the service refuses a second start inside its ten second cap, verbatim.
  await expect(page.getByText("Couldn’t start Pixel_8. That device was just started. Wait a few seconds.")).toBeVisible();
  expect(readFileSync(join(state, "emulator.calls"), "utf8").trim().split("\n")).toHaveLength(1);
  await page.waitForTimeout(10_500);
  await page.getByRole("button", { name: "Try again" }).click();
  await until(async () => (await rows()).some((row) => row.name === "Pixel_8" && row.state === "booted"), "the emulator to read as booted");
  await expect(page.getByRole("alert").filter({ hasText: "The device stopped" })).toHaveCount(0);
  expect(readFileSync(join(state, "emulator.calls"), "utf8").trim().split("\n")).toHaveLength(2);
});
