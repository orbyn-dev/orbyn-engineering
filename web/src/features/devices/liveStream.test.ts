import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ApiFailure } from "../../api/client";
import { PIXEL_PNG } from "../../../mock/devices";
import { setDevicesApi } from "./api";
import type { ActionResult, ActionType, Device, DeviceAction, DeviceDetail, DeviceList, DevicesApi } from "./contract";
import { whenLiveIdle } from "./liveStream";
import { devicesLivePlannedApi, setDevicesPlannedApi } from "./planned";

const DEVICE: Device = {
  id: "android:Pixel_8_API_35",
  name: "Pixel 8",
  platform: "android",
  state: "booted",
  version: "15",
  foldable: false,
  orientation: "portrait",
};

const answer = (): ActionResult => ({ ok: true, device: DEVICE, image: PIXEL_PNG });

function install(options: {
  actions?: ActionType[];
  act?: (action: DeviceAction) => Promise<ActionResult>;
  detail?: () => Promise<DeviceDetail>;
} = {}) {
  const calls: DeviceAction[] = [];
  const api: DevicesApi = {
    list: async (): Promise<DeviceList> => ({ devices: [DEVICE], platforms: [] }),
    detail: async (): Promise<DeviceDetail> => options.detail
      ? options.detail()
      : ({ ...DEVICE, actions: options.actions ?? ["screenshot", "frame", "power_off"] }),
    act: (id, action) => {
      calls.push(action);
      if (id !== DEVICE.id) return Promise.reject(new Error("wrong device"));
      return options.act ? options.act(action) : Promise.resolve(answer());
    },
    tools: async () => ({ tools: [], checked_at: "2026-11-08T10:00:00Z" }),
    installAgentDevice: async () => ({ state: "done" as const }),
    start: async () => { throw new Error("not used"); },
    restart: async () => { throw new Error("not used"); },
  };
  setDevicesApi(api);
  return { api, calls };
}

beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => {
  setDevicesApi(null);
  setDevicesPlannedApi(null);
  vi.restoreAllMocks();
  vi.useRealTimers();
});

it("answers null when the detail does not list frame, and production input stays Planned", async () => {
  const { calls } = install({ actions: ["screenshot", "power_off"] });
  const frame = vi.fn();
  const stream = devicesLivePlannedApi();

  await expect(stream.stream(DEVICE.id, frame)).resolves.toBeNull();
  expect(frame).not.toHaveBeenCalled();
  expect(calls).toEqual([]);

  expect(await stream.pointer(DEVICE.id, { type: "tap", x: 0.5, y: 0.5 })).toBeNull();
  expect(await stream.typeText(DEVICE.id, "user@example.com")).toBeNull();
  expect(await stream.agentState(DEVICE.id)).toBeNull();
  expect(await stream.agentState(DEVICE.id, "take_over")).toBeNull();
  expect(calls).toEqual([]);
});

it("polls one frame at a time, draws each answer, and waits 400 ms before the next poll", async () => {
  let release!: (value: ActionResult) => void;
  let total = 0;
  install({
    act: () => new Promise<ActionResult>((resolve) => {
      total += 1;
      release = resolve;
    }),
  });
  const controller = new AbortController();
  const frame = vi.fn();

  await expect(devicesLivePlannedApi().stream(DEVICE.id, frame, controller.signal)).resolves.toBe(true);
  await vi.advanceTimersByTimeAsync(0);
  expect(total).toBe(1);

  // Nothing else starts while the one request is in flight.
  await vi.advanceTimersByTimeAsync(10_000);
  expect(total).toBe(1);
  expect(frame).not.toHaveBeenCalled();

  release(answer());
  await vi.advanceTimersByTimeAsync(0);
  expect(frame).toHaveBeenCalledTimes(1);
  expect(frame).toHaveBeenCalledWith({ image: PIXEL_PNG });

  await vi.advanceTimersByTimeAsync(399);
  expect(total).toBe(1);
  await vi.advanceTimersByTimeAsync(1);
  expect(total).toBe(2);

  controller.abort();
  release(answer());
  await vi.advanceTimersByTimeAsync(0);
  expect(frame).toHaveBeenCalledTimes(1);
});

it("waits one second on device_busy and retries without counting it as a failure", async () => {
  let total = 0;
  install({
    act: async () => {
      total += 1;
      if (total === 1) throw new ApiFailure("device_busy", "Another action is running on this device.", 409);
      return answer();
    },
  });
  const frame = vi.fn();
  const stopped = vi.fn();
  const controller = new AbortController();

  await devicesLivePlannedApi().stream(DEVICE.id, frame, controller.signal, { onStopped: stopped });
  await vi.advanceTimersByTimeAsync(0);
  expect(total).toBe(1);

  await vi.advanceTimersByTimeAsync(999);
  expect(total).toBe(1);
  await vi.advanceTimersByTimeAsync(1);
  await vi.advanceTimersByTimeAsync(0);
  expect(total).toBe(2);
  expect(frame).toHaveBeenCalledTimes(1);
  expect(stopped).not.toHaveBeenCalled();

  controller.abort();
});

it("gives up after five failures in a row and stops polling", async () => {
  let total = 0;
  install({
    act: async () => {
      total += 1;
      throw new ApiFailure("tool_failed", "The device tool could not do that. Try again.", 502);
    },
  });
  const stopped = vi.fn();
  const controller = new AbortController();

  await devicesLivePlannedApi().stream(DEVICE.id, () => {}, controller.signal, { onStopped: stopped });
  await vi.advanceTimersByTimeAsync(0);
  expect(total).toBe(1);

  await vi.advanceTimersByTimeAsync(1000);
  expect(total).toBe(2);
  await vi.advanceTimersByTimeAsync(2000);
  expect(total).toBe(3);
  await vi.advanceTimersByTimeAsync(4000);
  expect(total).toBe(4);
  await vi.advanceTimersByTimeAsync(8000);
  await vi.advanceTimersByTimeAsync(0);
  expect(total).toBe(5);
  expect(stopped).toHaveBeenCalledTimes(1);

  await vi.advanceTimersByTimeAsync(60_000);
  expect(total).toBe(5);
  expect(vi.getTimerCount()).toBe(0);

  controller.abort();
});

it("does no frame work while the document is hidden and resumes on visibilitychange", async () => {
  let hidden = true;
  vi.spyOn(document, "hidden", "get").mockImplementation(() => hidden);
  const { calls } = install();
  const frame = vi.fn();
  const controller = new AbortController();

  await devicesLivePlannedApi().stream(DEVICE.id, frame, controller.signal);
  await vi.advanceTimersByTimeAsync(5000);
  expect(calls).toEqual([]);

  hidden = false;
  document.dispatchEvent(new Event("visibilitychange"));
  await vi.advanceTimersByTimeAsync(0);
  expect(calls).toHaveLength(1);
  expect(frame).toHaveBeenCalledTimes(1);

  controller.abort();
});

it("suspends writer checks while hidden and rechecks the writer before resuming frames", async () => {
  let hidden = true;
  vi.spyOn(document, "hidden", "get").mockImplementation(() => hidden);
  const { calls } = install();
  const paused = vi.fn(() => true);
  const controller = new AbortController();
  try {
    await devicesLivePlannedApi().stream(DEVICE.id, vi.fn(), controller.signal, { paused });
    await vi.advanceTimersByTimeAsync(5000);
    expect(paused).not.toHaveBeenCalled();
    expect(vi.getTimerCount()).toBe(0);

    hidden = false;
    document.dispatchEvent(new Event("visibilitychange"));
    await vi.advanceTimersByTimeAsync(200);
    expect(paused).toHaveBeenCalled();
    expect(calls).toEqual([]);
    paused.mockReturnValue(false);
    await vi.advanceTimersByTimeAsync(100);
    expect(calls).toEqual([{ type: "frame" }]);
  } finally {
    controller.abort();
  }
});

it("does not start a frame when a write began while waiting for visibility", async () => {
  let hidden = true;
  vi.spyOn(document, "hidden", "get").mockImplementation(() => hidden);
  const { calls } = install();
  let writing = false;
  const controller = new AbortController();
  try {
    await devicesLivePlannedApi().stream(DEVICE.id, vi.fn(), controller.signal, { paused: () => writing });
    writing = true;
    hidden = false;
    document.dispatchEvent(new Event("visibilitychange"));
    await vi.advanceTimersByTimeAsync(0);
    expect(calls).toEqual([]);
    writing = false;
    await vi.advanceTimersByTimeAsync(100);
    expect(calls).toEqual([{ type: "frame" }]);
  } finally {
    controller.abort();
  }
});

it("drops a frame that arrives after abort", async () => {
  let release!: (value: ActionResult) => void;
  let total = 0;
  install({
    act: () => new Promise<ActionResult>((resolve) => {
      total += 1;
      release = resolve;
    }),
  });
  const frame = vi.fn();
  const controller = new AbortController();

  await devicesLivePlannedApi().stream(DEVICE.id, frame, controller.signal);
  await vi.advanceTimersByTimeAsync(0);
  expect(total).toBe(1);

  controller.abort();
  release(answer());
  await vi.advanceTimersByTimeAsync(1000);
  expect(frame).not.toHaveBeenCalled();
  expect(vi.getTimerCount()).toBe(0);
});

it("answers false when the capability read fails, and null when it is aborted", async () => {
  const { calls } = install({ detail: () => Promise.reject(new ApiFailure("tool_failed", "The device tool could not do that. Try again.", 502)) });
  const frame = vi.fn();

  await expect(devicesLivePlannedApi().stream(DEVICE.id, frame)).resolves.toBe(false);

  const controller = new AbortController();
  let fail!: (error: unknown) => void;
  install({ detail: () => new Promise<DeviceDetail>((_resolve, reject) => { fail = reject; }) });
  const pending = devicesLivePlannedApi().stream(DEVICE.id, frame, controller.signal);
  controller.abort();
  fail(new DOMException("aborted", "AbortError"));
  await expect(pending).resolves.toBeNull();

  expect(frame).not.toHaveBeenCalled();
  expect(calls).toEqual([]);
});

it("whenLiveIdle waits for the frame request in flight and resolves at once without one", async () => {
  let release!: (value: ActionResult) => void;
  install({ act: () => new Promise<ActionResult>((resolve) => { release = resolve; }) });
  const controller = new AbortController();

  await expect(whenLiveIdle(DEVICE.id)).resolves.toBeUndefined();

  await devicesLivePlannedApi().stream(DEVICE.id, () => {}, controller.signal);
  await vi.advanceTimersByTimeAsync(0);

  let idle = false;
  void whenLiveIdle(DEVICE.id).then(() => { idle = true; });
  await vi.advanceTimersByTimeAsync(1000);
  expect(idle).toBe(false);

  release(answer());
  await vi.advanceTimersByTimeAsync(0);
  expect(idle).toBe(true);

  controller.abort();
});
