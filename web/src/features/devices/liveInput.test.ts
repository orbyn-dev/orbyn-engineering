// @vitest-environment node
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ApiFailure } from "../../api/client";
import { setDevicesApi } from "./api";
import type { ActionResult, ActionType, Device, DeviceAction, DeviceDetail, DevicesApi } from "./contract";
import { canTypeText } from "./liveInput";
import { devicesLivePlannedApi, setDevicesPlannedApi } from "./planned";

const DEVICE: Device = { id: "android:Pixel_8_API_35", name: "Pixel 8", platform: "android", state: "booted", version: "15", foldable: false, orientation: "portrait" };
const ALL: ActionType[] = ["screenshot", "frame", "tap", "swipe", "type_text", "rotate"];

function install(options: { actions?: ActionType[]; act?: (action: DeviceAction, call: number) => Promise<ActionResult> } = {}) {
  const calls: DeviceAction[] = [];
  const api: DevicesApi = {
    list: async () => ({ devices: [DEVICE], platforms: [] }),
    detail: async (): Promise<DeviceDetail> => ({ ...DEVICE, actions: options.actions ?? ALL }),
    act: (_id, action) => {
      calls.push(action);
      return options.act ? options.act(action, calls.length) : Promise.resolve({ ok: true, device: DEVICE });
    },
    tools: async () => ({ tools: [], checked_at: "2026-11-08T10:00:00Z" }),
    installAgentDevice: async () => ({ state: "done" as const }),
    start: async () => { throw new Error("not used"); },
    restart: async () => { throw new Error("not used"); },
  };
  setDevicesApi(api);
  return calls;
}

beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => {
  setDevicesApi(null);
  setDevicesPlannedApi(null);
  vi.useRealTimers();
});

it("sends a tap as fractions and answers true", async () => {
  const calls = install();
  await expect(devicesLivePlannedApi().pointer(DEVICE.id, { type: "tap", x: 0.25, y: 1.4 })).resolves.toBe(true);
  expect(calls).toEqual([{ type: "tap", x: 0.25, y: 1 }]);
});

it("sends a swipe with the duration clamped to 50 to 2000 ms", async () => {
  const calls = install();
  const live = devicesLivePlannedApi();
  await live.pointer(DEVICE.id, { type: "swipe", from: { x: 0.1, y: 0.8 }, to: { x: 0.1, y: 0.2 }, durationMs: 10 });
  await live.pointer(DEVICE.id, { type: "swipe", from: { x: 0, y: 0 }, to: { x: 1, y: 1 }, durationMs: 9000.4 });
  expect(calls).toEqual([
    { type: "swipe", x1: 0.1, y1: 0.8, x2: 0.1, y2: 0.2, duration_ms: 50 },
    { type: "swipe", x1: 0, y1: 0, x2: 1, y2: 1, duration_ms: 2000 },
  ]);
});

it("turns a scroll into a vertical swipe, content down means finger up", async () => {
  const calls = install();
  await devicesLivePlannedApi().pointer(DEVICE.id, { type: "scroll", x: 0.5, y: 0.5, deltaY: 1 });
  expect(calls).toEqual([{ type: "swipe", x1: 0.5, y1: 0.5, x2: 0.5, y2: 0.2, duration_ms: 300 }]);
});

it("answers null and sends nothing when the detail lists neither action (iOS)", async () => {
  const calls = install({ actions: ["screenshot", "frame", "rotate"] });
  const live = devicesLivePlannedApi();
  await expect(live.pointer(DEVICE.id, { type: "tap", x: 0.5, y: 0.5 })).resolves.toBeNull();
  await expect(live.typeText(DEVICE.id, "hello")).resolves.toBeNull();
  expect(calls).toEqual([]);
});

it("types in 200-character pieces, in order, with Return kept", async () => {
  const calls = install();
  const text = `${"a".repeat(200)}${"b".repeat(5)}\n`;
  await expect(devicesLivePlannedApi().typeText(DEVICE.id, text)).resolves.toBe(true);
  expect(calls).toEqual([
    { type: "type_text", text: "a".repeat(200) },
    { type: "type_text", text: "bbbbb\n" },
  ]);
});

it("refuses text the service would refuse, before any request", async () => {
  const calls = install();
  await expect(devicesLivePlannedApi().typeText(DEVICE.id, "rm -rf; $(x)")).rejects.toMatchObject({ code: "invalid_action" });
  expect(calls).toEqual([]);
  expect(canTypeText("user@example.com a+b=c/d:e_f-g,h.\n")).toBe(true);
  expect(canTypeText("100%")).toBe(false);
  expect(canTypeText("é")).toBe(false);
});

it("retries device_busy and then succeeds", async () => {
  const calls = install({
    act: (_action, call) => call < 3 ? Promise.reject(new ApiFailure("device_busy", "busy", 409)) : Promise.resolve({ ok: true, device: DEVICE }),
  });
  const pending = devicesLivePlannedApi().pointer(DEVICE.id, { type: "tap", x: 0.5, y: 0.5 });
  await vi.advanceTimersByTimeAsync(1000);
  await expect(pending).resolves.toBe(true);
  expect(calls).toHaveLength(3);
});

it("gives up on a device that stays busy and passes other failures through", async () => {
  install({ act: () => Promise.reject(new ApiFailure("device_busy", "busy", 409)) });
  const busy = devicesLivePlannedApi().pointer(DEVICE.id, { type: "tap", x: 0.5, y: 0.5 });
  const seen = expect(busy).rejects.toMatchObject({ code: "device_busy" });
  await vi.advanceTimersByTimeAsync(3000);
  await seen;

  install({ act: () => Promise.reject(new ApiFailure("tool_failed", "no", 502)) });
  await expect(devicesLivePlannedApi().typeText(DEVICE.id, "x")).rejects.toMatchObject({ code: "tool_failed" });
});
