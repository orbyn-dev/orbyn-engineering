import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { ApiFailure } from "../../api/client";
import { PIXEL_PNG } from "../../../mock/devices";
import { useUi } from "../../product/state/ui";
import { DevicesFloat } from "./FloatingDevice";
import { setDevicesApi } from "./api";
import type { ActionResult, ActionType, Device, DeviceAction } from "./contract";
import { setDevicesPlannedApi } from "./planned";
import { PIXEL_DEVICE as DEVICE, flushLiveTimers as flush, installDeviceApi } from "./tests/test-support";

const answer = (image: string = PIXEL_PNG): ActionResult => ({ ok: true, device: DEVICE, image });

function install(options: { actions?: ActionType[]; act?: (action: DeviceAction) => Promise<ActionResult>; device?: Device } = {}) {
  const { timedCalls: calls, answered } = installDeviceApi({ ...options, image: PIXEL_PNG });
  return { calls, answered };
}

const open = () => {
  useUi.setState({ devices: { open: [DEVICE.id], active: DEVICE.id, names: {}, float: { id: DEVICE.id, x: 50, y: 60, width: 360 } } });
  return render(<DevicesFloat threadId="t1" />);
};
const floatWindow = () => screen.getByRole("complementary", { name: "Floating device" });
const frames = (calls: { action: DeviceAction }[]) => calls.filter((call) => call.action.type === "frame").length;

beforeEach(() => { vi.useFakeTimers(); });
afterEach(() => {
  cleanup();
  setDevicesApi(null);
  setDevicesPlannedApi(null);
  vi.restoreAllMocks();
  vi.useRealTimers();
});

it("device-float: draws the polled frame in place and asks again 400 ms after each answer", async () => {
  const { calls, answered } = install();
  open();
  await flush();

  const image = within(floatWindow()).getByRole("img", { name: "Live screen of Pixel 8" });
  expect(image).toHaveAttribute("src", `data:image/png;base64,${PIXEL_PNG}`);
  expect(frames(calls)).toBe(1);
  await flush(399);
  expect(frames(calls)).toBe(1);
  await flush(1);
  expect(frames(calls)).toBe(2);
  expect(calls[1]!.at - answered[0]!).toBe(400);
  expect(within(floatWindow()).queryByText("No screenshot yet. Live screen is unavailable.")).toBeNull();
});

it("device-float: is view only, with no taps, typing or toolbar of its own, and Dock stays", async () => {
  const { calls } = install();
  open();
  await flush();

  const win = within(floatWindow());
  const image = win.getByRole("img", { name: "Live screen of Pixel 8" });
  fireEvent.pointerDown(image, { button: 0, clientX: 5, clientY: 5, pointerId: 1 });
  fireEvent.pointerUp(image, { button: 0, clientX: 5, clientY: 5, pointerId: 1 });
  fireEvent.wheel(image, { deltaY: 100 });
  await flush();
  expect(calls.every((call) => call.action.type === "frame")).toBe(true);
  expect(win.queryByRole("toolbar")).toBeNull();
  expect(win.queryByRole("textbox")).toBeNull();
  expect(win.queryByRole("button", { name: /Type text|Screenshot|Rotate/ })).toBeNull();
  expect(win.getByRole("button", { name: "Dock" })).toBeVisible();
  expect(win.getByRole("button", { name: "Close floating device" })).toBeVisible();
});

it("device-float: asks nothing while the window is hidden and resumes when visible", async () => {
  let hidden = true;
  vi.spyOn(document, "hidden", "get").mockImplementation(() => hidden);
  const { calls } = install();
  open();
  await flush(5000);
  expect(frames(calls)).toBe(0);
  expect(within(floatWindow()).getByText("Starting the live screen…")).toBeVisible();

  hidden = false;
  document.dispatchEvent(new Event("visibilitychange"));
  await flush();
  expect(frames(calls)).toBe(1);
  expect(within(floatWindow()).getByRole("img", { name: "Live screen of Pixel 8" })).toBeVisible();
});

it("device-float: docking or closing the window stops the requests", async () => {
  const { calls } = install();
  const view = open();
  await flush();
  await flush(1000);
  const before = frames(calls);
  expect(before).toBeGreaterThan(1);

  fireEvent.click(within(floatWindow()).getByRole("button", { name: "Dock" }));
  await flush();
  view.rerender(<DevicesFloat threadId="t1" />);
  const afterDock = frames(calls);
  await flush(5000);
  expect(frames(calls)).toBe(afterDock);
  expect(useUi.getState().devices.float).toBeNull();

  let second!: ReturnType<typeof install>;
  act(() => {
    second = install();
    useUi.setState({ devices: { open: [DEVICE.id], active: DEVICE.id, names: {}, float: { id: DEVICE.id, x: 0, y: 0, width: 360 } } });
  });
  view.rerender(<DevicesFloat threadId="t1" />);
  await flush();
  await flush(1000);
  expect(frames(second.calls)).toBeGreaterThan(1);
  fireEvent.click(within(floatWindow()).getByRole("button", { name: "Close floating device" }));
  await flush();
  const afterClose = frames(second.calls);
  await flush(5000);
  expect(frames(second.calls)).toBe(afterClose);
});

it("device-float-starting: says Starting until the first frame, and a non-PNG answer is dropped", async () => {
  let release!: (value: ActionResult) => void;
  install({ act: () => new Promise<ActionResult>((resolve) => { release = resolve; }) });
  open();
  await flush();
  expect(within(floatWindow()).getByText("Starting the live screen…")).toBeVisible();

  release(answer("not-a-png"));
  await flush();
  expect(within(floatWindow()).getByText("Starting the live screen…")).toBeVisible();
  expect(within(floatWindow()).queryByRole("img", { name: /Live screen of/ })).toBeNull();

  await flush(400);
  release(answer());
  await flush();
  expect(within(floatWindow()).getByRole("img", { name: "Live screen of Pixel 8" })).toBeVisible();
  expect(within(floatWindow()).queryByText("Starting the live screen…")).toBeNull();
});

it("device-float-stopped: five failures in a row stop it, nothing is asked, and Try again restarts it", async () => {
  let failing = true;
  const { calls } = install({
    act: async () => {
      if (failing) throw new ApiFailure("tool_failed", "The device tool could not do that. Try again.", 502);
      return answer();
    },
  });
  open();
  await flush();
  await flush(15_000);

  const win = within(floatWindow());
  expect(win.getByText("The live screen stopped. Try again.")).toBeVisible();
  expect(frames(calls)).toBe(5);
  await flush(30_000);
  expect(frames(calls)).toBe(5);

  failing = false;
  fireEvent.click(win.getByRole("button", { name: "Try again" }));
  await flush();
  expect(win.getByRole("img", { name: "Live screen of Pixel 8" })).toBeVisible();
  expect(win.queryByText("The live screen stopped. Try again.")).toBeNull();
});

it("device-float-stopped: a terminal service answer stops it at once", async () => {
  const { calls } = install({ act: async () => { throw new ApiFailure("device_not_booted", "That device is not running.", 409); } });
  open();
  await flush();
  expect(within(floatWindow()).getByText("The live screen stopped. Try again.")).toBeVisible();
  await flush(10_000);
  expect(frames(calls)).toBe(1);
});

it("device-float-no-frame: a booted device without the frame action keeps the unavailable sentence and asks nothing", async () => {
  const { calls } = install({ actions: ["screenshot", "power_off"] });
  open();
  await flush();
  expect(within(floatWindow()).getByText("No screenshot yet. Live screen is unavailable.")).toBeVisible();
  expect(within(floatWindow()).queryByText("Starting the live screen…")).toBeNull();
  await flush(5000);
  expect(calls).toEqual([]);
});

it("device-float: a device that is not booted keeps its own sentence and asks nothing", async () => {
  const { calls } = install({ device: { ...DEVICE, state: "shutdown" } });
  open();
  await flush();
  expect(within(floatWindow()).getByText("Shut down. Start this device in its own tools to use the controls.")).toBeVisible();
  expect(calls).toEqual([]);
});
