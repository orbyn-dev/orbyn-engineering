import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { createDevicesMock, stateFixture } from "../../../mock/devices";
import { useUi } from "../../product/state/ui";
import { DevicesFloat } from "./FloatingDevice";
import { setDevicesApi } from "./api";

afterEach(() => { cleanup(); setDevicesApi(null); });

const floatAt = (id: string, x = 50, y = 60, width = 360) =>
  useUi.setState({ devices: { open: [id], active: id, names: {}, float: { id, x, y, width } } });

const floatPrefs = () => useUi.getState().devices.float;

it("draws nothing without a thread or without a floating device", () => {
  const device = stateFixture("booted", "android");
  setDevicesApi(createDevicesMock({ devices: [device] }));
  floatAt(device.id);
  const view = render(<DevicesFloat threadId={null} />);
  expect(screen.queryByRole("complementary", { name: "Floating device" })).toBeNull();
  view.unmount();
  useUi.setState({ devices: { open: [], active: null, names: {}, float: null } });
  render(<DevicesFloat threadId="t1" />);
  expect(screen.queryByRole("complementary", { name: "Floating device" })).toBeNull();
});

it("reads while the list loads and says the screenshot is not there yet for a running device", async () => {
  const device = stateFixture("booted", "android");
  setDevicesApi(createDevicesMock({ devices: [device] }));
  floatAt(device.id, 50, 60, 400);
  render(<DevicesFloat threadId="t1" />);
  const float = screen.getByRole("complementary", { name: "Floating device" });
  expect(float).toHaveStyle({ left: "50px", top: "60px", width: "400px" });
  expect(within(float).getByText("Reading…")).toBeVisible();
  expect(within(float).getByText("Reading the device…")).toBeVisible();
  expect(await within(float).findByText("No screenshot yet. Live screen is unavailable.")).toBeVisible();
  expect(within(float).getByText("Running")).toBeVisible();
});

it("tells a device that is not running to start it in its own tools", async () => {
  const device = stateFixture("shutdown", "android");
  setDevicesApi(createDevicesMock({ devices: [device] }));
  floatAt(device.id);
  render(<DevicesFloat threadId="t1" />);
  expect(await screen.findByText("Shut down. Start this device in its own tools to use the controls.")).toBeVisible();
});

it("shows the name the person gave the tab", async () => {
  const device = stateFixture("booted", "android");
  setDevicesApi(createDevicesMock({ devices: [device] }));
  useUi.setState({ devices: { open: [device.id], active: device.id, names: { [device.id]: "Review phone" }, float: { id: device.id, x: 0, y: 0, width: 360 } } });
  render(<DevicesFloat threadId="t1" />);
  expect(await screen.findByText("Review phone", { selector: "b" })).toBeVisible();
});

it("closes the float without touching the device or the open tabs", async () => {
  const device = stateFixture("booted", "android");
  const mock = createDevicesMock({ devices: [device] });
  setDevicesApi(mock);
  floatAt(device.id);
  const user = userEvent.setup();
  render(<DevicesFloat threadId="t1" />);
  await user.click(await screen.findByRole("button", { name: "Close floating device" }));
  expect(floatPrefs()).toBeNull();
  expect(useUi.getState().devices.open).toEqual([device.id]);
  expect(mock.writes).toEqual([]);
  await waitFor(() => expect(screen.queryByRole("complementary", { name: "Floating device" })).toBeNull());
});

it("drops the float when the service no longer lists its device", async () => {
  setDevicesApi(createDevicesMock({ devices: [stateFixture("booted", "ios")] }));
  floatAt("android:gone");
  render(<DevicesFloat threadId="t1" />);
  await waitFor(() => expect(floatPrefs()).toBeNull());
});

it("drops the float when the service has no devices feature", async () => {
  setDevicesApi(createDevicesMock({ devices: null }));
  floatAt("android:Pixel_8_API_35");
  render(<DevicesFloat threadId="t1" />);
  await waitFor(() => expect(floatPrefs()).toBeNull());
});

it("moves with the title bar and keeps the place once the pointer is released", async () => {
  const device = stateFixture("booted", "android");
  setDevicesApi(createDevicesMock({ devices: [device] }));
  floatAt(device.id, 50, 60);
  render(<DevicesFloat threadId="t1" />);
  const float = await screen.findByRole("complementary", { name: "Floating device" });
  const bar = float.querySelector(".dev-float-bar")!;
  fireEvent.pointerDown(bar, { pointerId: 1, button: 0, clientX: 100, clientY: 100 });
  fireEvent.pointerMove(bar, { pointerId: 1, clientX: 130, clientY: 140 });
  expect(float).toHaveStyle({ left: "80px", top: "100px" });
  expect(floatPrefs()).toMatchObject({ x: 50, y: 60 });
  fireEvent.pointerUp(bar, { pointerId: 1, clientX: 130, clientY: 140 });
  expect(floatPrefs()).toEqual({ id: device.id, x: 80, y: 100, width: 360 });
  expect(float).toHaveStyle({ left: "80px", top: "100px" });
});

it("keeps the window inside the screen when it is dropped past an edge", async () => {
  const device = stateFixture("booted", "android");
  setDevicesApi(createDevicesMock({ devices: [device] }));
  floatAt(device.id, 50, 60);
  render(<DevicesFloat threadId="t1" />);
  const bar = (await screen.findByRole("complementary", { name: "Floating device" })).querySelector(".dev-float-bar")!;
  fireEvent.pointerDown(bar, { pointerId: 1, button: 0, clientX: 0, clientY: 0 });
  fireEvent.pointerUp(bar, { pointerId: 1, clientX: 9000, clientY: 9000 });
  expect(floatPrefs()).toMatchObject({ x: window.innerWidth - 120, y: window.innerHeight - 80 });
  fireEvent.pointerDown(bar, { pointerId: 2, button: 0, clientX: 0, clientY: 0 });
  fireEvent.pointerUp(bar, { pointerId: 2, clientX: -9000, clientY: -9000 });
  expect(floatPrefs()).toMatchObject({ x: 0, y: 0 });
});

it("does not start a move from a button, a right click or another pointer, and a cancel puts the window back", async () => {
  const device = stateFixture("booted", "android");
  setDevicesApi(createDevicesMock({ devices: [device] }));
  floatAt(device.id, 50, 60);
  render(<DevicesFloat threadId="t1" />);
  const float = await screen.findByRole("complementary", { name: "Floating device" });
  const bar = float.querySelector(".dev-float-bar")!;
  fireEvent.pointerDown(within(float).getByRole("button", { name: "Dock" }), { pointerId: 1, button: 0, clientX: 10, clientY: 10 });
  fireEvent.pointerMove(bar, { pointerId: 1, clientX: 200, clientY: 200 });
  expect(float).toHaveStyle({ left: "50px", top: "60px" });
  fireEvent.pointerDown(bar, { pointerId: 1, button: 2, clientX: 10, clientY: 10 });
  fireEvent.pointerMove(bar, { pointerId: 1, clientX: 200, clientY: 200 });
  expect(float).toHaveStyle({ left: "50px", top: "60px" });
  fireEvent.pointerDown(bar, { pointerId: 1, button: 0, clientX: 10, clientY: 10 });
  fireEvent.pointerMove(bar, { pointerId: 9, clientX: 200, clientY: 200 });
  fireEvent.pointerUp(bar, { pointerId: 9, clientX: 200, clientY: 200 });
  expect(floatPrefs()).toMatchObject({ x: 50, y: 60 });
  fireEvent.pointerMove(bar, { pointerId: 1, clientX: 40, clientY: 40 });
  expect(float).toHaveStyle({ left: "80px", top: "90px" });
  fireEvent.pointerCancel(bar, { pointerId: 1 });
  expect(float).toHaveStyle({ left: "50px", top: "60px" });
  fireEvent.pointerUp(bar, { pointerId: 1, clientX: 400, clientY: 400 });
  expect(floatPrefs()).toMatchObject({ x: 50, y: 60 });
});

it("resizes from the corner within the width limits and keeps the place", async () => {
  const device = stateFixture("booted", "android");
  setDevicesApi(createDevicesMock({ devices: [device] }));
  floatAt(device.id, 50, 60, 360);
  render(<DevicesFloat threadId="t1" />);
  const float = await screen.findByRole("complementary", { name: "Floating device" });
  const handle = within(float).getByRole("separator", { name: "Resize floating device" });
  fireEvent.pointerDown(handle, { pointerId: 1, button: 0, clientX: 100 });
  fireEvent.pointerMove(handle, { pointerId: 1, clientX: 160 });
  expect(float).toHaveStyle({ width: "420px" });
  fireEvent.pointerUp(handle, { pointerId: 1, clientX: 160 });
  expect(floatPrefs()).toEqual({ id: device.id, x: 50, y: 60, width: 420 });

  fireEvent.pointerDown(handle, { pointerId: 1, button: 0, clientX: 100 });
  fireEvent.pointerMove(handle, { pointerId: 1, clientX: 5000 });
  expect(float).toHaveStyle({ width: "720px" });
  fireEvent.pointerUp(handle, { pointerId: 1, clientX: 5000 });
  expect(floatPrefs()).toMatchObject({ width: 720 });

  fireEvent.pointerDown(handle, { pointerId: 1, button: 0, clientX: 100 });
  fireEvent.pointerMove(handle, { pointerId: 1, clientX: -5000 });
  expect(float).toHaveStyle({ width: "280px" });
  fireEvent.pointerUp(handle, { pointerId: 1, clientX: -5000 });
  expect(floatPrefs()).toMatchObject({ width: 280 });
});

it("ignores a resize that is not a primary press and restores the width when it is cancelled", async () => {
  const device = stateFixture("booted", "android");
  setDevicesApi(createDevicesMock({ devices: [device] }));
  floatAt(device.id, 50, 60, 360);
  render(<DevicesFloat threadId="t1" />);
  const float = await screen.findByRole("complementary", { name: "Floating device" });
  const handle = within(float).getByRole("separator", { name: "Resize floating device" });
  fireEvent.pointerDown(handle, { pointerId: 1, button: 2, clientX: 100 });
  fireEvent.pointerMove(handle, { pointerId: 1, clientX: 200 });
  expect(float).toHaveStyle({ width: "360px" });
  fireEvent.pointerDown(handle, { pointerId: 1, button: 0, clientX: 100 });
  fireEvent.pointerMove(handle, { pointerId: 4, clientX: 200 });
  fireEvent.pointerUp(handle, { pointerId: 4, clientX: 200 });
  expect(floatPrefs()).toMatchObject({ width: 360 });
  fireEvent.pointerMove(handle, { pointerId: 1, clientX: 180 });
  expect(float).toHaveStyle({ width: "440px" });
  fireEvent.pointerCancel(handle, { pointerId: 1 });
  expect(float).toHaveStyle({ width: "360px" });
  fireEvent.pointerUp(handle, { pointerId: 1, clientX: 300 });
  expect(floatPrefs()).toMatchObject({ width: 360 });
});

it("docks the device back as the active tab and opens the Devices panel", async () => {
  const device = stateFixture("booted", "android");
  setDevicesApi(createDevicesMock({ devices: [device] }));
  floatAt(device.id);
  useUi.setState({ panelOpen: false });
  const user = userEvent.setup();
  render(<DevicesFloat threadId="t1" />);
  await user.click(await screen.findByRole("button", { name: "Dock" }));
  expect(floatPrefs()).toBeNull();
  expect(useUi.getState().devices.active).toBe(device.id);
  expect(useUi.getState().panelOpen).toBe(true);
  expect(useUi.getState().panelTab).toBe("devices");
});

it("resizes the floating device with the keyboard within the min and max width limits", async () => {
  const device = stateFixture("booted", "android");
  setDevicesApi(createDevicesMock({ devices: [device] }));
  floatAt(device.id, 50, 60, 360);
  render(<DevicesFloat threadId="t1" />);
  const float = await screen.findByRole("complementary", { name: "Floating device" });
  const handle = within(float).getByRole("separator", { name: "Resize floating device" });
  expect(handle).toHaveAttribute("tabindex", "0");
  expect(handle).toHaveAttribute("aria-orientation", "vertical");
  expect(handle).toHaveAttribute("aria-valuemin", "280");
  expect(handle).toHaveAttribute("aria-valuemax", "720");
  expect(handle).toHaveAttribute("aria-valuenow", "360");
  expect(handle).toHaveAttribute("aria-valuetext", "360 px");

  handle.focus();
  expect(handle).toHaveFocus();

  fireEvent.keyDown(handle, { key: "ArrowRight" });
  expect(float).toHaveStyle({ width: "376px" });
  expect(handle).toHaveAttribute("aria-valuenow", "376");
  expect(handle).toHaveAttribute("aria-valuetext", "376 px");
  expect(floatPrefs()).toEqual({ id: device.id, x: 50, y: 60, width: 376 });

  fireEvent.keyDown(handle, { key: "ArrowUp", shiftKey: true });
  expect(float).toHaveStyle({ width: "440px" });
  expect(handle).toHaveAttribute("aria-valuenow", "440");
  expect(floatPrefs()).toMatchObject({ width: 440 });

  fireEvent.keyDown(handle, { key: "ArrowLeft" });
  expect(float).toHaveStyle({ width: "424px" });
  expect(floatPrefs()).toMatchObject({ width: 424 });

  fireEvent.keyDown(handle, { key: "ArrowDown", shiftKey: true });
  expect(float).toHaveStyle({ width: "360px" });
  expect(floatPrefs()).toMatchObject({ width: 360 });

  fireEvent.keyDown(handle, { key: "End" });
  expect(float).toHaveStyle({ width: "720px" });
  expect(handle).toHaveAttribute("aria-valuenow", "720");
  expect(handle).toHaveAttribute("aria-valuetext", "720 px");

  const writes = vi.fn();
  const unsubscribe = useUi.subscribe(writes);
  fireEvent.keyDown(handle, { key: "ArrowRight", shiftKey: true });
  fireEvent.keyDown(handle, { key: "End" });
  expect(writes).not.toHaveBeenCalled();
  expect(float).toHaveStyle({ width: "720px" });
  expect(floatPrefs()).toMatchObject({ width: 720 });

  fireEvent.keyDown(handle, { key: "Home" });
  expect(float).toHaveStyle({ width: "280px" });
  expect(handle).toHaveAttribute("aria-valuenow", "280");
  expect(handle).toHaveAttribute("aria-valuetext", "280 px");
  writes.mockClear();
  fireEvent.keyDown(handle, { key: "ArrowLeft", shiftKey: true });
  fireEvent.keyDown(handle, { key: "Home" });
  expect(writes).not.toHaveBeenCalled();
  expect(float).toHaveStyle({ width: "280px" });
  expect(floatPrefs()).toMatchObject({ width: 280 });
  unsubscribe();

  // Modifier chords and active title-bar drags are ignored.
  fireEvent.keyDown(handle, { key: "ArrowRight", ctrlKey: true });
  expect(float).toHaveStyle({ width: "280px" });
  const bar = float.querySelector(".dev-float-bar")!;
  fireEvent.pointerDown(bar, { pointerId: 1, button: 0, clientX: 100, clientY: 100 });
  fireEvent.pointerMove(bar, { pointerId: 1, clientX: 140, clientY: 140 });
  fireEvent.keyDown(handle, { key: "ArrowRight" });
  expect(float).toHaveStyle({ width: "280px" });
  expect(floatPrefs()).toEqual({ id: device.id, x: 50, y: 60, width: 280 });
  fireEvent.pointerCancel(bar, { pointerId: 1 });
});
