import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { createDeviceToolsApiMock, createDevicesMock, stateFixture } from "../../../../mock/devices";
import { useUi } from "../../../product/state/ui";
import { DevicesPanel } from "../DevicesPanel";
import { setDevicesApi } from "../api";
import { setDevicesPlannedApi } from "../planned";
import { setDeviceToolsApi } from "../toolsApi";
import { DeviceToolsDrawer, DeviceToolsPlatforms } from "./DeviceTools";

afterEach(() => {
  cleanup();
  setDevicesApi(null);
  setDevicesPlannedApi(null);
  setDeviceToolsApi(null);
  vi.unstubAllGlobals();
});

const iphone = () => stateFixture("booted");

function openPanel(device = iphone(), tools = createDeviceToolsApiMock({ platform: device.platform })) {
  useUi.setState({ devices: { open: [device.id], active: device.id, names: {}, float: null } });
  setDevicesApi(createDevicesMock({ devices: [device] }));
  setDeviceToolsApi(tools);
  render(<DevicesPanel />);
  return { device, tools };
}

it("opens the tools drawer from the Device tools button without showing a Planned label before clicking", async () => {
  const { tools } = openPanel();
  const user = userEvent.setup();
  const pill = await screen.findByRole("button", { name: "Device tools" });
  expect(pill).toHaveTextContent("Device tools");
  expect(screen.queryByText("Device tools · Planned")).toBeNull();
  await user.click(pill);
  const drawer = await screen.findByRole("region", { name: "Device tools" });
  expect(within(drawer).getByRole("tab", { name: "Appearance" })).toHaveAttribute("aria-selected", "true");
  expect(await within(drawer).findByRole("group", { name: "Appearance" })).toBeVisible();
  await waitFor(() => expect(screen.getByText("Device tools")).toBeVisible());
  expect(tools.reads).toBe(1);
  expect(screen.getByRole("button", { name: "Device tools" })).toHaveAttribute("aria-expanded", "true");
  await user.click(within(drawer).getByRole("button", { name: "Close tools" }));
  expect(screen.queryByRole("region", { name: "Device tools" })).toBeNull();
});

it("draws the unavailable note and marks the trigger unavailable when the read is a 404", async () => {
  const tools = createDeviceToolsApiMock();
  tools.failNextRead("not_found");
  openPanel(iphone(), tools);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Device tools" }));
  const drawer = await screen.findByRole("region", { name: "Device tools" });
  expect(await within(drawer).findByText("Device tools aren’t available on this service yet.")).toBeVisible();
  expect(within(drawer).queryByText("Planned")).toBeNull();
  expect(within(drawer).queryByText("Not seen on a real device yet")).toBeNull();
  expect(within(drawer).queryByRole("switch")).toBeNull();
  expect(within(drawer).queryByRole("button", { name: "Dark" })).toBeNull();
  expect(screen.getByRole("button", { name: "Device tools (unavailable)" })).toBeVisible();
});

it("keeps a read failure on screen and offers Try again", async () => {
  const tools = createDeviceToolsApiMock();
  tools.failNextRead("tool_failed");
  render(<DeviceToolsDrawer device={iphone()} onClose={() => {}} />);
  expect(await screen.findByText(/Could not read the device’s tools\./)).toBeVisible();
  expect(screen.getByRole("button", { name: "Try again" })).toBeVisible();
});

it("ignores a second press while one change is in flight", async () => {
  const tools = createDeviceToolsApiMock();
  setDeviceToolsApi(tools);
  const release = tools.holdNextWrite();
  render(<DeviceToolsDrawer device={iphone()} onClose={() => {}} />);
  const dark = await screen.findByRole("button", { name: "Dark" });
  const light = screen.getByRole("button", { name: "Light" });
  fireEvent.click(dark);
  fireEvent.click(light);
  expect(tools.writes).toEqual([{ type: "appearance", mode: "dark" }]);
  release();
  await waitFor(() => expect(screen.getByRole("button", { name: "Dark" })).toHaveAttribute("aria-pressed", "true"));
  expect(tools.writes).toHaveLength(1);
});

it("hides every write control in a browser tab with no person key, but still draws the read", async () => {
  vi.stubGlobal("__ORBYN_PREVIEWS__", false);
  setDeviceToolsApi(createDeviceToolsApiMock());
  render(<DeviceToolsDrawer device={iphone()} onClose={() => {}} />);
  expect(await screen.findByText("Light")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Light" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Dark" })).toBeNull();
  expect(screen.queryByRole("switch", { name: "Increase contrast" })).toBeNull();
});

it("tables what each platform can do, including the controls it cannot", () => {
  render(<DeviceToolsPlatforms />);
  expect(screen.getByRole("heading", { name: "Device tools by platform" })).toBeVisible();
  expect(screen.getByText("Not verified means Orbyn has not yet seen this work on a real device.")).toBeVisible();
  for (const name of ["Appearance", "Text size", "Accessibility", "Location", "Permissions", "Push", "Hardware keys"]) {
    expect(screen.getByText(name)).toBeVisible();
  }
  expect(screen.getByText("Light and Dark, content size")).toBeVisible();
  expect(screen.getByText("Dynamic Type or font scale")).toBeVisible();
  expect(screen.getByText("Outline elements and read the tree")).toBeVisible();
  expect(screen.getByText("A simulated place")).toBeVisible();
  expect(screen.getByText("Grant, deny and reset per app")).toBeVisible();
  expect(screen.getByText("A test notification")).toBeVisible();
  expect(screen.getByText("Back and Recents")).toBeVisible();
  expect(screen.getAllByText("iOS · Not verified")).toHaveLength(6);
  expect(screen.getAllByText("Android · Not verified")).toHaveLength(6);
  expect(screen.getByText("Not available on Android")).toBeVisible();
  expect(screen.getByText("Not available on iOS")).toBeVisible();
});

it("opens the platform table from the drawer", async () => {
  setDeviceToolsApi(createDeviceToolsApiMock());
  render(<DeviceToolsDrawer device={iphone()} onClose={() => {}} />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "What each platform can do" }));
  expect(screen.getByRole("heading", { name: "Device tools by platform" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Back to tools" })).toBeVisible();
});

it("restores focus to the Device tools trigger on Close tools and moves focus across the platforms toggle", async () => {
  openPanel();
  const user = userEvent.setup();
  const trigger = await screen.findByRole("button", { name: "Device tools" });
  await user.click(trigger);
  const drawer = await screen.findByRole("region", { name: "Device tools" });

  await user.click(within(drawer).getByRole("button", { name: "What each platform can do" }));
  const back = within(drawer).getByRole("button", { name: "Back to tools" });
  expect(back).toHaveFocus();

  await user.click(back);
  expect(within(drawer).getByRole("button", { name: "What each platform can do" })).toHaveFocus();

  await user.click(within(drawer).getByRole("button", { name: "Close tools" }));
  expect(screen.queryByRole("region", { name: "Device tools" })).toBeNull();
  expect(trigger).toHaveFocus();
});
