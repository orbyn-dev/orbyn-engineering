import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { createAgentDeviceApiMock, createDevicesMock, createDevicesPlannedMock, deviceFixtures, stateFixture } from "../../../mock/devices";
import { useUi } from "../../product/state/ui";
import { DevicesFloat } from "./FloatingDevice";
import { DevicesPanel } from "./DevicesPanel";
import { setAgentApi } from "./agentApi";
import { setDevicesApi } from "./api";
import { setDevicesPlannedApi } from "./planned";

afterEach(() => { cleanup(); setAgentApi(null); setDevicesApi(null); setDevicesPlannedApi(null); vi.unstubAllGlobals(); });

const prefs = (open: string[], active: string | null = open[0] ?? null) =>
  useUi.setState({ devices: { open, active, names: {}, float: null } });

it("shows the no-device state with Setup and tools and Refresh actions, without a Create a device button", async () => {
  const mock = createDevicesMock({ devices: [], platforms: [{ platform: "android", available: true }, { platform: "ios", available: true }] });
  setDevicesApi(mock);
  setDevicesPlannedApi(createDevicesPlannedMock());
  const user = userEvent.setup();
  render(<DevicesPanel />);
  expect(await screen.findByText("No devices are listed.")).toBeVisible();
  expect(screen.queryByRole("button", { name: /Create a device/i })).toBeNull();
  const setup = screen.getByRole("button", { name: "Setup and tools…" });
  const refresh = screen.getByRole("button", { name: "Refresh" });
  expect(setup).toBeVisible();
  expect(refresh).toBeVisible();

  await user.click(setup);
  expect(await screen.findByRole("heading", { name: "Choose a platform" })).toBeVisible();
  await user.click(screen.getAllByRole("button", { name: "Back to devices" })[0]!);
  expect(await screen.findByText("No devices are listed.")).toBeVisible();

  mock.setDevice(stateFixture("booted"));
  await user.click(screen.getByRole("button", { name: "Refresh" }));
  expect(await screen.findByRole("list", { name: "Devices" })).toBeVisible();
});

it("keeps a service list failure distinct from the empty device state", async () => {
  const mock = createDevicesMock();
  mock.list = async () => { throw new Error("Service unavailable."); };
  setDevicesApi(mock);
  render(<DevicesPanel />);
  expect(await screen.findByRole("alert")).toHaveTextContent("Something went wrong.");
  expect(screen.queryByText("No devices are listed.")).toBeNull();
  expect(screen.queryByRole("button", { name: "Setup and tools…" })).toBeNull();
});

it("shows a platform read failure beside the other platform's devices", async () => {
  setDevicesApi(createDevicesMock({
    devices: deviceFixtures().filter((one) => one.platform === "ios"),
    platforms: [
      { platform: "android", available: false, code: "tool_failed", message: "Couldn’t read the devices. Try again." },
      { platform: "ios", available: true },
    ],
  }));
  setDevicesPlannedApi(createDevicesPlannedMock());
  render(<DevicesPanel />);
  expect(await screen.findByText("Couldn’t read the devices. Try again.")).toBeVisible();
  expect(screen.getByRole("list", { name: "Devices" })).toBeVisible();
});

it("shows the iOS sentence while Android devices stay listed", async () => {
  setDevicesApi(createDevicesMock({
    devices: deviceFixtures().filter((one) => one.platform === "android"),
    platforms: [
      { platform: "android", available: true },
      { platform: "ios", available: false, code: "tool_missing", message: "Xcode was not found. Install Xcode, then try again." },
    ],
  }));
  render(<DevicesPanel />);
  const panel = await screen.findByRole("region", { name: "Devices" });
  await waitFor(() => expect(panel).toHaveTextContent("Xcode was not found. Install Xcode, then try again."));
  expect(screen.getByRole("list", { name: "Devices" })).toBeVisible();
});

it("keeps the list and both platform sentences when no platform is available and setup is Planned", async () => {
  setDevicesApi(createDevicesMock({
    devices: [],
    platforms: [
      { platform: "android", available: false, code: "tool_missing", message: "Android tools were not found. Install Android platform-tools and the emulator." },
      { platform: "ios", available: false, code: "tool_missing", message: "Xcode was not found. Install Xcode, then try again." },
    ],
  }));
  render(<DevicesPanel />);
  const panel = await screen.findByRole("region", { name: "Devices" });
  await waitFor(() => expect(panel).toHaveTextContent("Android tools were not found. Install Android platform-tools and the emulator."));
  expect(panel).toHaveTextContent("Xcode was not found. Install Xcode, then try again.");
  expect(panel).toHaveTextContent("No devices are listed.");
  expect(screen.queryByRole("heading", { name: "Choose a platform" })).toBeNull();
});

it("lists every device and opens the chosen one as a tab; nothing is selected until a row is chosen", async () => {
  setDevicesApi(createDevicesMock());
  setDevicesPlannedApi(createDevicesPlannedMock());
  const user = userEvent.setup();
  render(<DevicesPanel />);
  expect(await screen.findByText("Nothing is selected until a row is chosen.")).toBeVisible();
  const list = await screen.findByRole("list", { name: "Devices" });
  expect(within(list).getAllByRole("listitem")).toHaveLength(4);
  await user.click(within(list).getByRole("button", { name: /Pixel 8/ }));
  expect(await screen.findByRole("tab", { name: "Pixel 8" })).toBeVisible();
  expect(await screen.findByRole("toolbar", { name: "Device controls" })).toBeVisible();
});

it("draws a running device with the toolbar the service lists", async () => {
  const device = stateFixture("booted");
  setDevicesApi(createDevicesMock({ devices: [device] }));
  setDevicesPlannedApi(createDevicesPlannedMock());
  prefs([device.id]);
  render(<DevicesPanel />);
  expect(await screen.findByRole("toolbar", { name: "Device controls" })).toBeVisible();
  expect(screen.getAllByText("Running").length).toBeGreaterThan(0);
});

it("replaces a frozen device's screen with Not responding, and restarts it after a confirm", async () => {
  const device = stateFixture("frozen");
  const mock = createDevicesMock({ devices: [device] });
  setDevicesApi(mock);
  setDevicesPlannedApi(createDevicesPlannedMock());
  prefs([device.id]);
  const user = userEvent.setup();
  render(<DevicesPanel />);
  const overlay = await screen.findByRole("alert");
  expect(overlay).toHaveTextContent("Not responding");
  await user.click(within(overlay).getByRole("button", { name: "Restart device" }));
  const dialog = await screen.findByRole("dialog");
  expect(dialog).toHaveTextContent("It is stopped and started again. Anything open on it is lost.");
  expect(mock.writes).toEqual([]);
  await user.click(within(dialog).getByRole("button", { name: "Restart device" }));
  await waitFor(() => expect(mock.writes).toEqual([`${device.id}:restart`]));
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
});

it("sends nothing when the restart confirm is dismissed", async () => {
  const device = stateFixture("frozen");
  const mock = createDevicesMock({ devices: [device] });
  setDevicesApi(mock);
  setDevicesPlannedApi(createDevicesPlannedMock());
  prefs([device.id]);
  const user = userEvent.setup();
  render(<DevicesPanel />);
  await user.click(within(await screen.findByRole("alert")).getByRole("button", { name: "Restart device" }));
  await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Not now" }));
  expect(mock.writes).toEqual([]);
  expect(screen.getByRole("alert")).toHaveTextContent("Not responding");
});

it("starts a crashed device with one write and no confirm", async () => {
  const device = stateFixture("crashed");
  const mock = createDevicesMock({ devices: [device] });
  setDevicesApi(mock);
  setDevicesPlannedApi(createDevicesPlannedMock());
  prefs([device.id]);
  const user = userEvent.setup();
  render(<DevicesPanel />);
  await user.click(within(await screen.findByRole("alert")).getByRole("button", { name: "Start it again" }));
  await waitFor(() => expect(mock.writes).toEqual([`${device.id}:start`]));
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("shows the service's own sentence when it cannot start the device, and offers Try again", async () => {
  const device = stateFixture("crashed", "android");
  const mock = createDevicesMock({ devices: [device] });
  setDevicesApi(mock);
  setDevicesPlannedApi(createDevicesPlannedMock());
  prefs([device.id]);
  const user = userEvent.setup();
  render(<DevicesPanel />);
  mock.failNext("device_start_unsupported");
  await user.click(within(await screen.findByRole("alert")).getByRole("button", { name: "Start it again" }));
  expect(await screen.findByText(/Orbyn cannot start this device yet\./)).toBeVisible();
  expect(screen.getByRole("button", { name: "Try again" })).toBeVisible();
});

it("draws the crashed overlay in red with Start it again", async () => {
  const device = stateFixture("crashed");
  setDevicesApi(createDevicesMock({ devices: [device] }));
  setDevicesPlannedApi(createDevicesPlannedMock());
  prefs([device.id]);
  render(<DevicesPanel />);
  const overlay = await screen.findByRole("alert");
  expect(overlay).toHaveTextContent("The device stopped");
  expect(within(overlay).getByRole("button", { name: "Start it again" })).toBeVisible();
  expect(overlay).toHaveAttribute("data-tone", "danger");
});

it("says how long a frozen device has been silent when the service sent the seconds, and not otherwise", async () => {
  const device = { ...stateFixture("frozen"), unresponsive_secs: 12 };
  setDevicesApi(createDevicesMock({ devices: [device] }));
  setDevicesPlannedApi(createDevicesPlannedMock());
  prefs([device.id]);
  render(<DevicesPanel />);
  expect(await screen.findByText("The emulator has not answered for 12 seconds.")).toBeVisible();
});

it("draws the crashed device's exit code and age when the service sent them", async () => {
  const device = { ...stateFixture("crashed"), exit_code: 9, ended_secs_ago: 4 };
  setDevicesApi(createDevicesMock({ devices: [device] }));
  setDevicesPlannedApi(createDevicesPlannedMock());
  prefs([device.id]);
  render(<DevicesPanel />);
  const overlay = await screen.findByRole("alert");
  expect(overlay).toHaveTextContent("Exit code 9 · 0:04 ago");
  expect(overlay).toHaveTextContent("The device process exited.");
});

it("draws a booting device as Starting with a spinner, no controls and no start-it-yourself note", async () => {
  const device = { ...stateFixture("booting"), version: "", orientation: "portrait" as const };
  setDevicesApi(createDevicesMock({ devices: [device] }));
  setDevicesPlannedApi(createDevicesPlannedMock());
  prefs([device.id]);
  render(<DevicesPanel />);
  const stage = await screen.findByText("Starting…");
  expect(stage.closest("[role='status']")).not.toBeNull();
  expect(screen.getAllByText("Starting").length).toBeGreaterThan(0);
  expect(screen.queryByRole("toolbar", { name: "Device controls" })).toBeNull();
  expect(screen.queryByText("Start this device in its own tools to use the controls.")).toBeNull();
  expect(screen.queryByRole("alert")).toBeNull();
  expect(screen.queryByLabelText("Orientation")).toBeNull();
});

it("gives a shut-down device no controls and says where to start it", async () => {
  const device = stateFixture("shutdown");
  setDevicesApi(createDevicesMock({ devices: [device] }));
  setDevicesPlannedApi(createDevicesPlannedMock());
  prefs([device.id]);
  render(<DevicesPanel />);
  expect(await screen.findByText("Start this device in its own tools to use the controls.")).toBeVisible();
  expect(screen.queryByRole("toolbar", { name: "Device controls" })).toBeNull();
});

it("shows the orientation the detail read reports when the list did not carry it", async () => {
  const { orientation: _unchanged, ...listed } = deviceFixtures()[1]!;
  const mock = createDevicesMock({ devices: [listed] });
  const detail = mock.detail.bind(mock);
  mock.detail = async (id, signal) => ({ ...(await detail(id, signal)), orientation: "landscape_left" });
  setDevicesApi(mock);
  setDevicesPlannedApi(createDevicesPlannedMock());
  prefs([listed.id]);
  render(<DevicesPanel />);
  expect(await screen.findByLabelText("Orientation")).toHaveTextContent("Landscape left");
});

it("says it is reading a device's actions and draws no toolbar while the read is open", async () => {
  const device = deviceFixtures()[1]!;
  const mock = createDevicesMock({ devices: [device] });
  mock.detail = () => new Promise(() => {});
  setDevicesApi(mock);
  setDevicesPlannedApi(createDevicesPlannedMock());
  prefs([device.id]);
  render(<DevicesPanel />);
  expect(await screen.findByText("Reading what this device can do…")).toBeVisible();
  expect(screen.queryByRole("toolbar", { name: "Device controls" })).toBeNull();
});

it("says so and draws no toolbar when reading a device's actions fails", async () => {
  const device = deviceFixtures()[1]!;
  const mock = createDevicesMock({ devices: [device] });
  mock.failNextDetail("tool_failed");
  setDevicesApi(mock);
  setDevicesPlannedApi(createDevicesPlannedMock());
  prefs([device.id]);
  render(<DevicesPanel />);
  expect(await screen.findByText("Could not read what this device can do.")).toBeVisible();
  expect(screen.queryByText("The device tool could not do that. Try again.")).toBeNull();
  expect(screen.queryByRole("toolbar", { name: "Device controls" })).toBeNull();
});

it("uses the app's own sentence for every failed actions read, whatever the service code", async () => {
  const device = deviceFixtures()[1]!;
  const mock = createDevicesMock({ devices: [device] });
  mock.failNextDetail("tool_timeout");
  setDevicesApi(mock);
  setDevicesPlannedApi(createDevicesPlannedMock());
  prefs([device.id]);
  render(<DevicesPanel />);
  expect(await screen.findByText("Could not read what this device can do.")).toBeVisible();
  expect(screen.queryByText("The device did not answer in time.")).toBeNull();
  expect(screen.queryByRole("toolbar", { name: "Device controls" })).toBeNull();
});

it("offers a local Try again button on capability read failure that retries and preserves the selected device tab", async () => {
  const device = deviceFixtures()[1]!;
  const mock = createDevicesMock({ devices: [device, deviceFixtures()[3]!] });
  mock.failNextDetail("tool_failed");
  setDevicesApi(mock);
  setDevicesPlannedApi(createDevicesPlannedMock());
  prefs([device.id, deviceFixtures()[3]!.id], device.id);
  const user = userEvent.setup();
  render(<DevicesPanel />);
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Could not read what this device can do.");
  await user.click(within(alert).getByRole("button", { name: "Try again" }));
  expect(await screen.findByRole("toolbar", { name: "Device controls" })).toBeVisible();
  expect(screen.getByRole("tab", { name: "Pixel 8" })).toHaveAttribute("aria-selected", "true");
  expect(screen.queryByRole("alert")).toBeNull();
});

it("handles repeated failure and device removal when retrying a failed capability read", async () => {
  const [first, second] = deviceFixtures();
  const mock = createDevicesMock({ devices: [first!, second!] });
  mock.failNextDetail("tool_failed");
  setDevicesApi(mock);
  setDevicesPlannedApi(createDevicesPlannedMock());
  prefs([first!.id]);
  const user = userEvent.setup();
  render(<DevicesPanel />);
  const alert = await screen.findByRole("alert");
  mock.failNextDetail("tool_timeout");
  await user.click(within(alert).getByRole("button", { name: "Try again" }));
  await waitFor(() => expect(within(screen.getByRole("alert")).getByRole("button", { name: "Try again" })).toBeEnabled());
  expect(screen.getByRole("alert")).toHaveTextContent("Could not read what this device can do.");

  mock.failNextDetail("device_not_found");
  await user.click(within(screen.getByRole("alert")).getByRole("button", { name: "Try again" }));
  expect(await screen.findByText("That device is no longer there.")).toBeVisible();
  await waitFor(() => expect(screen.queryByRole("tab", { name: first!.name })).toBeNull());
});

it("removes a device the detail read no longer knows and reads the list again", async () => {
  const [device] = deviceFixtures();
  const mock = createDevicesMock({ devices: [device!, deviceFixtures()[1]!] });
  mock.failNextDetail("device_not_found");
  setDevicesApi(mock);
  setDevicesPlannedApi(createDevicesPlannedMock());
  prefs([device!.id]);
  render(<DevicesPanel />);
  expect(await screen.findByText("That device is no longer there.")).toBeVisible();
  expect(screen.queryByText("That device is gone. The list is up to date.")).toBeNull();
  await waitFor(() => expect(screen.queryByRole("tab", { name: device!.name })).toBeNull());
  const list = await screen.findByRole("list", { name: "Devices" });
  expect(within(list).queryByRole("button", { name: new RegExp(device!.name) })).toBeNull();
});

it("opens two devices as tabs and switches between them with +", async () => {
  setDevicesApi(createDevicesMock());
  setDevicesPlannedApi(createDevicesPlannedMock());
  const user = userEvent.setup();
  render(<DevicesPanel />);
  const list = await screen.findByRole("list", { name: "Devices" });
  await user.click(within(list).getByRole("button", { name: /Pixel 8/ }));
  await user.click(await screen.findByRole("button", { name: "Open another device" }));
  await user.click(await screen.findByRole("menuitem", { name: /iPhone 17 Pro/ }));
  expect(await screen.findByRole("tab", { name: "iPhone 17 Pro" })).toBeVisible();
  expect(screen.getByRole("tab", { name: "Pixel 8" })).toBeVisible();
  await user.click(screen.getByRole("tab", { name: "Pixel 8" }));
  expect(screen.getByRole("tab", { name: "Pixel 8" })).toHaveAttribute("aria-selected", "true");
});

it("renames a tab inline, saves on Return and goes back to the device name when empty", async () => {
  const device = deviceFixtures()[1]!;
  setDevicesApi(createDevicesMock({ devices: [device] }));
  setDevicesPlannedApi(createDevicesPlannedMock());
  prefs([device.id]);
  const user = userEvent.setup();
  render(<DevicesPanel />);
  const tab = await screen.findByRole("tab", { name: "Pixel 8" });
  await user.dblClick(tab);
  const input = screen.getByRole("textbox", { name: "Rename Pixel 8" });
  await user.clear(input);
  await user.type(input, "Checkout flow");
  await user.keyboard("{Enter}");
  expect(await screen.findByRole("tab", { name: "Checkout flow" })).toBeVisible();
  expect(useUi.getState().devices.names[device.id]).toBe("Checkout flow");
  await user.dblClick(screen.getByRole("tab", { name: "Checkout flow" }));
  await user.clear(screen.getByRole("textbox", { name: "Rename Checkout flow" }));
  await user.keyboard("{Enter}");
  expect(await screen.findByRole("tab", { name: "Pixel 8" })).toBeVisible();
  expect(useUi.getState().devices.names[device.id]).toBeUndefined();
});

it("cancels a rename on Escape", async () => {
  const device = deviceFixtures()[1]!;
  setDevicesApi(createDevicesMock({ devices: [device] }));
  setDevicesPlannedApi(createDevicesPlannedMock());
  prefs([device.id]);
  const user = userEvent.setup();
  render(<DevicesPanel />);
  await user.dblClick(await screen.findByRole("tab", { name: "Pixel 8" }));
  const input = screen.getByRole("textbox", { name: "Rename Pixel 8" });
  await user.clear(input);
  await user.type(input, "Not this");
  await user.keyboard("{Escape}");
  expect(await screen.findByRole("tab", { name: "Pixel 8" })).toBeVisible();
  expect(useUi.getState().devices.names[device.id]).toBeUndefined();
});

it("opens the tab menu for the dev-only device-float-docked-hint frame", async () => {
  const device = stateFixture("booted");
  setDevicesApi(createDevicesMock({ devices: [device] }));
  setDevicesPlannedApi(createDevicesPlannedMock());
  prefs([device.id]);
  render(<DevicesPanel initialTabMenu />);
  const menu = await screen.findByRole("menu", { name: "Device tab menu" });
  expect(within(menu).getByRole("menuitem", { name: "Float over chat" })).toBeVisible();
  expect(within(menu).getByRole("menuitem", { name: "Rename" })).toBeVisible();
  expect(within(menu).getByRole("menuitem", { name: "Shut down" })).toBeVisible();
});

it("opens the setup hub on Agent access from the device tab menu", async () => {
  const device = stateFixture("booted");
  setDevicesApi(createDevicesMock({ devices: [device] }));
  setDevicesPlannedApi(createDevicesPlannedMock());
  setAgentApi(createAgentDeviceApiMock());
  prefs([device.id]);
  const user = userEvent.setup();
  render(<DevicesPanel initialTabMenu />);
  const menu = await screen.findByRole("menu", { name: "Device tab menu" });
  const entry = within(menu).getByRole("menuitem", { name: "Agent access…" });
  expect(entry).toBeEnabled();
  await user.click(entry);
  expect(await screen.findByRole("switch", { name: "Let agents use devices" })).toBeVisible();
});

it("floats the active device over the chat and docks it back in the panel", async () => {
  const device = deviceFixtures()[1]!;
  setDevicesApi(createDevicesMock({ devices: [device] }));
  setDevicesPlannedApi(createDevicesPlannedMock());
  prefs([device.id]);
  const user = userEvent.setup();
  const panel = render(<DevicesPanel />);
  await user.click(await screen.findByRole("button", { name: "Device tab menu" }));
  await user.click(await screen.findByRole("menuitem", { name: "Float over chat" }));
  expect(useUi.getState().devices.float).toMatchObject({ id: device.id, width: 360 });
  expect(useUi.getState().panelOpen).toBe(false);
  panel.unmount();
  render(<DevicesFloat threadId="thread-1" />);
  const float = await screen.findByRole("complementary", { name: "Floating device" });
  expect(await within(float).findByText("Pixel 8")).toBeVisible();
  await user.click(within(float).getByRole("button", { name: "Dock" }));
  expect(useUi.getState().devices.float).toBeNull();
  expect(useUi.getState().panelOpen).toBe(true);
  expect(useUi.getState().panelTab).toBe("devices");
});

it("closes a tab without shutting the device down and keeps the other tab open", async () => {
  const devices = deviceFixtures().slice(0, 2);
  const mock = createDevicesMock({ devices });
  setDevicesApi(mock);
  setDevicesPlannedApi(createDevicesPlannedMock());
  prefs(devices.map((one) => one.id));
  const user = userEvent.setup();
  render(<DevicesPanel />);
  await user.click(await screen.findByRole("button", { name: "Close Pixel Fold tab" }));
  expect(screen.queryByRole("tab", { name: "Pixel Fold" })).toBeNull();
  expect(screen.getByRole("tab", { name: "Pixel 8" })).toBeVisible();
  expect(mock.writes).toEqual([]);
});

const setMetrics = (el: HTMLElement, metrics: Partial<Record<"clientWidth" | "scrollLeft" | "offsetLeft" | "offsetWidth", number>>, writable = false) => {
  for (const [key, value] of Object.entries(metrics)) Object.defineProperty(el, key, { configurable: true, writable, value });
};

it("keeps Open another device outside the scrollable tablist, scrolls focused controls into view in both directions, and preserves selection and Escape focus return (UX-606)", async () => {
  const devices = deviceFixtures().slice(0, 2);
  setDevicesApi(createDevicesMock({ devices }));
  setDevicesPlannedApi(createDevicesPlannedMock());
  prefs(devices.map((one) => one.id), devices[0]!.id);
  const scrollIntoView = vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(() => undefined);
  try {
    const user = userEvent.setup();
    render(<DevicesPanel />);

    const tablist = await screen.findByRole("tablist", { name: "Device tabs" });
    const addButton = screen.getByRole("button", { name: "Open another device" });
    expect(tablist.contains(addButton)).toBe(false);
    expect(tablist.compareDocumentPosition(addButton) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

    const firstTab = screen.getByRole("tab", { name: "Pixel Fold" });
    const firstMenu = screen.getByRole("button", { name: "Device tab menu" });
    const firstClose = screen.getByRole("button", { name: "Close Pixel Fold tab" });
    const secondTab = screen.getByRole("tab", { name: "Pixel 8" });
    const secondClose = screen.getByRole("button", { name: "Close Pixel 8 tab" });
    expect(firstTab.tabIndex).toBe(0);
    expect(secondTab.tabIndex).toBe(-1);
    const sequence = [firstTab, firstMenu, firstClose, secondClose, addButton];

    screen.getByRole("button", { name: "Devices menu" }).focus();
    scrollIntoView.mockClear();

    for (const expected of sequence) {
      await user.tab();
      expect(expected).toHaveFocus();
      expect(scrollIntoView).toHaveBeenLastCalledWith({ block: "nearest", inline: "nearest" });
      expect(scrollIntoView.mock.instances.at(-1)).toBe(expected);
      expect(firstTab).toHaveAttribute("aria-selected", "true");
      expect(useUi.getState().devices.active).toBe(devices[0]!.id);
    }

    await user.keyboard("{Enter}");
    const picker = await screen.findByRole("menu", { name: "Open another device" });
    expect(within(picker).getByRole("menuitem", { name: "Every listed device is open" })).toBeVisible();
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Open another device" })).toBeNull());
    expect(addButton).toHaveFocus();

    scrollIntoView.mockClear();
    for (const expected of sequence.slice(0, -1).reverse()) {
      await user.tab({ shift: true });
      expect(expected).toHaveFocus();
      expect(scrollIntoView).toHaveBeenLastCalledWith({ block: "nearest", inline: "nearest" });
      expect(scrollIntoView.mock.instances.at(-1)).toBe(expected);
      expect(firstTab).toHaveAttribute("aria-selected", "true");
      expect(useUi.getState().devices.active).toBe(devices[0]!.id);
    }

    const css = readFileSync(join(process.cwd(), "src/features/devices/devices.css"), "utf8");
    const ruleFor = (selector: string) =>
      [...css.matchAll(/([^{}]+)\{([^}]*)\}/g)]
        .filter(([, sel]) => sel!.split(",").some((part) => part.trim() === selector))
        .map(([, , body]) => body!)
        .join(";");
    expect(ruleFor(".dev-tab-bar")).toMatch(/\bdisplay:\s*flex\b/);
    const rowRule = ruleFor(".dev-tab-row");
    expect(rowRule).toMatch(/\bposition:\s*relative\b/);
    expect(rowRule).toMatch(/\bflex:\s*0 1 auto\b/);
    expect(rowRule).toMatch(/\bmin-width:\s*0\b/);
    expect(rowRule).toMatch(/\boverflow-x:\s*auto\b/);
    expect(ruleFor(".dev-tab-add")).toMatch(/\bflex:\s*none\b/);
    expect(ruleFor(".dev-tab-add:focus-visible")).toMatch(/\boutline-offset:\s*-2px\b/);
  } finally {
    scrollIntoView.mockRestore();
  }
});

it("horizontally scrolls a newly opened active device tab into view via scrollLeft without calling scrollIntoView on background updates (UX-606)", async () => {
  const devices = deviceFixtures();
  setDevicesApi(createDevicesMock({ devices }));
  setDevicesPlannedApi(createDevicesPlannedMock());
  prefs([devices[0]!.id, devices[1]!.id], devices[0]!.id);
  const scrollIntoView = vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(() => undefined);
  try {
    const user = userEvent.setup();
    render(<DevicesPanel />);
    const tablist = await screen.findByRole("tablist", { name: "Device tabs" });
    setMetrics(tablist, { clientWidth: 200, scrollLeft: 0 }, true);
    scrollIntoView.mockClear();

    await user.click(screen.getByRole("button", { name: "Open another device" }));
    await user.click(await screen.findByRole("menuitem", { name: /iPhone 17 Pro/ }));
    const newTab = await screen.findByRole("tab", { name: "iPhone 17 Pro" });
    const newSlot = newTab.closest<HTMLElement>(".dev-tab-slot")!;
    setMetrics(newSlot, { offsetLeft: 220, offsetWidth: 110 });
    expect(newTab).toHaveAttribute("aria-selected", "true");

    await user.click(screen.getByRole("button", { name: "Open another device" }));
    await user.click(await screen.findByRole("menuitem", { name: /Pixel 9 Pro Fold/ }));
    const fourthTab = await screen.findByRole("tab", { name: "Pixel 9 Pro Fold" });
    setMetrics(fourthTab.closest<HTMLElement>(".dev-tab-slot")!, { offsetLeft: 330, offsetWidth: 120 });

    await user.click(newTab);
    expect(tablist.scrollLeft).toBe(130);
    expect(scrollIntoView.mock.instances).not.toContain(newSlot);

    screen.getByRole("button", { name: "Devices menu" }).focus();
    scrollIntoView.mockClear();
    tablist.scrollLeft = 0;
    act(() => prefs(useUi.getState().devices.open, devices[2]!.id));
    expect(fourthTab).toHaveAttribute("aria-selected", "true");
    expect(tablist.scrollLeft).toBe(250);
    expect(scrollIntoView).not.toHaveBeenCalled();
  } finally {
    scrollIntoView.mockRestore();
  }
});

it("keeps focus and scrollLeft on the adjacent tab when closing an inactive tab instead of jumping back to the active tab (UX-606)", async () => {
  const devices = deviceFixtures().slice(0, 3);
  setDevicesApi(createDevicesMock({ devices }));
  setDevicesPlannedApi(createDevicesPlannedMock());
  prefs(devices.map((one) => one.id), devices[0]!.id);
  const scrollIntoView = vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(() => undefined);
  try {
    const user = userEvent.setup();
    render(<DevicesPanel />);
    const tablist = await screen.findByRole("tablist", { name: "Device tabs" });
    const firstSlot = screen.getByRole("tab", { name: "Pixel Fold" }).closest<HTMLElement>(".dev-tab-slot")!;
    const thirdSlot = screen.getByRole("tab", { name: "Pixel 9 Pro Fold" }).closest<HTMLElement>(".dev-tab-slot")!;
    setMetrics(tablist, { clientWidth: 200, scrollLeft: 100 }, true);
    setMetrics(firstSlot, { offsetLeft: 0, offsetWidth: 100 });
    setMetrics(thirdSlot, { offsetLeft: 220, offsetWidth: 100 });
    scrollIntoView.mockClear();

    await user.click(screen.getByRole("button", { name: "Close Pixel 8 tab" }));
    const nextTab = screen.getByRole("tab", { name: "Pixel 9 Pro Fold" });
    expect(nextTab).toHaveFocus();
    expect(screen.getByRole("tab", { name: "Pixel Fold" })).toHaveAttribute("aria-selected", "true");
    expect(tablist.scrollLeft).toBe(120);
    expect(scrollIntoView.mock.instances).not.toContain(firstSlot);
  } finally {
    scrollIntoView.mockRestore();
  }
});
