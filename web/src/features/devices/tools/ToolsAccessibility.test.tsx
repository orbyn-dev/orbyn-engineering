import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { createDeviceToolsApiMock, stateFixture } from "../../../../mock/devices";
import { setDeviceToolsApi, type DeviceElements } from "../toolsApi";
import { DeviceToolsDrawer } from "./DeviceTools";

afterEach(() => {
  cleanup();
  setDeviceToolsApi(null);
  vi.unstubAllGlobals();
});

const pixel = () => stateFixture("booted", "android");
const iphone = () => stateFixture("booted");

async function openElements(platform: "android" | "ios" = "android") {
  const tools = createDeviceToolsApiMock({ platform });
  setDeviceToolsApi(tools);
  const view = render(
    <DeviceToolsDrawer device={platform === "android" ? pixel() : iphone()} initialTab="accessibility" onClose={() => {}} />,
  );
  const drawer = await screen.findByRole("region", { name: "Device tools" });
  // The drawer reads its tools state first; the pane draws once that answered.
  await within(drawer).findByText(platform === "android" ? "Elements on screen" : "Show elements");
  return { tools, drawer, view };
}

const readScreen = (drawer: HTMLElement) => within(drawer).getByRole("button", { name: "Read screen" });
const readAgain = (drawer: HTMLElement) => within(drawer).getByRole("button", { name: "Read again" });

it("device-tools-accessibility-elements: lists each labelled element with its role and box, and nothing reads by itself", async () => {
  const { tools, drawer } = await openElements();
  expect(await within(drawer).findByText("Elements on screen")).toBeVisible();
  expect(within(drawer).getByText("Not read yet")).toBeVisible();
  expect(within(drawer).queryByRole("button", { name: "Read again" })).toBeNull();
  expect(within(drawer).queryByRole("switch")).toBeNull();
  expect(tools.elementReads).toEqual([]);

  const user = userEvent.setup();
  await user.click(readScreen(drawer));
  expect(await within(drawer).findByText("6 elements on the screen now")).toBeVisible();
  const rows = within(drawer).getAllByRole("listitem");
  expect(rows.map((row) => row.textContent)).toEqual([
    "Sign inButton · 192 × 32 · at 48, 520",
    "EmailEditText · 192 × 40 · at 48, 300",
    "[hidden: password field]EditText · 192 × 40 · at 48, 352",
    "Forgot password?TextView · 120 × 20 · at 48, 404",
    "BackImageButton · 40 × 40 · at 8, 56",
    "Create accountButton · 192 × 32 · at 48, 568",
  ]);
  expect(readAgain(drawer)).toBeEnabled();
  expect(within(drawer).queryByRole("button", { name: "Read screen" })).toBeNull();
  expect(tools.elementReads).toEqual([pixel().id]);
});

it("device-tools-accessibility-loading: says Reading the screen…, disables Read again and dims the earlier list", async () => {
  const { tools, drawer } = await openElements();
  const user = userEvent.setup();
  await user.click(readScreen(drawer));
  expect(await within(drawer).findByText("6 elements on the screen now")).toBeVisible();

  const release = tools.holdNextElements();
  await user.click(readAgain(drawer));
  expect(await within(drawer).findByText("Reading the screen…")).toBeVisible();
  expect(within(drawer).getByText("Asking the device what it shows")).toBeVisible();
  expect(within(drawer).getByText("Read in progress")).toBeVisible();
  expect(readAgain(drawer)).toBeDisabled();
  expect(within(drawer).getAllByRole("listitem")).toHaveLength(6);
  expect(drawer.querySelector(".dt-elements-dim")).not.toBeNull();

  release();
  await waitFor(() => expect(within(drawer).queryByText("Reading the screen…")).toBeNull());
  expect(drawer.querySelector(".dt-elements-dim")).toBeNull();
  expect(readAgain(drawer)).toBeEnabled();
});

it("device-tools-accessibility-empty: an empty list is one muted line, not an error", async () => {
  const { tools, drawer } = await openElements();
  tools.setElements({ elements: [], truncated: false });
  await userEvent.setup().click(readScreen(drawer));
  expect(await within(drawer).findByText("Nothing on the screen has a label.")).toBeVisible();
  expect(within(drawer).getByText("0 elements on the screen now")).toBeVisible();
  expect(readAgain(drawer)).toBeEnabled();
  expect(within(drawer).queryByRole("alert")).toBeNull();
  expect(within(drawer).queryAllByRole("listitem")).toHaveLength(0);
});

it("device-tools-accessibility-truncated: names the 500 cap in the header and ends with the muted line", async () => {
  const { tools, drawer } = await openElements();
  const one = { label: "Item", role: "TextView", bounds: { left: 0, top: 0, right: 10, bottom: 10 } };
  const full: DeviceElements = { elements: Array.from({ length: 500 }, () => ({ ...one })), truncated: true };
  tools.setElements(full);
  await userEvent.setup().click(readScreen(drawer));
  expect(await within(drawer).findByText("500 elements, more were on the screen")).toBeVisible();
  expect(within(drawer).getAllByRole("listitem")).toHaveLength(500);
  expect(within(drawer).getByText("Showing the first 500 elements.")).toBeVisible();
});

it.each([
  ["device-tools-accessibility-error-refused", "tool_failed", "The device tool could not do that. Try again."],
  ["device-tools-accessibility-error-refused (timeout)", "tool_timeout", "The device did not answer in time."],
  ["device-tools-accessibility-error-refused (too large)", "tool_output_too_large", "The device sent more than Orbyn can read."],
  ["device-tools-accessibility-error-refused (not found)", "device_not_found", "That device is no longer there."],
  ["device-tools-accessibility-error-adb", "tool_missing", "Android tools were not found. Install Android platform-tools and the emulator."],
  ["device-tools-accessibility-error-not-ready", "device_not_booted", "Start the device first."],
])("%s: draws the service's sentence in red under the header and keeps Read screen on until a read succeeds (%s)", async (_frame, code, sentence) => {
  const { tools, drawer } = await openElements();
  tools.failNextElements(code);
  const user = userEvent.setup();
  await user.click(readScreen(drawer));
  const alert = await within(drawer).findByRole("alert");
  expect(alert).toHaveTextContent(sentence);
  expect(alert).toHaveClass("dt-error");
  expect(within(drawer).getByText("Could not read the screen")).toBeVisible();
  expect(readScreen(drawer)).toBeEnabled();
  expect(tools.elementReads).toHaveLength(1);

  // The device is started or the tool installed: pressing again reads, and the red line goes.
  await user.click(readScreen(drawer));
  expect(await within(drawer).findByText("6 elements on the screen now")).toBeVisible();
  expect(readAgain(drawer)).toBeEnabled();
  expect(within(drawer).queryByRole("alert")).toBeNull();
});

it("device-tools-accessibility-ios: one disabled Show elements row with an Unavailable chip and its reason, and no service call", async () => {
  const { tools, drawer } = await openElements("ios");
  expect(await within(drawer).findByText("Show elements")).toBeVisible();
  expect(within(drawer).getByText("iOS has no command that reads the element tree.")).toBeVisible();
  expect(within(drawer).getByText("Unavailable")).toBeVisible();
  const toggle = within(drawer).getByRole("switch", { name: "Show elements" });
  expect(toggle).toBeDisabled();
  expect(toggle).toHaveAttribute("aria-checked", "false");
  expect(within(drawer).queryByRole("button", { name: "Read screen" })).toBeNull();
  expect(within(drawer).queryByRole("button", { name: "Read again" })).toBeNull();
  expect(within(drawer).queryByRole("list")).toBeNull();
  fireEvent.click(toggle);
  expect(tools.elementReads).toEqual([]);
});

it("device-tools-accessibility-elements: reads once per click and ignores a press while a read is out", async () => {
  const { tools, drawer } = await openElements();
  const release = tools.holdNextElements();
  const button = readScreen(drawer);
  fireEvent.click(button);
  fireEvent.click(button);
  expect(tools.elementReads).toHaveLength(1);
  release();
  expect(await within(drawer).findByText("6 elements on the screen now")).toBeVisible();
  fireEvent.click(readAgain(drawer));
  await waitFor(() => expect(tools.elementReads).toHaveLength(2));
});

it("device-tools-accessibility-elements: a new device drops the old list, resets to Read screen and reads only when pressed", async () => {
  const { tools, drawer, view } = await openElements();
  await userEvent.setup().click(readScreen(drawer));
  expect(await within(drawer).findByText("6 elements on the screen now")).toBeVisible();
  const other = { ...pixel(), id: "android:Tablet", name: "Tablet" };
  view.rerender(<DeviceToolsDrawer device={other} initialTab="accessibility" onClose={() => {}} />);
  expect(await within(drawer).findByText("Not read yet")).toBeVisible();
  expect(readScreen(drawer)).toBeEnabled();
  expect(within(drawer).queryByRole("button", { name: "Read again" })).toBeNull();
  expect(within(drawer).queryAllByRole("listitem")).toHaveLength(0);
  expect(tools.elementReads).toEqual([pixel().id]);
});
