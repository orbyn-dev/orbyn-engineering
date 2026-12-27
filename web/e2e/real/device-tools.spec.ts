import { expect, test, type Locator, type Page, type Response } from "@playwright/test";
import { chmodSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import type { DeviceToolsState } from "../../src/generated/DeviceToolsState";
import { desktopPerson } from "./desktop-person";
import { openPanelTab, startProject, type Service } from "./service";

/**
 * H26 (#2123): the Device tools drawer against a real orbynd, with the shared fake adb/emulator/xcrun fixture on the
 * service PATH. On the Android Pixel_8 this run opens the drawer and checks it draws the controls the service lists,
 * then presses one control at a time — appearance, text size, a preset location and a permission — and asserts each
 * exact PUT body, its 200 answer, the x-orbyn-person header, and the matching adb argv and state file the fixture kept.
 *
 * The Accessibility tab (show elements) reads `GET /elements` only when Read screen is pressed, from the fixture's default dump.
 *
 * Not covered: iOS (the fixture never lists a simulator here), push (`POST /api/devices/{id}/push` is iOS-only), a
 * real adb or emulator (the fixture is a stand-in that records argv and writes the state files; no device is touched),
 * free-coordinate locations, the Deny/revoke permission direction, and controls the service did not list.
 */

const FIXTURE = resolve(import.meta.dirname, "../../../crates/orbynd/tests/fixtures/devices-fake-tool.js");
const PIXEL_ID = "android:Pixel_8";
const SERIAL = "emulator-5554";
const APP = "com.example.app";
const TOOLS_PATH = `/api/devices/${PIXEL_ID}/tools`;
const ACTIONS_PATH = `/api/devices/${PIXEL_ID}/actions`;
const ELEMENTS_PATH = `/api/devices/${PIXEL_ID}/elements`;
const ANDROID_CONTROLS = ["appearance", "increase_contrast", "reduce_motion", "text_size", "location", "permissions"];
const PLACES = ["Cupertino", "San Francisco", "London", "Tokyo", "Sydney"];
const ANDROID_PERMISSIONS = [
  ["Camera", "camera"],
  ["Microphone", "microphone"],
  ["Location", "location"],
  ["Contacts", "contacts"],
  ["Calendar", "calendar"],
  ["Photos", "photos"],
  ["Notifications", "notifications"],
] as const;
const ANDROID_PERMISSION_IDS = ANDROID_PERMISSIONS.map(([, id]) => id);

let service: Service;
let personKey = "";
let bin = "";
let stateDir = "";
let threadId = "";

/** The URL path with the device id's `:` decoded, so a route string reads the same in the log and the test. */
const pathOf = (url: string): string => decodeURIComponent(new URL(url).pathname);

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

/** The service reads the device on every open, so each test starts from flat, booted and known settings and one app. */
function resetDeviceState(): void {
  writeFileSync(join(stateDir, "android_mode"), "flat");
  writeFileSync(join(stateDir, "booted"), "1");
  writeFileSync(join(stateDir, "orientation"), "0");
  writeFileSync(join(stateDir, "uimode_night"), "no");
  writeFileSync(join(stateDir, "font_scale"), "1.0");
  writeFileSync(join(stateDir, "high_contrast"), "0");
  writeFileSync(join(stateDir, "animator_scale"), "1.0");
  writeFileSync(join(stateDir, "android_apps"), `package:${APP}\n`);
  writeFileSync(join(stateDir, "calls.ndjson"), "");
}

/** True when the fixture ran `adb` with exactly these arguments, such as `-s emulator-5554 shell cmd uimode night yes`. */
function adbRan(...args: string[]): boolean {
  return adbCount(...args) > 0;
}

/** How many times the fixture ran `adb` with exactly these arguments. */
function adbCount(...args: string[]): number {
  return calls().filter((call) =>
    call.tool === "adb" &&
    call.args.length === args.length &&
    call.args.every((part, index) => part === args[index]),
  ).length;
}

async function expectAdb(...args: string[]): Promise<void> {
  await expect.poll(() => adbRan(...args), { timeout: 10_000 }).toBe(true);
}

interface ToolWrite {
  path: string;
  body: unknown;
  status: number;
  person: string | undefined;
  response: Response;
}

/** Every PUT the page made to the Pixel_8 tools route, with the body it sent and the answer it got. */
function watchWrites(page: Page): ToolWrite[] {
  const writes: ToolWrite[] = [];
  page.on("response", (response) => {
    const request = response.request();
    const path = pathOf(response.url());
    if (request.method() !== "PUT" || path !== TOOLS_PATH) return;
    let body: unknown;
    try {
      body = request.postDataJSON();
    } catch {
      return;
    }
    void request.allHeaders().then((headers) => {
      writes.push({ path, body, status: response.status(), person: headers["x-orbyn-person"], response });
    }).catch(() => undefined);
  });
  return writes;
}

/** Resolves on the next answer to the live screen's `frame` poll. */
async function nextFrame(page: Page): Promise<void> {
  await page.waitForResponse((response) => {
    const request = response.request();
    if (request.method() !== "POST" || pathOf(response.url()) !== ACTIONS_PATH) return false;
    try {
      return (request.postDataJSON() as { type?: unknown }).type === "frame";
    } catch {
      return false;
    }
  }, { timeout: 15_000 });
}

/**
 * One control press, asserted end to end. The live screen polls `frame`, which holds the service's one-writer slot;
 * its client waits 400 ms after a frame answer before polling again, so starting the press just after an answer keeps
 * the frame out of the write's way. The drawer's own write does not pause the stream.
 */
async function changeOnce(
  page: Page,
  writes: ToolWrite[],
  trigger: () => Promise<void>,
  expected: unknown,
): Promise<ToolWrite> {
  await nextFrame(page);
  const before = writes.length;
  await trigger();
  await expect.poll(() => writes.length, { timeout: 15_000 }).toBe(before + 1);
  const write = writes[before]!;
  expect(write.path).toBe(TOOLS_PATH);
  expect(write.body).toEqual(expected);
  expect(write.status).toBe(200);
  expect(write.person).toBe(personKey);
  expect(writes).toHaveLength(before + 1);
  return write;
}

async function openPixel(page: Page): Promise<Locator> {
  await page.goto(`${service.page}#/threads/${threadId}`);
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible();
  const panel = await openPanelTab(page, "Devices");
  await panel.getByRole("list", { name: "Devices" }).getByRole("button", { name: /Pixel_8/ }).click();
  await expect(panel.getByRole("tab", { name: "Pixel_8", exact: true })).toHaveAttribute("aria-selected", "true");
  return panel;
}

async function openDrawer(page: Page, panel: Locator): Promise<Locator> {
  const answered = page.waitForResponse((response) =>
    response.request().method() === "GET" && pathOf(response.url()) === TOOLS_PATH);
  await panel.getByRole("button", { name: "Device tools", exact: true }).click();
  expect((await answered).status()).toBe(200);
  const drawer = panel.getByRole("region", { name: "Device tools" });
  await expect(drawer).toBeVisible();
  return drawer;
}

test.beforeAll(async () => {
  bin = mkdtempSync(join(tmpdir(), "orbyn-device-tools-bin-"));
  stateDir = mkdtempSync(join(tmpdir(), "orbyn-device-tools-state-"));
  for (const tool of ["adb", "emulator", "xcrun"]) writeTool(tool);
  // iOS has no stand-in simulator here, so the service reads the platform as unavailable instead of listing one.
  writeFileSync(join(stateDir, "ios_mode"), "fail");
  resetDeviceState();

  const started = await startProject({ path: [bin], fakeEngines: true, parentStdin: true });
  service = started.service;
  personKey = service.personKey ?? "";
  if (!personKey) throw new Error("The desktop fixture did not receive a person key.");
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: started.projectId,
    engine: started.engines[0]?.id,
    model: null,
    title: "Device tools",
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

test.beforeEach(async ({ page }) => {
  test.setTimeout(60_000);
  resetDeviceState();
  await page.setViewportSize({ width: 1500, height: 900 });
  await desktopPerson(page, personKey);
});

// H26: the read, the service's controls, and the values it read back from the stand-in device.
test("opening the drawer reads the Android tools state and draws the controls it lists", async ({ page }) => {
  const panel = await openPixel(page);
  const drawer = await openDrawer(page, panel);
  await expect(panel.getByRole("button", { name: "Device tools", exact: true })).toHaveText("Device tools");

  const state = await service.api<DeviceToolsState>("GET", TOOLS_PATH);
  expect(state.controls).toEqual(ANDROID_CONTROLS);
  expect(state.appearance).toEqual({ mode: "light", increase_contrast: false, reduce_motion: false });
  expect(state.text).toEqual({ step: 3, name: "Default", bold: null });
  expect(state.location).toEqual({ place: null, latitude: null, longitude: null, places: PLACES });
  expect(state.permissions.map((row) => row.id)).toEqual(ANDROID_PERMISSION_IDS);
  // Android rows read their grant from the fixture's default `dumpsys package` text (#2557): camera and notifications are
  // granted, contacts is revoked, and a permission the dump does not list as a runtime permission stays Unknown (null).
  expect(state.permissions.every((row) => row.app === APP && row.asked_once === null)).toBe(true);
  expect(Object.fromEntries(state.permissions.map((row) => [row.id, row.decision]))).toEqual({
    camera: "grant",
    microphone: null,
    location: null,
    contacts: "revoke",
    calendar: null,
    photos: null,
    notifications: "grant",
  });

  await expect(drawer.getByRole("tab", { name: "Appearance", exact: true })).toHaveAttribute("aria-selected", "true");
  await expect(drawer.getByRole("group", { name: "Appearance", exact: true })).toBeVisible();
  await expect(drawer.getByRole("button", { name: "Light", exact: true })).toHaveAttribute("aria-pressed", "true");
  await expect(drawer.getByRole("switch", { name: "Increase contrast", exact: true })).toHaveAttribute("aria-checked", "false");
  await expect(drawer.getByRole("switch", { name: "Reduce motion", exact: true })).toHaveAttribute("aria-checked", "false");
  await expect(drawer.getByRole("switch", { name: "Bold text", exact: true })).toHaveCount(0);

  await drawer.getByRole("tab", { name: "Text", exact: true }).click();
  await expect(drawer.getByRole("group", { name: "Text size", exact: true })).toBeVisible();
  await expect(drawer.getByText("Default · step 3 of 12", { exact: true })).toBeVisible();
  await expect(drawer.getByRole("switch", { name: "Bold text", exact: true })).toHaveCount(0);

  await drawer.getByRole("tab", { name: "Location", exact: true }).click();
  const place = drawer.getByRole("button", { name: "Place", exact: true });
  await expect(place).toHaveText("None");
  await place.click();
  const choices = page.getByRole("listbox", { name: "Place" });
  await expect(choices.getByRole("option")).toHaveText(["None", ...PLACES]);
  await page.keyboard.press("Escape");
  await expect(choices).toBeHidden();
  await expect(drawer.getByRole("textbox", { name: "Latitude", exact: true })).toHaveValue("");
  await expect(drawer.getByRole("textbox", { name: "Longitude", exact: true })).toHaveValue("");
  await expect(drawer.getByRole("button", { name: "Set", exact: true })).toBeDisabled();

  await drawer.getByRole("tab", { name: "Permissions", exact: true }).click();
  await expect(drawer.getByText("Orbyn can’t read these back from the device.", { exact: true })).toBeVisible();
  for (const [name] of ANDROID_PERMISSIONS) {
    const row = drawer.getByRole("group", { name, exact: true });
    await expect(row).toHaveCount(1);
    await expect(row).toContainText(`${APP} · Unknown`);
  }

  await drawer.getByRole("tab", { name: "Push", exact: true }).click();
  await expect(drawer.getByText("Not available on Android", { exact: true })).toBeVisible();
  await expect(drawer.getByRole("button", { name: "Send", exact: true })).toBeDisabled();
});

// H26: one appearance press is one typed change, and the drawer draws the mode the service read back.
test("appearance sends one typed change and draws the mode read back", async ({ page }) => {
  const panel = await openPixel(page);
  const drawer = await openDrawer(page, panel);
  const writes = watchWrites(page);
  const appearance = drawer.getByRole("group", { name: "Appearance", exact: true });
  await expect(drawer.getByRole("button", { name: "Light", exact: true })).toHaveAttribute("aria-pressed", "true");

  const write = await changeOnce(page, writes, () =>
    appearance.getByRole("button", { name: "Dark", exact: true }).click(), {
    type: "appearance",
    mode: "dark",
  });

  const readBack = (await write.response.json()) as DeviceToolsState;
  expect(readBack.appearance.mode).toBe("dark");
  await expect(drawer.getByRole("button", { name: "Dark", exact: true })).toHaveAttribute("aria-pressed", "true");
  await expect(drawer.getByRole("button", { name: "Light", exact: true })).toHaveAttribute("aria-pressed", "false");
  await expect(drawer.locator(".dt-row").filter({ hasText: "Appearance" }).locator(".dt-value")).toHaveText("Dark");
  await expectAdb("-s", SERIAL, "shell", "cmd", "uimode", "night", "yes");
  expect(adbCount("-s", SERIAL, "shell", "cmd", "uimode", "night", "yes")).toBe(1);
  expect(readFileSync(join(stateDir, "uimode_night"), "utf8")).toBe("yes");
});

// H26: one text-size press sends the step, the fixture's font_scale is the table's value, and the drawer names the step.
test("text size sends the table's step and draws its name", async ({ page }) => {
  const panel = await openPixel(page);
  const drawer = await openDrawer(page, panel);
  const writes = watchWrites(page);
  await drawer.getByRole("tab", { name: "Text", exact: true }).click();
  const text = drawer.getByRole("group", { name: "Text size", exact: true });
  await expect(text).toBeVisible();
  await expect(drawer.getByText("Default · step 3 of 12", { exact: true })).toBeVisible();

  const write = await changeOnce(page, writes, () =>
    text.getByRole("button", { name: "Larger", exact: true }).click(), {
    type: "text_size",
    step: 4,
  });

  const readBack = (await write.response.json()) as DeviceToolsState;
  expect(readBack.text).toMatchObject({ step: 4, name: "Large" });
  await expect(drawer.getByText("Large · step 4 of 12", { exact: true })).toBeVisible();
  await expectAdb("-s", SERIAL, "shell", "settings", "put", "system", "font_scale", "1.1");
  expect(adbCount("-s", SERIAL, "shell", "settings", "put", "system", "font_scale", "1.1")).toBe(1);
  expect(readFileSync(join(stateDir, "font_scale"), "utf8")).toBe("1.1");
});

// H26: a preset is one typed change; the emulator console takes longitude before latitude.
test("a preset location sends geo fix with longitude before latitude", async ({ page }) => {
  const panel = await openPixel(page);
  const drawer = await openDrawer(page, panel);
  const writes = watchWrites(page);
  await drawer.getByRole("tab", { name: "Location", exact: true }).click();
  const place = drawer.getByRole("button", { name: "Place", exact: true });
  await expect(place).toHaveText("None");

  const write = await changeOnce(page, writes, async () => {
    await place.click();
    await page.getByRole("option", { name: "London", exact: true }).click();
  }, {
    type: "location",
    place: "London",
  });

  const readBack = (await write.response.json()) as DeviceToolsState;
  expect(readBack.location).toMatchObject({ place: "London", latitude: null, longitude: null });
  await expect(place).toHaveText("London");
  // The service cannot read a location back, so it remembers the preset it set while coordinates stay empty.
  await expect(drawer.getByText("Unknown", { exact: true })).toBeVisible();
  await expectAdb("-s", SERIAL, "emu", "geo", "fix", "-0.1278", "51.5074");
  expect(adbCount("-s", SERIAL, "emu", "geo", "fix", "-0.1278", "51.5074")).toBe(1);
});

// H26: the permission row's app comes from android_apps, and its fixed id maps to Android's permission constant.
test("a permission press grants an installed app the service's permission constant", async ({ page }) => {
  const panel = await openPixel(page);
  const drawer = await openDrawer(page, panel);
  const writes = watchWrites(page);
  await drawer.getByRole("tab", { name: "Permissions", exact: true }).click();
  const camera = drawer.getByRole("group", { name: "Camera", exact: true });
  await expect(camera).toContainText(`${APP} · Unknown`);

  const write = await changeOnce(page, writes, () =>
    camera.getByRole("button", { name: "Allow", exact: true }).click(), {
    type: "permission",
    app: APP,
    id: "camera",
    decision: "grant",
  });

  const readBack = (await write.response.json()) as DeviceToolsState;
  expect(readBack.permissions.find((row) => row.app === APP && row.id === "camera"))
    .toMatchObject({ asked_once: null, decision: "grant" });
  await expect(camera.getByRole("button", { name: "Allow", exact: true })).toHaveAttribute("aria-pressed", "true");
  await expect(drawer.getByRole("alert")).toHaveCount(0);
  await expectAdb("-s", SERIAL, "shell", "pm", "list", "packages", "-3");
  await expectAdb("-s", SERIAL, "shell", "pm", "grant", APP, "android.permission.CAMERA");
  expect(adbCount("-s", SERIAL, "shell", "pm", "grant", APP, "android.permission.CAMERA")).toBe(1);
});

// H26 show elements: nothing reads until Read screen is pressed; one press is one Local GET, drawn from the stand-in adb's dump.
test("the Accessibility tab reads the element list only when Read screen is pressed", async ({ page }) => {
  const panel = await openPixel(page);
  const drawer = await openDrawer(page, panel);
  const asked: string[] = [];
  page.on("request", (request) => {
    if (request.method() === "GET" && pathOf(request.url()) === ELEMENTS_PATH) asked.push(request.url());
  });
  await drawer.getByRole("tab", { name: "Accessibility", exact: true }).click();
  await expect(drawer.getByText("Elements on screen", { exact: true })).toBeVisible();
  await expect(drawer.getByText("Not read yet", { exact: true })).toBeVisible();
  await expect(drawer.getByRole("switch", { name: "Show elements" })).toHaveCount(0);
  expect(asked).toHaveLength(0);
  expect(adbCount("-s", SERIAL, "exec-out", "uiautomator", "dump", "/dev/tty")).toBe(0);

  const answered = page.waitForResponse((response) =>
    response.request().method() === "GET" && pathOf(response.url()) === ELEMENTS_PATH);
  await drawer.getByRole("button", { name: "Read screen", exact: true }).click();
  const response = await answered;
  expect(response.status()).toBe(200);
  expect(await response.json()).toEqual({
    elements: [
      { label: "Sign in", role: "Button", bounds: { left: 100, top: 200, right: 500, bottom: 320 } },
      { label: "Open menu", role: "ImageButton", bounds: { left: 10, top: 20, right: 110, bottom: 120 } },
    ],
    truncated: false,
  });
  await expect(drawer.getByText("2 elements on the screen now", { exact: true })).toBeVisible();
  const rows = drawer.getByRole("listitem");
  await expect(rows).toHaveCount(2);
  await expect(rows.nth(0)).toHaveText("Sign inButton · 400 × 120 · at 100, 200");
  await expect(rows.nth(1)).toHaveText("Open menuImageButton · 100 × 100 · at 10, 20");
  expect(asked).toHaveLength(1);
  await expectAdb("-s", SERIAL, "exec-out", "uiautomator", "dump", "/dev/tty");
  expect(adbCount("-s", SERIAL, "exec-out", "uiautomator", "dump", "/dev/tty")).toBe(1);
});
