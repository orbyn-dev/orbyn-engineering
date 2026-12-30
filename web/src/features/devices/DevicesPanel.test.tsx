import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { createAgentDeviceApiMock, createDevicesMock, createDevicesPlannedMock, deviceFixtures } from "../../../mock/devices";
import { setViewportWidth } from "../../test-support";
import { DevicesPanel } from "./DevicesPanel";
import { setAgentApi } from "./agentApi";
import { setDevicesApi } from "./api";
import { setDevicesPlannedApi } from "./planned";
import { useUi } from "../../product/state/ui";

afterEach(() => {
  cleanup();
  setAgentApi(null);
  setDevicesApi(null);
  setDevicesPlannedApi(null);
  useUi.setState({ devices: { open: [], active: null, names: {}, float: null } });
  vi.unstubAllGlobals();
});

/** No inline width or min-width asks a narrow panel for room it does not have. */
function expectNoInlineWidthPast(root: HTMLElement, width: number) {
  for (const element of root.querySelectorAll<HTMLElement>("[style]")) {
    for (const property of ["width", "minWidth"] as const) {
      const pixels = /^(\d+(?:\.\d+)?)px$/.exec(element.style[property]);
      if (pixels) expect(Number(pixels[1]), `${property} in a ${width} px panel`).toBeLessThanOrEqual(width);
    }
  }
}
const FOLD = "android:Pixel_Fold_API_35";

async function open(name: RegExp | string) {
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name }));
  return user;
}
const toolbar = () => screen.findByRole("toolbar", { name: "Device controls" });

it("draws nothing, and no error, when the devices route answers 404", async () => {
  const fetching = vi.fn(async (_input: RequestInfo | URL) => new Response(JSON.stringify({ code: "not_found", message: "No such route." }), { status: 404 }));
  vi.stubGlobal("fetch", fetching);
  const { container } = render(<DevicesPanel />);
  await waitFor(() => expect(fetching).toHaveBeenCalledTimes(1));
  expect(String(fetching.mock.calls[0]?.[0])).toMatch(/\/api\/devices/);
  await act(async () => { await Promise.resolve(); });
  expect(container).toBeEmptyDOMElement();
  expect(screen.queryByRole("alert")).toBeNull();
});

it("lists each device with its name, platform, version and state, and tags only the foldable ones", async () => {
  setDevicesApi(createDevicesMock());
  render(<DevicesPanel />);
  const list = await screen.findByRole("list", { name: "Devices" });
  const rows = within(list).getAllByRole("listitem");
  expect(rows).toHaveLength(4);
  expect(within(rows[0]!).getByText("Pixel Fold")).toBeVisible();
  expect(within(rows[0]!).getByText("Android 15")).toBeVisible();
  expect(within(rows[0]!).getByText("Running")).toBeVisible();
  expect(within(list).getAllByText("Foldable")).toHaveLength(2);
  expect(within(rows[2]!).getByText("Shut down")).toBeVisible();
  expect(within(rows[3]!).getByText("iOS 26.1")).toBeVisible();
});

it("shows the platform message when no device is listed and a platform is unavailable", async () => {
  setDevicesApi(createDevicesMock({ devices: [], platforms: [{ platform: "android", available: false, code: "tool_missing", message: "Install the Android platform tools." }, { platform: "ios", available: true }] }));
  render(<DevicesPanel />);
  expect(await screen.findByText("Install the Android platform tools.")).toBeVisible();
  expect(screen.getByText("No devices are listed.")).toBeVisible();
});

it("offers only screenshot and power off on iOS, marks Rotate and Home Unavailable, and has no fold or hinge control", async () => {
  setDevicesApi(createDevicesMock());
  render(<DevicesPanel />);
  await open(/iPhone 17 Pro/);
  const bar = await toolbar();
  expect(within(bar).getByRole("button", { name: "Power off" })).toBeEnabled();
  expect(within(bar).getByRole("button", { name: "Screenshot" })).toBeEnabled();
  expect(within(bar).getByRole("button", { name: "Rotate (Unavailable)" })).toBeDisabled();
  expect(within(bar).getByRole("button", { name: "Home (Unavailable)" })).toBeDisabled();
  for (const name of ["Back", "Recents", "Fold", "Unfold", "Hinge angle"]) expect(screen.queryByRole("button", { name })).toBeNull();
});

it("offers Back, Home, Recents and Rotate on Android, and no fold control on a device that does not fold", async () => {
  setDevicesApi(createDevicesMock());
  render(<DevicesPanel />);
  await open(/Pixel 8/);
  const bar = await toolbar();
  for (const name of ["Back", "Home", "Recents", "Rotate", "Power off", "Screenshot"]) expect(within(bar).getByRole("button", { name })).toBeEnabled();
  expect(screen.queryByRole("button", { name: "Fold" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Hinge angle" })).toBeNull();
});

it("shows the orientation the service reports and rotates to the next one in the contract's order", async () => {
  const mock = createDevicesMock();
  setDevicesApi(mock);
  render(<DevicesPanel />);
  const user = await open(/Pixel 8/);
  const bar = await toolbar();
  expect(await screen.findByLabelText("Orientation")).toHaveTextContent("Portrait");
  const steps = [
    ["landscape_left", "Landscape left"],
    ["portrait_upside_down", "Portrait upside down"],
    ["landscape_right", "Landscape right"],
    ["portrait", "Portrait"],
  ] as const;
  for (const [value, label] of steps) {
    await user.click(within(bar).getByRole("button", { name: "Rotate" }));
    await waitFor(() => expect(mock.writes.at(-1)).toBe(`android:Pixel_8_API_35:rotate:${value}`));
    await waitFor(() => expect(screen.getByLabelText("Orientation")).toHaveTextContent(label));
    await waitFor(() => expect(within(bar).getByRole("button", { name: "Rotate" })).toBeEnabled());
  }
});

it("sends the first next orientation when none is reported, and shows none it did not receive", async () => {
  const { orientation: _orientation, ...withoutOrientation } = deviceFixtures()[1]!;
  const mock = createDevicesMock({ devices: [withoutOrientation] });
  const act = mock.act.bind(mock);
  mock.act = async (id, action) => {
    const result = await act(id, action);
    const { orientation: _answer, ...device } = result.device;
    return { ...result, device };
  };
  setDevicesApi(mock);
  render(<DevicesPanel />);
  const user = await open(/Pixel 8/);
  expect(await toolbar()).toBeVisible();
  expect(screen.queryByLabelText("Orientation")).toBeNull();
  const rotate = screen.getByRole("button", { name: "Rotate" });
  await user.click(rotate);
  await waitFor(() => expect(mock.writes).toEqual(["android:Pixel_8_API_35:rotate:landscape_left"]));
  expect(screen.queryByLabelText("Orientation")).toBeNull();
  await waitFor(() => expect(screen.getByRole("button", { name: "Rotate" })).toBeEnabled());
  await user.click(rotate);
  await waitFor(() => expect(mock.writes).toEqual(["android:Pixel_8_API_35:rotate:landscape_left", "android:Pixel_8_API_35:rotate:landscape_left"]));
  expect(screen.queryByLabelText("Orientation")).toBeNull();
});

it("offers nothing to do on a device that is shut down", async () => {
  setDevicesApi(createDevicesMock());
  render(<DevicesPanel />);
  await open(/Pixel 9 Pro Fold/);
  expect(await screen.findByText("Start this device in its own tools to use the controls.")).toBeVisible();
  expect(screen.queryByRole("toolbar", { name: "Device controls" })).toBeNull();
});

// Keep the write pending until the test has inspected the busy toolbar, even on a slow runner.
function holdDeviceWrite() {
  const mock = createDevicesMock();
  let release!: () => void;
  const gate = new Promise<void>((resolve) => { release = resolve; });
  setDevicesApi({
    ...mock,
    async act(id, action) {
      const result = await mock.act(id, action);
      await gate;
      return result;
    },
  });
  return { release, writes: mock.writes };
}

it("sends one write per click, and a second click while one runs sends nothing", async () => {
  const { release, writes } = holdDeviceWrite();
  render(<DevicesPanel />);
  const user = await open(/Pixel Fold/);
  const bar = await toolbar();
  const home = within(bar).getByRole("button", { name: "Home" });
  await user.click(home);
  await user.click(home);
  release();
  await waitFor(() => expect(within(bar).getByRole("button", { name: "Home" })).toBeEnabled());
  expect(writes).toEqual([`${FOLD}:button:home`]);
});

it("disables every control while a write runs", async () => {
  const { release, writes } = holdDeviceWrite();
  render(<DevicesPanel />);
  const user = await open(/Pixel Fold/);
  const bar = await toolbar();
  await user.click(within(bar).getByRole("button", { name: "Fold" }));
  expect(writes).toEqual([`${FOLD}:fold`]);
  for (const button of within(bar).getAllByRole("button")) expect(button).toBeDisabled();
  release();
  await waitFor(() => expect(within(bar).getByRole("button", { name: "Unfold" })).toBeEnabled());
});

it("folds and unfolds with one write each and shows the posture the service returned", async () => {
  const mock = createDevicesMock();
  setDevicesApi(mock);
  render(<DevicesPanel />);
  const user = await open(/Pixel Fold/);
  expect(await screen.findByText("Open · 180°")).toBeVisible();
  await user.click(await screen.findByRole("button", { name: "Fold" }));
  expect(await screen.findByText("Closed · 0°")).toBeVisible();
  await user.click(await screen.findByRole("button", { name: "Unfold" }));
  expect(await screen.findByText("Open · 180°")).toBeVisible();
  expect(mock.writes).toEqual([`${FOLD}:fold`, `${FOLD}:unfold`]);
});

it("renders whatever posture the service answers, not the one it asked for", async () => {
  const mock = createDevicesMock();
  setDevicesApi(mock);
  render(<DevicesPanel />);
  const user = await open(/Pixel Fold/);
  mock.answerPosture({ posture: "tent", hinge_angle: 61 });
  await user.click(await screen.findByRole("button", { name: "Fold" }));
  expect(await screen.findByText("Tent · 61°")).toBeVisible();
  mock.answerPosture({ posture: null, hinge_angle: null });
  await user.click(await screen.findByRole("button", { name: "Fold" }));
  expect(await screen.findByText("Not reported")).toBeVisible();
});

it("sets the hinge from a slider bounded 1 to 179 and sends one write on Set angle", async () => {
  const mock = createDevicesMock();
  setDevicesApi(mock);
  render(<DevicesPanel />);
  const user = await open(/Pixel Fold/);
  await user.click(await screen.findByRole("button", { name: "Hinge angle" }));
  const dialog = await screen.findByRole("dialog", { name: "Hinge angle" });
  const slider = within(dialog).getByRole("slider", { name: "Angle in degrees" });
  expect(slider).toHaveAttribute("min", "1");
  expect(slider).toHaveAttribute("max", "179");
  fireEvent.change(slider, { target: { value: "100" } });
  expect(mock.writes).toEqual([]);
  await user.click(within(dialog).getByRole("button", { name: "Set angle" }));
  await waitFor(() => expect(mock.writes).toEqual([`${FOLD}:hinge:100`]));
  expect(await screen.findByText("Half open · 100°")).toBeVisible();
});

it("sends a named preset, never a raw number, and closes the popover with the answer", async () => {
  const mock = createDevicesMock();
  setDevicesApi(mock);
  render(<DevicesPanel />);
  const user = await open(/Pixel Fold/);
  for (const [name, preset] of [["Closed", "closed"], ["Half open", "half_open"], ["Open", "open"]] as const) {
    await user.click(await screen.findByRole("button", { name: "Hinge angle" }));
    await user.click(within(await screen.findByRole("dialog", { name: "Hinge angle" })).getByRole("button", { name }));
    await waitFor(() => expect(mock.writes.at(-1)).toBe(`${FOLD}:hinge_preset:${preset}`));
    await waitFor(() => expect(screen.getByRole("button", { name: "Hinge angle" })).toBeEnabled());
  }
});

it("shows a screenshot as an image and takes only a PNG", async () => {
  setDevicesApi(createDevicesMock());
  render(<DevicesPanel />);
  const user = await open(/Pixel 8/);
  await user.click(await screen.findByRole("button", { name: "Screenshot" }));
  const image = await screen.findByRole("img", { name: "Screenshot of Pixel 8" });
  expect(image.getAttribute("src")).toMatch(/^data:image\/png;base64,iVBOR/);
  expect(screen.getByText("Screenshot · View only")).toBeVisible();
  expect(screen.queryByRole("toolbar", { name: "Device controls" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Back to device" }));
  expect(screen.queryByRole("img", { name: "Screenshot of Pixel 8" })).toBeNull();
  expect(await screen.findByRole("button", { name: "Screenshot" })).toBeEnabled();
});

it("says so when the screenshot is not a PNG, and shows no image", async () => {
  const mock = createDevicesMock();
  const act = mock.act.bind(mock);
  mock.act = async (id, action) => ({ ...(await act(id, action)), image: "PHN2ZyBvbmxvYWQ9eD4=" });
  setDevicesApi(mock);
  render(<DevicesPanel />);
  const user = await open(/Pixel 8/);
  await user.click(await screen.findByRole("button", { name: "Screenshot" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("not a usable screenshot");
  expect(screen.queryByRole("img", { name: /Screenshot of/ })).toBeNull();
});

it("shows the service's message on a failure, and Try again repeats the same write once", async () => {
  const mock = createDevicesMock();
  setDevicesApi(mock);
  render(<DevicesPanel />);
  const user = await open(/Pixel Fold/);
  mock.failNext("tool_failed");
  await user.click(await screen.findByRole("button", { name: "Fold" }));
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Couldn’t fold Pixel Fold. The device tool could not do that. Try again.");
  await user.click(within(alert).getByRole("button", { name: "Try again" }));
  expect(await screen.findByText("Closed · 0°")).toBeVisible();
  expect(mock.writes).toEqual([`${FOLD}:fold`, `${FOLD}:fold`]);
  expect(screen.queryByRole("alert")).toBeNull();
});

it.each([
  ["invalid_action", "That action is not valid."],
  ["device_busy", "Another action is running on this device."],
  ["device_not_booted", "Start the device first."],
  ["not_foldable", "This device does not fold."],
  ["action_unsupported", "This device cannot do that."],
  ["tool_failed", "The device tool could not do that. Try again."],
  ["tool_timeout", "The device did not answer in time."],
  ["tool_output_too_large", "The device sent more than Orbyn can read."],
])("shows the service's own sentence for a failed action (%s)", async (code, sentence) => {
  const mock = createDevicesMock();
  setDevicesApi(mock);
  render(<DevicesPanel />);
  const user = await open(/Pixel Fold/);
  mock.failNext(code);
  await user.click(await screen.findByRole("button", { name: "Fold" }));
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent(`Couldn’t fold Pixel Fold. ${sentence}`);
  expect(screen.getByRole("toolbar", { name: "Device controls" })).toBeVisible();
});

it("shows the platform's own sentence when an action on its missing tools fails", async () => {
  const message = "Android tools were not found. Install Android platform-tools and the emulator.";
  const mock = createDevicesMock({
    devices: [deviceFixtures().find((one) => one.id === "android:Pixel_8_API_35")!],
    platforms: [{ platform: "android", available: false, code: "tool_missing", message }, { platform: "ios", available: true }],
  });
  setDevicesApi(mock);
  render(<DevicesPanel />);
  const user = await open(/Pixel 8/);
  mock.failNext("tool_missing");
  await user.click(await screen.findByRole("button", { name: "Home" }));
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent(`Couldn’t press home on Pixel 8. ${message}`);
});

it("drops a device the service no longer knows and reads the list again", async () => {
  const mock = createDevicesMock();
  setDevicesApi(mock);
  render(<DevicesPanel />);
  const user = await open(/Pixel 8/);
  mock.failNext("device_not_found");
  await user.click(await screen.findByRole("button", { name: "Home" }));
  expect(await screen.findByText("That device is no longer there.")).toBeVisible();
  expect(screen.queryByText("That device is gone. The list is up to date.")).toBeNull();
  await waitFor(() => expect(screen.queryByRole("tab", { name: "Pixel 8" })).toBeNull());
  const list = await screen.findByRole("list", { name: "Devices" });
  expect(within(list).queryByRole("button", { name: /Pixel 8/ })).toBeNull();
});

it("powers a device off and then offers nothing to do on it", async () => {
  const mock = createDevicesMock();
  setDevicesApi(mock);
  render(<DevicesPanel />);
  const user = await open(/Pixel 8/);
  await user.click(await screen.findByRole("button", { name: "Power off" }));
  expect(await screen.findByText("Start this device in its own tools to use the controls.")).toBeVisible();
  expect(mock.writes).toEqual(["android:Pixel_8_API_35:power_off"]);
});

it("escapes and cuts a hostile device name and message", async () => {
  const hostile = deviceFixtures().slice(0, 1).map((device) => ({ ...device, name: `<img src=x onerror=alert(1)>${"n".repeat(300)}` }));
  setDevicesApi(createDevicesMock({ devices: hostile, platforms: [{ platform: "ios", available: false, message: `<script>1</script>${"m".repeat(500)}` }] }));
  const { container } = render(<DevicesPanel />);
  await screen.findByRole("list", { name: "Devices" });
  expect(container.querySelector("img[src='x']")).toBeNull();
  expect(container.querySelector("script")).toBeNull();
  expect(container.textContent).not.toContain("n".repeat(120));
  expect(container.textContent).not.toContain("m".repeat(260));
});

it("never types a device id: a thread-chosen id outside the list cannot be reached", async () => {
  const mock = createDevicesMock();
  setDevicesApi(mock);
  render(<DevicesPanel />);
  await screen.findByRole("list", { name: "Devices" });
  expect(screen.queryByRole("textbox")).toBeNull();
});

it("guards against two clicks in the same tick: one write, even before the panel redraws", async () => {
  const mock = createDevicesMock({ delayMs: 20 });
  setDevicesApi(mock);
  render(<DevicesPanel />);
  await open(/Pixel 8/);
  const home = await screen.findByRole("button", { name: "Home" });
  act(() => { fireEvent.click(home); fireEvent.click(home); });
  await waitFor(() => expect(screen.getByRole("button", { name: "Home" })).toBeEnabled());
  expect(mock.writes).toEqual(["android:Pixel_8_API_35:button:home"]);
});

it("opens the setup hub on step 1 from Setup and tools, and on Agent access from the menu entry", async () => {
  setDevicesApi(createDevicesMock());
  setAgentApi(createAgentDeviceApiMock());
  const user = userEvent.setup();
  render(<DevicesPanel />);
  await user.click(await screen.findByRole("button", { name: "Devices menu" }));
  await user.click(await screen.findByRole("menuitem", { name: "Setup and tools…" }));
  expect(await screen.findByRole("radiogroup", { name: "Platform" })).toBeVisible();
  const header = document.querySelector<HTMLElement>(".dev-head-title")!;
  expect(within(header).getByText("Beta")).toBeVisible();
  expect(within(header).queryByText("Planned")).toBeNull();
  await user.click(screen.getAllByRole("button", { name: "Back to devices" })[0]!);
  await user.click(await screen.findByRole("button", { name: "Devices menu" }));
  const entry = await screen.findByRole("menuitem", { name: "Agent access…" });
  expect(entry).toBeEnabled();
  await user.click(entry);
  expect(await screen.findByRole("heading", { name: "Agent access" })).toBeVisible();
  expect(await screen.findByRole("switch", { name: "Let agents use devices" })).toBeVisible();
});

it("device-menu: draws its four entries, Tool versions opens the Tool versions page and All devices returns to the list", async () => {
  setDevicesApi(createDevicesMock());
  setDevicesPlannedApi(createDevicesPlannedMock());
  const user = userEvent.setup();
  render(<DevicesPanel />);
  await user.click(await screen.findByRole("button", { name: "Devices menu" }));
  const menu = await screen.findByRole("menu", { name: "Devices menu" });
  expect(within(menu).getAllByRole("menuitem").map((entry) => entry.textContent)).toEqual(["Setup and tools…", "Tool versions…", "Agent access…", "All devices"]);
  await user.click(within(menu).getByRole("menuitem", { name: "Tool versions…" }));
  expect(await screen.findByRole("heading", { name: "Tool versions" })).toBeVisible();
  const header = document.querySelector<HTMLElement>(".dev-head-title")!;
  expect(within(header).getByText("Beta")).toBeVisible();
  expect(within(header).queryByText("Planned")).toBeNull();
  expect(screen.queryByRole("list", { name: "Devices" })).toBeNull();
  await user.click(screen.getAllByRole("button", { name: "Back to devices" })[0]!);
  await user.click(await screen.findByRole("button", { name: /Pixel 8/ }));
  expect(await toolbar()).toBeVisible();
  expect(screen.queryByRole("list", { name: "Devices" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Devices menu" }));
  await user.click(await screen.findByRole("menuitem", { name: "All devices" }));
  expect(await screen.findByRole("list", { name: "Devices" })).toBeVisible();
  expect(screen.getByText("Nothing is selected until a row is chosen.")).toBeVisible();
  expect(screen.queryByRole("toolbar", { name: "Device controls" })).toBeNull();
});

it("device-panel-list-narrow: keeps a long name, the Pixel 8 row with Shut down and the state on a 320 px list", async () => {
  setViewportWidth(320);
  const long = "Pixel 9 Pro Fold API 35 large screen test";
  const devices = deviceFixtures().map((one) => (one.id === FOLD ? { ...one, name: long } : one.id === "android:Pixel_8_API_35" ? { ...one, state: "shutdown" as const } : one));
  setDevicesApi(createDevicesMock({ devices }));
  const { container } = render(<DevicesPanel />);
  const list = await screen.findByRole("list", { name: "Devices" });
  const rows = within(list).getAllByRole("listitem");
  expect(within(rows[0]!).getByText(long)).toBeVisible();
  expect(within(rows[0]!).getByText("Foldable")).toBeVisible();
  expect(within(rows[0]!).getByText("Running")).toBeVisible();
  const pixel8 = rows.find((row) => within(row).queryByText("Pixel 8"))!;
  expect(within(pixel8).getByText("Android 15")).toBeVisible();
  expect(within(pixel8).getByText("Shut down")).toBeVisible();
  expect(screen.getByText("Nothing is selected until a row is chosen.")).toBeVisible();
  expectNoInlineWidthPast(container, 320);
});

it("device-fold-narrow: offers Fold, Unfold and Hinge angle in a 320 px panel with the posture readout", async () => {
  setViewportWidth(320);
  setDevicesApi(createDevicesMock());
  const { container } = render(<DevicesPanel />);
  await open(/Pixel Fold/);
  const bar = await toolbar();
  expect(bar).toBeVisible();
  expect(within(bar).getByRole("button", { name: "Fold" })).toBeEnabled();
  expect(within(bar).getByRole("button", { name: "Hinge angle" })).toBeEnabled();
  expect(screen.getByText("Open · 180°")).toBeVisible();
  expectNoInlineWidthPast(container, 320);
});

it("device-fold-hinge-narrow: opens the hinge block at 320 px with the 1° and 179° ends and the Not reported readout", async () => {
  setViewportWidth(320);
  const mock = createDevicesMock();
  mock.setDevice({ ...deviceFixtures()[0]!, fold: { posture: null, hinge_angle: 130 } });
  setDevicesApi(mock);
  const { container } = render(<DevicesPanel />);
  const user = await open(/Pixel Fold/);
  expect(screen.getByText("Not reported · 130°")).toBeVisible();
  await user.click(await screen.findByRole("button", { name: "Hinge angle" }));
  const dialog = await screen.findByRole("dialog", { name: "Hinge angle" });
  expect(within(dialog).getByText("1°")).toBeVisible();
  expect(within(dialog).getByText("179°")).toBeVisible();
  expect(within(dialog).getByText("130°")).toBeVisible();
  for (const name of ["Set angle", "Closed", "Half open", "Open"]) expect(within(dialog).getByRole("button", { name })).toBeEnabled();
  expectNoInlineWidthPast(container, 320);
});

it("omits the stale disabled Device tools stub item from the active device tab menu", async () => {
  setDevicesApi(createDevicesMock());
  render(<DevicesPanel />);
  const user = await open(/Pixel 8/);
  await user.click(await screen.findByRole("button", { name: "Device tab menu" }));
  const menu = await screen.findByRole("menu", { name: "Device tab menu" });
  expect(within(menu).queryByRole("menuitem", { name: /Device tools/ })).toBeNull();
  expect(within(menu).getAllByRole("menuitem").map((entry) => entry.textContent)).toEqual([
    "Float over chat",
    "Rename",
    "Setup and tools…",
    "Agent access…",
    "Shut down",
  ]);
});

it("UX-512: restores focus to the subpage opener on header and footer Back to devices", async () => {
  const user = userEvent.setup();
  setDevicesApi(createDevicesMock({ devices: [] }));
  setDevicesPlannedApi(createDevicesPlannedMock());
  const view = render(<DevicesPanel />);
  const menuBtn = await screen.findByRole("button", { name: "Devices menu" });

  // Menu -> Tool versions -> footer Back to devices -> restores Devices menu.
  menuBtn.focus();
  await user.keyboard("{Enter}");
  await user.click(await screen.findByRole("menuitem", { name: "Tool versions…" }));
  const versionsBacks = await screen.findAllByRole("button", { name: "Back to devices" });
  expect(versionsBacks).toHaveLength(2);
  versionsBacks[1]!.focus();
  await user.keyboard("{Enter}");
  await waitFor(() => expect(screen.getByRole("button", { name: "Devices menu" })).toHaveFocus());

  // Menu -> Setup -> header Back to devices -> restores Devices menu.
  await user.keyboard("{Enter}");
  await user.click(await screen.findByRole("menuitem", { name: "Setup and tools…" }));
  const setupBacks = await screen.findAllByRole("button", { name: "Back to devices" });
  setupBacks[0]!.focus();
  await user.keyboard("{Enter}");
  await waitFor(() => expect(screen.getByRole("button", { name: "Devices menu" })).toHaveFocus());

  // Empty-state Setup button -> footer Back -> restores empty-state Setup button.
  const emptySetup = screen.getByRole("button", { name: "Setup and tools…" });
  emptySetup.focus();
  await user.keyboard("{Enter}");
  const footBack = (await screen.findAllByRole("button", { name: "Back to devices" }))[1]!;
  footBack.focus();
  await user.keyboard("{Enter}");
  await waitFor(() => expect(screen.getByRole("button", { name: "Setup and tools…" })).toHaveFocus());
  view.unmount();

  // Populated list: Menu -> Tool versions -> footer Back -> restores Devices menu.
  setDevicesApi(createDevicesMock());
  render(<DevicesPanel />);
  const popMenu = await screen.findByRole("button", { name: "Devices menu" });
  popMenu.focus();
  await user.keyboard("{Enter}");
  await user.click(await screen.findByRole("menuitem", { name: "Tool versions…" }));
  const popBack = (await screen.findAllByRole("button", { name: "Back to devices" }))[1]!;
  popBack.focus();
  await user.keyboard("{Enter}");
  await waitFor(() => expect(screen.getByRole("button", { name: "Devices menu" })).toHaveFocus());
});

it("UX-638: Devices menu trigger uses aria-haspopup and aria-expanded without aria-pressed across keyboard and pointer toggle", async () => {
  const user = userEvent.setup();
  setDevicesApi(createDevicesMock());
  setDevicesPlannedApi(createDevicesPlannedMock());
  render(<DevicesPanel />);
  const trigger = await screen.findByRole("button", { name: "Devices menu" });

  expect(trigger).toHaveAttribute("aria-haspopup", "menu");
  expect(trigger).toHaveAttribute("aria-expanded", "false");
  expect(trigger).not.toHaveAttribute("aria-pressed");

  trigger.focus();
  await user.keyboard("{Enter}");
  expect(await screen.findByRole("menu", { name: "Devices menu" })).toBeVisible();
  expect(trigger).toHaveAttribute("aria-expanded", "true");
  expect(trigger).not.toHaveAttribute("aria-pressed");

  await user.keyboard("{Escape}");
  await waitFor(() => expect(screen.queryByRole("menu", { name: "Devices menu" })).toBeNull());
  expect(trigger).toHaveAttribute("aria-expanded", "false");
  expect(trigger).not.toHaveAttribute("aria-pressed");
  expect(trigger).toHaveFocus();

  await user.keyboard(" ");
  expect(await screen.findByRole("menu", { name: "Devices menu" })).toBeVisible();
  expect(trigger).toHaveAttribute("aria-expanded", "true");
  await user.keyboard("{Escape}");
  await waitFor(() => expect(screen.queryByRole("menu", { name: "Devices menu" })).toBeNull());
  expect(trigger).toHaveFocus();

  await user.click(trigger);
  expect(await screen.findByRole("menu", { name: "Devices menu" })).toBeVisible();
  expect(trigger).toHaveAttribute("aria-expanded", "true");
  expect(trigger).not.toHaveAttribute("aria-pressed");

  await user.click(trigger);
  await waitFor(() => expect(screen.queryByRole("menu", { name: "Devices menu" })).toBeNull());
  expect(trigger).toHaveAttribute("aria-expanded", "false");
  expect(trigger).not.toHaveAttribute("aria-pressed");

  await user.click(trigger);
  expect(await screen.findByRole("menu", { name: "Devices menu" })).toBeVisible();
  expect(trigger).toHaveAttribute("aria-expanded", "true");
});
