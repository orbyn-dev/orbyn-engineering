import { expect, test, type Page } from "@playwright/test";
import { chmodSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { openPanelTab, startProject, type Service } from "./service";

/**
 * H20/H22/H23: the Devices panel against the real orbynd, with the shared fake adb/emulator/xcrun fixture on the
 * service PATH. This browser run covers the polled `frame` action, the Android rail's buttons and rotate, typing,
 * live-screen taps and swipes, then the device list, tabs, rename, float/dock/close and the platform read failure.
 */

const FIXTURE = resolve(import.meta.dirname, "../../../crates/orbynd/tests/fixtures/devices-fake-tool.js");
const PNG_PREFIX = "data:image/png;base64,";
/** The fixture puts this text after the PNG magic bytes, so one frame proves it came from `exec-out screencap`. */
const FRAME_TEXT = "ORBYN_LIVE_FRAME";
const PIXEL_ID = "android:Pixel_8";
const ACTIONS_PATH = "/api/devices/android:Pixel_8/actions";

let service: Service;
let bin = "";
let stateDir = "";
let threadId = "";

/** A tiny program beside the fixture's other tools. Linux runs it directly; Windows runs the matching `.cmd`. */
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

/** Every call the fixture wrote, oldest first. */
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
      // A fixture can be appending the next line while the test reads; an incomplete line is simply retried.
      try {
        return [JSON.parse(line) as ToolCall];
      } catch {
        return [];
      }
    });
}

/** The app also reads the device on open, so each test starts from a clean call log and flat devices. */
function resetDeviceState(): void {
  writeFileSync(join(stateDir, "android_mode"), "flat");
  writeFileSync(join(stateDir, "orientation"), "0");
  writeFileSync(join(stateDir, "booted"), "1");
  writeFileSync(join(stateDir, "calls.ndjson"), "");
}

/** True when the fixture ran `adb` with exactly these arguments, such as `-s emulator-5554 shell input keyevent KEYCODE_HOME`. */
function adbRan(...args: string[]): boolean {
  return calls().some((call) =>
    call.tool === "adb" &&
    call.args.length === args.length &&
    call.args.every((part, index) => part === args[index]),
  );
}

async function expectAdb(...args: string[]): Promise<void> {
  await expect.poll(() => adbRan(...args), { timeout: 10_000 }).toBe(true);
}

interface ActionCall {
  type: string;
  status: number;
  body: Record<string, unknown>;
  path: string;
}

/** Records every POST /api/devices/{id}/actions the page makes, with the body it sent and the status it got. */
function watchActions(page: Page): ActionCall[] {
  const seen: ActionCall[] = [];
  page.on("response", (response) => {
    const request = response.request();
    if (request.method() !== "POST") return;
    const path = new URL(response.url()).pathname;
    if (!/^\/api\/devices\/[^/]+\/actions$/.test(path)) return;
    let body: Record<string, unknown>;
    try {
      body = request.postDataJSON() as Record<string, unknown>;
    } catch {
      return;
    }
    seen.push({ type: typeof body.type === "string" ? body.type : "", status: response.status(), body, path });
  });
  return seen;
}

async function actionAfter(
  seen: ActionCall[],
  before: number,
  match: (call: ActionCall) => boolean,
): Promise<ActionCall> {
  await expect.poll(() => seen.slice(before).some(match), { timeout: 15_000 }).toBe(true);
  return seen.slice(before).find(match)!;
}

/** The service maps a fraction to a pixel with `fraction * (dimension - 1)` rounded, so the test does too. */
const pixel = (fraction: number, dimension: number): string => String(Math.round(fraction * (dimension - 1)));

async function openDevices(page: Page) {
  await page.goto(`${service.page}#/threads/${threadId}`);
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible();
  // The fixture's frame is a valid PNG signature around test text, not a decodable bitmap, so a broken <img> would
  // otherwise have no box. Give the stand-in live screen the 1080x2400 shape a real screenshot supplies.
  await page.addStyleTag({ content: ".dev-live{width:162px!important;height:360px!important}.dev-live-shot{width:100%!important;height:100%!important}" });
  return openPanelTab(page, "Devices");
}

test.beforeAll(async () => {
  bin = mkdtempSync(join(tmpdir(), "orbyn-devices-live-bin-"));
  stateDir = mkdtempSync(join(tmpdir(), "orbyn-devices-live-state-"));
  for (const tool of ["adb", "emulator", "xcrun"]) writeTool(tool);
  writeFileSync(join(stateDir, "android_mode"), "flat");
  // iOS has no stand-in simulator here, so the service reads the platform as unavailable instead of listing one.
  writeFileSync(join(stateDir, "ios_mode"), "fail");
  writeFileSync(join(stateDir, "booted"), "1");
  writeFileSync(join(stateDir, "orientation"), "0");
  writeFileSync(join(stateDir, "wm_size"), "1080x2400");
  // A real PNG's first byte after the signature is the IHDR length's NUL, and the client's PNG gate requires the
  // base64 to start with `iVBORw0KGgo`; the NUL keeps the fixture's bytes on that same real prefix.
  writeFileSync(join(stateDir, "screenshot_text"), `\0${FRAME_TEXT}`);
  writeFileSync(join(stateDir, "screenshot_bytes"), "4096");
  writeFileSync(join(stateDir, "calls.ndjson"), "");

  const started = await startProject({ path: [bin], fakeEngines: true });
  service = started.service;
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: started.projectId,
    engine: started.engines[0]?.id,
    model: null,
    title: "Devices live",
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

// H20: the list, the tab and the polled frame.
test("the list opens the stand-in AVD and its live screen is built from polled frames", async ({ page }) => {
  test.setTimeout(60_000);
  resetDeviceState();
  const actions = watchActions(page);
  const frames: string[] = [];
  page.on("response", (response) => {
    const request = response.request();
    if (request.method() !== "POST") return;
    if (!/^\/api\/devices\/[^/]+\/actions$/.test(new URL(response.url()).pathname)) return;
    try {
      if ((request.postDataJSON() as { type?: string }).type !== "frame" || response.status() !== 200) return;
    } catch {
      return;
    }
    void response.json().then((answer: { image?: string }) => {
      if (typeof answer.image === "string") frames.push(answer.image);
    }).catch(() => {});
  });

  await page.setViewportSize({ width: 1500, height: 900 });
  const panel = await openDevices(page);
  const list = panel.getByRole("list", { name: "Devices" });
  await expect(list).toBeVisible();
  await expect(list.getByRole("listitem")).toHaveCount(2);
  const pixelRow = list.getByRole("button", { name: /Pixel_8/ });
  await expect(pixelRow).toContainText("Android 14");
  await expect(pixelRow).toContainText("Running");
  const tabletRow = list.getByRole("button", { name: /Tablet/ });
  await expect(tabletRow).toContainText("Shut down");
  await pixelRow.click();

  await expect(panel.getByRole("tab", { name: "Pixel_8", exact: true })).toHaveAttribute("aria-selected", "true");
  const live = panel.locator('[aria-label="Live screen"]');
  await expect(live).toBeVisible({ timeout: 20_000 });
  const image = live.getByRole("img", { name: "Live screen of Pixel_8" });
  await expect(image).toHaveAttribute("src", /^data:image\/png;base64,/);
  const src = (await image.getAttribute("src"))!;
  const bytes = Buffer.from(src.slice(PNG_PREFIX.length), "base64");
  expect(bytes.subarray(0, 8)).toEqual(Buffer.from("89504e470d0a1a0a", "hex"));
  expect(bytes.includes(Buffer.from(FRAME_TEXT))).toBe(true);

  await expect.poll(
    () => actions.filter((call) => call.type === "frame" && call.status === 200).length,
    { timeout: 20_000 },
  ).toBeGreaterThanOrEqual(2);
  await expect.poll(() => frames.length, { timeout: 20_000 }).toBeGreaterThanOrEqual(2);
  expect(actions.filter((call) => call.type === "frame").every((call) =>
    call.status === 200 && decodeURIComponent(call.path) === ACTIONS_PATH)).toBe(true);
  // The bytes drawn are one of the frame answers, not a locally invented image.
  expect(frames).toContain(src.slice(PNG_PREFIX.length));
  await expectAdb("-s", "emulator-5554", "exec-out", "screencap", "-p");
});

// H23: Home, Back, Recents, rotate, typing, tap and swipe all become the service's own adb argv.
test("the rail, typing and the live screen run the Android input actions", async ({ page }) => {
  test.setTimeout(60_000);
  resetDeviceState();
  const actions = watchActions(page);
  await page.setViewportSize({ width: 1500, height: 900 });
  const panel = await openDevices(page);
  await panel.getByRole("list", { name: "Devices" }).getByRole("button", { name: /Pixel_8/ }).click();
  const toolbar = panel.getByRole("toolbar", { name: "Device controls" });
  await expect(toolbar).toBeVisible();
  const live = panel.locator('[aria-label="Live screen"]');
  await expect(live).toBeVisible({ timeout: 20_000 });
  await expect(panel.getByRole("img", { name: "Live screen of Pixel_8" })).toBeVisible();

  const press = async (name: string, value: string, key: string) => {
    const before = actions.length;
    await toolbar.getByRole("button", { name, exact: true }).click();
    await actionAfter(actions, before, (call) =>
      call.type === "button" && call.body.value === value && call.status === 200);
    await expect(toolbar.getByRole("button", { name, exact: true })).toBeEnabled();
    await expectAdb("-s", "emulator-5554", "shell", "input", "keyevent", key);
  };
  await press("Home", "home", "KEYCODE_HOME");
  await press("Back", "back", "KEYCODE_BACK");
  await press("Recents", "recents", "KEYCODE_APP_SWITCH");

  // The type field is drawn only once the stream runs; Send is the form's one write.
  await panel.getByRole("button", { name: "Type text", exact: true }).click();
  const typed = panel.getByRole("textbox", { name: "Text to type" });
  await expect(typed).toBeVisible();
  await typed.fill("hello world");
  const beforeType = actions.length;
  await panel.locator("form.dev-type").getByRole("button", { name: "Send", exact: true }).click();
  const typeCall = await actionAfter(actions, beforeType, (call) =>
    call.type === "type_text" && call.status === 200);
  expect(typeCall.body.text).toBe("hello world");
  await expectAdb("-s", "emulator-5554", "shell", "input", "text", "hello%sworld");
  await expect(typed).toHaveValue("");

  await live.scrollIntoViewIfNeeded();
  const box = await live.boundingBox();
  expect(box).not.toBeNull();

  const tapPoint = { x: box!.x + box!.width * 0.25, y: box!.y + box!.height * 0.7 };
  const beforeTap = actions.length;
  await page.mouse.click(tapPoint.x, tapPoint.y);
  const tap = await actionAfter(actions, beforeTap, (call) => call.type === "tap" && call.status === 200);
  expect(Number(tap.body.x)).toBeCloseTo(0.25, 1);
  expect(Number(tap.body.y)).toBeCloseTo(0.7, 1);
  await expectAdb("-s", "emulator-5554", "shell", "input", "tap", pixel(Number(tap.body.x), 1080), pixel(Number(tap.body.y), 2400));

  const start = { x: box!.x + box!.width * 0.2, y: box!.y + box!.height * 0.3 };
  const end = { x: box!.x + box!.width * 0.8, y: box!.y + box!.height * 0.7 };
  const beforeSwipe = actions.length;
  await page.mouse.move(start.x, start.y);
  await page.mouse.down();
  await page.mouse.move(end.x, end.y, { steps: 4 });
  await page.mouse.up();
  const swipe = await actionAfter(actions, beforeSwipe, (call) => call.type === "swipe" && call.status === 200);
  expect(Number(swipe.body.x1)).toBeCloseTo(0.2, 1);
  expect(Number(swipe.body.y2)).toBeCloseTo(0.7, 1);
  await expectAdb(
    "-s", "emulator-5554", "shell", "input", "swipe",
    pixel(Number(swipe.body.x1), 1080), pixel(Number(swipe.body.y1), 2400),
    pixel(Number(swipe.body.x2), 1080), pixel(Number(swipe.body.y2), 2400),
    String(swipe.body.duration_ms),
  );

  // Rotate is last: it starts from portrait and writes the device's orientation for later reads.
  const beforeRotate = actions.length;
  await toolbar.getByRole("button", { name: "Rotate", exact: true }).click();
  const rotate = await actionAfter(actions, beforeRotate, (call) => call.type === "rotate" && call.status === 200);
  expect(rotate.body.value).toBe("landscape_left");
  await expect(toolbar.getByRole("button", { name: "Rotate", exact: true })).toBeEnabled();
  await expectAdb("-s", "emulator-5554", "shell", "settings", "put", "system", "accelerometer_rotation", "0");
  await expectAdb("-s", "emulator-5554", "shell", "settings", "put", "system", "user_rotation", "1");
});

// H22: tabs, rename across reload, float and dock, and close without a shutdown.
test("tabs rename, float and dock, and closing leaves the device booted", async ({ page }) => {
  test.setTimeout(60_000);
  resetDeviceState();
  await page.setViewportSize({ width: 1500, height: 900 });
  let panel = await openDevices(page);
  await panel.getByRole("list", { name: "Devices" }).getByRole("button", { name: /Pixel_8/ }).click();
  await expect(panel.getByRole("tab", { name: "Pixel_8", exact: true })).toHaveAttribute("aria-selected", "true");

  await panel.getByRole("button", { name: "Open another device" }).click();
  await page.getByRole("menuitem", { name: "Tablet, Shut down" }).click();
  await expect(panel.getByRole("tab", { name: "Tablet", exact: true })).toHaveAttribute("aria-selected", "true");
  await expect(panel.getByText("Start this device in its own tools to use the controls.")).toBeVisible();

  await panel.getByRole("button", { name: "Device tab menu" }).click();
  await page.getByRole("menuitem", { name: "Rename", exact: true }).click();
  const rename = panel.getByRole("textbox", { name: "Rename Tablet" });
  await rename.fill("Tablet CI");
  await rename.press("Enter");
  await expect(panel.getByRole("tab", { name: "Tablet CI", exact: true })).toBeVisible();

  await page.reload();
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible();
  panel = await openPanelTab(page, "Devices");
  await expect(panel.getByRole("tab", { name: "Tablet CI", exact: true })).toHaveAttribute("aria-selected", "true");
  await expect(panel.getByRole("tab", { name: "Pixel_8", exact: true })).toBeVisible();

  await panel.getByRole("tab", { name: "Pixel_8", exact: true }).click();
  await panel.getByRole("button", { name: "Device tab menu" }).click();
  await page.getByRole("menuitem", { name: "Float over chat", exact: true }).click();
  const float = page.getByRole("complementary", { name: "Floating device" });
  await expect(float).toBeVisible();
  await expect(float).toContainText("Pixel_8");
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible();

  await float.getByRole("button", { name: "Dock", exact: true }).click();
  await expect(float).toBeHidden();
  await expect(page.getByRole("complementary", { name: "Thread context" })).toBeVisible();
  await expect(panel.getByRole("tab", { name: "Devices", exact: true })).toHaveAttribute("aria-selected", "true");

  await panel.getByRole("button", { name: "Close Pixel_8 tab" }).click();
  await expect(panel.getByRole("tab", { name: "Pixel_8", exact: true })).toHaveCount(0);
  await expect(panel.getByRole("tab", { name: "Tablet CI", exact: true })).toBeVisible();
  const listed = await service.api<{ devices: { id: string; state: string }[] }>("GET", "/api/devices");
  expect(listed.devices.find((device) => device.id === PIXEL_ID)).toMatchObject({ state: "booted" });
  expect(calls().some((call) =>
    call.tool === "adb" && call.args.includes("emu") && call.args.includes("kill"))).toBe(false);
});

// H20: the platform read's own failure sentence, then the list comes back on Refresh.
test("a failed Android read is shown and the list returns when the tools answer again", async ({ page }) => {
  test.setTimeout(60_000);
  resetDeviceState();
  await page.setViewportSize({ width: 1500, height: 900 });
  const panel = await openDevices(page);
  const region = panel.getByRole("region", { name: "Devices" });
  await expect(panel.getByRole("list", { name: "Devices" })).toBeVisible();

  // The tab is already open: with no platform available its launcher entry is disabled, so the panel must stay put.
  writeFileSync(join(stateDir, "android_mode"), "fail");
  await panel.getByRole("button", { name: "Refresh devices" }).click();
  const failedNotes = region.locator("p.dev-note").filter({ hasText: "Couldn't read the devices. Try again." });
  await expect(failedNotes).toHaveCount(2);
  await expect(region.locator("p.dev-note").filter({ hasText: "Android" }))
    .toHaveText(/Couldn't read the devices\. Try again\./);
  await expect(region.getByText("No devices are listed.")).toBeVisible();
  await expect(region.getByRole("list", { name: "Devices" })).toHaveCount(0);

  writeFileSync(join(stateDir, "android_mode"), "flat");
  await panel.getByRole("button", { name: "Refresh devices" }).click();
  const list = panel.getByRole("list", { name: "Devices" });
  await expect(list.getByRole("listitem")).toHaveCount(2);
  await expect(list.getByRole("button", { name: /Pixel_8/ })).toContainText("Running");
  await expect(list.getByRole("button", { name: /Tablet/ })).toContainText("Shut down");
  await expect(failedNotes).toHaveCount(1);
  await expect(region.locator("p.dev-note").filter({ hasText: "Android" })).toHaveCount(0);
});
