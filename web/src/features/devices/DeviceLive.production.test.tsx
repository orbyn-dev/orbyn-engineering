import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ApiFailure } from "../../api/client";
import { PIXEL_PNG } from "../../../mock/devices";
import { DeviceView } from "./DeviceView";
import { setDevicesApi } from "./api";
import type { ActionResult, ActionType, Device, DeviceAction, DeviceDetail, DeviceList, DevicesApi } from "./contract";
import { setDevicesPlannedApi } from "./planned";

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
    act: async (id, action) => {
      if (id !== DEVICE.id) throw new Error("wrong device");
      calls.push(action);
      return options.act ? options.act(action) : answer();
    },
    tools: async () => ({ tools: [], checked_at: "2026-11-08T10:00:00Z" }),
    installAgentDevice: async () => ({ state: "done" as const }),
    start: async () => { throw new Error("not used"); },
    restart: async () => { throw new Error("not used"); },
  };
  setDevicesApi(api);
  return { api, calls };
}

function renderView() {
  return render(<DeviceView device={DEVICE} onChanged={() => {}} onGone={() => {}} onRestart={() => {}} />);
}

const flush = async (ms = 0) => {
  // The stream chains several awaits (detail, visibility, act); a few zero-timer turns flush them all inside act.
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
    for (let turn = 0; turn < 3; turn += 1) await vi.advanceTimersByTimeAsync(0);
    await Promise.resolve();
  });
};

beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => {
  setDevicesApi(null);
  setDevicesPlannedApi(null);
  vi.restoreAllMocks();
  vi.useRealTimers();
});

it("draws polled frames, drops the Live screen and Type text Planned pills and keeps the toolbar", async () => {
  install();
  renderView();
  await flush();

  const image = screen.getByRole("img", { name: "Live screen of Pixel 8" });
  expect(image).toBeVisible();
  expect(image).toHaveAttribute("src", `data:image/png;base64,${PIXEL_PNG}`);
  expect(screen.queryByText("Live screen · Planned")).toBeNull();
  expect(screen.getByText("Record · Planned")).toBeVisible();
  expect(screen.queryByText("Type text · Planned")).toBeNull();
  expect(screen.getByRole("button", { name: "Type text" })).toBeVisible();

  const toolbar = screen.getByRole("toolbar", { name: "Device controls" });
  expect(within(toolbar).getByRole("button", { name: "Screenshot" })).toBeEnabled();
});

it("says Starting while the first frame is still on its way", async () => {
  let release!: (value: ActionResult) => void;
  install({ act: () => new Promise<ActionResult>((resolve) => { release = resolve; }) });
  renderView();
  await flush();

  expect(screen.getByText("Starting the live screen…")).toBeVisible();
  expect(screen.queryByRole("img", { name: /Live screen of/ })).toBeNull();

  release(answer());
  await flush();
  expect(screen.getByRole("img", { name: "Live screen of Pixel 8" })).toBeVisible();
});

it("shows the stopped note after five failures, keeps Screenshot, and Try again restarts the stream", async () => {
  let failing = true;
  let frames = 0;
  install({
    act: async (action) => {
      if (action.type === "frame") frames += 1;
      if (failing) throw new ApiFailure("tool_failed", "The device tool could not do that. Try again.", 502);
      return answer();
    },
  });
  renderView();
  await flush();
  await flush(15_000);

  expect(screen.getByText("The live screen stopped. Try again.")).toBeVisible();
  expect(screen.queryByRole("img", { name: /Live screen of/ })).toBeNull();
  expect(frames).toBe(5);

  const toolbar = screen.getByRole("toolbar", { name: "Device controls" });
  expect(within(toolbar).getByRole("button", { name: "Screenshot" })).toBeEnabled();

  failing = false;
  fireEvent.click(screen.getByRole("button", { name: "Try again" }));
  await flush();
  expect(screen.getByRole("img", { name: "Live screen of Pixel 8" })).toBeVisible();
  expect(screen.queryByText("The live screen stopped. Try again.")).toBeNull();
});

it("stays Planned when the detail does not list frame", async () => {
  const { calls } = install({ actions: ["screenshot", "power_off"] });
  renderView();
  await flush();

  expect(screen.getByText("No screenshot yet. The live screen is Planned.")).toBeVisible();
  expect(screen.getByText("Live screen · Planned")).toBeVisible();
  expect(screen.queryByRole("img", { name: /Live screen of/ })).toBeNull();
  expect(calls).toEqual([]);
});

it("does not poll while a write of the view is in flight", async () => {
  let releaseShot!: (value: ActionResult) => void;
  const calls: DeviceAction[] = [];
  install({
    act: (action) => {
      calls.push(action);
      if (action.type === "screenshot") return new Promise<ActionResult>((resolve) => { releaseShot = resolve; });
      return Promise.resolve(answer());
    },
  });
  renderView();
  await flush();
  expect(calls.map((action) => action.type)).toEqual(["frame"]);

  fireEvent.click(screen.getByRole("button", { name: "Screenshot" }));
  await flush();
  expect(calls.map((action) => action.type)).toEqual(["frame", "screenshot"]);

  // The 400 ms frame delay passes, but the one writer is still busy: no second poll starts.
  await flush(1000);
  expect(calls.filter((action) => action.type === "frame")).toHaveLength(1);

  releaseShot(answer());
  await flush(100);
  expect(calls.filter((action) => action.type === "frame")).toHaveLength(2);
});

it("shows the stopped note, not Starting, when the capability read fails", async () => {
  install({ detail: () => Promise.reject(new ApiFailure("tool_failed", "The device tool could not do that. Try again.", 502)) });
  renderView();
  await flush();

  expect(screen.getByText("The live screen stopped. Try again.")).toBeVisible();
  expect(screen.queryByText("Starting the live screen…")).toBeNull();
});

it("restarts the stream on the new client when the installed DevicesApi is replaced", async () => {
  let firstSignal: AbortSignal | undefined;
  const first = install({});
  const firstDetail = first.api.detail;
  first.api.detail = (id, signal) => { firstSignal = signal; return firstDetail(id, signal); };
  renderView();
  await flush();
  expect(first.calls.map((action) => action.type)).toEqual(["frame"]);
  expect(firstSignal?.aborted).toBe(false);

  const second = install({});
  await flush();

  expect(firstSignal?.aborted).toBe(true);
  expect(second.calls.some((action) => action.type === "frame")).toBe(true);
});

it("makes a write wait for the frame in flight, sends it once, and starts no frame beside it", async () => {
  let releaseFrame!: (value: ActionResult) => void;
  let releaseWrite!: (value: ActionResult) => void;
  const calls: DeviceAction[] = [];
  install({
    actions: ["screenshot", "frame", "rotate", "power_off"],
    act: (action) => {
      calls.push(action);
      if (action.type === "frame") return new Promise<ActionResult>((resolve) => { releaseFrame = resolve; });
      return new Promise<ActionResult>((resolve) => { releaseWrite = resolve; });
    },
  });
  renderView();
  await flush();
  expect(calls.map((action) => action.type)).toEqual(["frame"]);

  const rotate = screen.getByRole("button", { name: "Rotate" });
  fireEvent.click(rotate);
  fireEvent.click(rotate);
  await flush(2000);
  // The frame has not answered: the write is held back and no second frame starts.
  expect(calls.map((action) => action.type)).toEqual(["frame"]);

  releaseFrame(answer());
  await flush();
  expect(calls.map((action) => action.type)).toEqual(["frame", "rotate"]);

  // The write is in flight: still no new frame, however long it takes.
  await flush(5000);
  expect(calls.filter((action) => action.type === "frame")).toHaveLength(1);
  expect(calls.filter((action) => action.type !== "frame")).toHaveLength(1);

  releaseWrite(answer());
  await flush(1000);
  expect(calls.filter((action) => action.type === "frame").length).toBeGreaterThanOrEqual(2);
});
