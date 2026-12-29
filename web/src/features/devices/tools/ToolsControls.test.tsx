import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it } from "vitest";
import { createDeviceToolsApiMock, stateFixture } from "../../../../mock/devices";
import type { DeviceToolsState } from "../toolsApi";
import { setDeviceToolsApi } from "../toolsApi";
import { DeviceToolsDrawer, type ToolTab } from "./DeviceTools";
import { textStepName } from "./textSteps";

afterEach(() => { cleanup(); setDeviceToolsApi(null); });

const iphone = () => stateFixture("booted");
const pixel = () => stateFixture("booted", "android");

function renderDrawer(tab: ToolTab, platform: "android" | "ios" = "ios", state?: Partial<DeviceToolsState>) {
  const tools = createDeviceToolsApiMock({ platform, ...(state ? { state } : {}) });
  setDeviceToolsApi(tools);
  const view = render(
    <DeviceToolsDrawer
      device={platform === "ios" ? iphone() : pixel()}
      initialTab={tab}
      onClose={() => {}}
    />,
  );
  return { tools, view };
}

it("hides Reduce motion on an iPhone and never lists Bold text on Android", async () => {
  const ios = renderDrawer("appearance", "ios");
  expect(await screen.findByRole("switch", { name: "Increase contrast" })).toBeVisible();
  expect(screen.queryByRole("switch", { name: "Reduce motion" })).toBeNull();
  ios.view.unmount();
  setDeviceToolsApi(null);

  const android = renderDrawer("appearance", "android");
  expect(await screen.findByRole("switch", { name: "Reduce motion" })).toBeVisible();
  expect(screen.getByRole("switch", { name: "Increase contrast" })).toBeVisible();
  android.view.unmount();
  setDeviceToolsApi(null);

  renderDrawer("text", "android");
  expect(await screen.findByRole("group", { name: "Text size" })).toBeVisible();
  expect(screen.queryByRole("switch", { name: "Bold text" })).toBeNull();
});

it("hides every control the service did not list", async () => {
  renderDrawer("appearance", "ios", { controls: ["appearance"] });
  expect(await screen.findByRole("group", { name: "Appearance" })).toBeVisible();
  expect(screen.queryByRole("switch", { name: "Increase contrast" })).toBeNull();
  expect(screen.queryByRole("switch", { name: "Reduce motion" })).toBeNull();
});

it("sends one typed change for each Appearance press", async () => {
  const { tools } = renderDrawer("appearance");
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Dark" }));
  await waitFor(() => expect(tools.writes).toEqual([{ type: "appearance", mode: "dark" }]));
  await user.click(screen.getByRole("switch", { name: "Increase contrast" }));
  await waitFor(() => expect(tools.writes).toContainEqual({ type: "increase_contrast", on: true }));
  expect(tools.writes).toHaveLength(2);
});

it("sends Reduce motion on Android", async () => {
  const { tools } = renderDrawer("appearance", "android");
  const user = userEvent.setup();
  await user.click(await screen.findByRole("switch", { name: "Reduce motion" }));
  await waitFor(() => expect(tools.writes).toEqual([{ type: "reduce_motion", on: true }]));
});

it("steps text with −, Default and + and sends the step each time", async () => {
  const { tools } = renderDrawer("text", "android");
  expect(await screen.findByText("Large · step 4 of 12")).toBeVisible();
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Larger" }));
  await waitFor(() => expect(screen.getByText("Larger · step 5 of 12")).toBeVisible());
  await user.click(screen.getByRole("button", { name: "Default" }));
  await waitFor(() => expect(screen.getByText("Default · step 3 of 12")).toBeVisible());
  await user.click(screen.getByRole("button", { name: "Smaller" }));
  await waitFor(() => expect(screen.getByText("Small · step 2 of 12")).toBeVisible());
  expect(tools.writes).toEqual([
    { type: "text_size", step: 5 },
    { type: "text_size", step: 3 },
    { type: "text_size", step: 2 },
  ]);
});

it("steps iOS text with Default at step 4, Large (Default)", async () => {
  const { tools } = renderDrawer("text", "ios");
  expect(await screen.findByText("Large (Default) · step 4 of 12")).toBeVisible();
  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Smaller" }));
  await waitFor(() => expect(screen.getByText("Medium · step 3 of 12")).toBeVisible());
  await user.click(screen.getByRole("button", { name: "Default" }));
  await waitFor(() => expect(screen.getByText("Large (Default) · step 4 of 12")).toBeVisible());
  expect(tools.writes).toEqual([
    { type: "text_size", step: 3 },
    { type: "text_size", step: 4 },
  ]);
});

it("draws every iOS step name 1 to 12 with no repeated-size note", async () => {
  for (let step = 1; step <= 12; step += 1) {
    const { view } = renderDrawer("text", "ios", { text: { step, name: "ignored", bold: null } });
    expect(await screen.findByText(`${textStepName(step, "ios")} · step ${step} of 12`)).toBeVisible();
    expect(screen.queryByText(/Same size as step/)).toBeNull();
    view.unmount();
    setDeviceToolsApi(null);
  }
});

it("shows visible Latitude and Longitude labels and explains choosing None for manual entry", async () => {
  renderDrawer("location", "ios", {
    location: { place: "London", latitude: null, longitude: null, places: ["Cupertino", "London"] },
  });
  expect(await screen.findByText("Latitude")).toBeVisible();
  expect(screen.getByText("Longitude")).toBeVisible();
  expect(screen.getByText("Choose None in Place to enter coordinates.")).toBeVisible();
  const lat = screen.getByLabelText("Latitude");
  const lng = screen.getByLabelText("Longitude");
  expect(lat).toBeDisabled();
  expect(lng).toBeDisabled();

  const user = userEvent.setup();
  await user.click(screen.getByRole("button", { name: "Place" }));
  await user.click(screen.getByRole("option", { name: "None" }));
  await waitFor(() => expect(lat).toBeEnabled());
  expect(lng).toBeEnabled();
  expect(screen.queryByText("Choose None in Place to enter coordinates.")).toBeNull();
  await user.type(lat, "91");
  await user.type(lng, "0");
  expect(screen.getByRole("button", { name: "Set" })).toBeDisabled();
});

it("shows the location empty state with both fields empty and Set disabled", async () => {
  renderDrawer("location", "ios", {
    location: { place: null, latitude: null, longitude: null, places: ["Cupertino", "London"] },
  });
  const place = await screen.findByRole("button", { name: "Place" });
  expect(place).toHaveTextContent("None");
  expect(screen.getByRole("textbox", { name: "Latitude" })).toHaveValue("");
  expect(screen.getByRole("textbox", { name: "Longitude" })).toHaveValue("");
  expect(screen.getByText("Unknown")).toBeVisible();
  expect(screen.getByRole("button", { name: "Set" })).toBeDisabled();
});

it("sets a preset place and typed coordinates as one change each", async () => {
  const { tools } = renderDrawer("location");
  const user = userEvent.setup();
  const place = await screen.findByRole("button", { name: "Place" });
  await user.click(place);
  await user.click(screen.getByRole("option", { name: "Tokyo" }));
  await waitFor(() => expect(tools.writes).toContainEqual({ type: "location", place: "Tokyo" }));
  await user.click(place);
  await user.click(screen.getByRole("option", { name: "None" }));
  await waitFor(() => expect(tools.writes).toContainEqual({ type: "location", place: null }));
  await user.type(screen.getByRole("textbox", { name: "Latitude" }), "52.52");
  await user.type(screen.getByRole("textbox", { name: "Longitude" }), "13.405");
  await user.click(screen.getByRole("button", { name: "Set" }));
  await waitFor(() => expect(tools.writes).toContainEqual({ type: "location", place: null, latitude: 52.52, longitude: 13.405 }));
});

it("shows the service's sentence, and re-enables the controls, when Android cannot clear the place", async () => {
  const tools = createDeviceToolsApiMock({ platform: "android" });
  tools.failNextWrite("action_unsupported");
  setDeviceToolsApi(tools);
  render(<DeviceToolsDrawer device={pixel()} initialTab="location" onClose={() => {}} />);
  const user = userEvent.setup();
  const place = await screen.findByRole("button", { name: "Place" });
  await user.click(place);
  await user.click(screen.getByRole("option", { name: "None" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("This device cannot do that.");
  expect(screen.getByRole("button", { name: "Place" })).toBeEnabled();
});

it("draws Unknown for every unreadable field, with usable controls and the permissions help line", async () => {
  const appearance = renderDrawer("appearance", "android", {
    appearance: { mode: null, increase_contrast: null, reduce_motion: null },
    permissions: [{ id: "camera", name: "Camera", app: "com.acme.orders", asked_once: null, decision: null }],
  });
  expect(await screen.findByRole("button", { name: "Light" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Dark" })).toBeEnabled();
  expect(screen.getByRole("switch", { name: "Increase contrast" })).toBeEnabled();
  expect(screen.getByRole("switch", { name: "Reduce motion" })).toBeEnabled();
  expect(screen.getAllByText("Unknown").length).toBeGreaterThanOrEqual(3);
  appearance.view.unmount();

  setDeviceToolsApi(null);
  renderDrawer("permissions", "ios", {
    permissions: [{ id: "photos", name: "Photos", app: "com.acme.orders", asked_once: null, decision: null }],
  });
  expect(await screen.findByText("com.acme.orders · Unknown")).toBeVisible();
  expect(screen.getByText("Orbyn can’t read these back from the device.")).toBeVisible();
  for (const name of ["Ask", "Allow", "Deny"]) {
    const button = screen.getByRole("button", { name });
    expect(button).toBeEnabled();
    expect(button).not.toHaveAttribute("aria-pressed", "true");
  }
});

it("sends Ask, Allow and Deny as reset, grant and revoke with the row's app", async () => {
  const { tools } = renderDrawer("permissions");
  const user = userEvent.setup();
  const row = await screen.findByRole("group", { name: "Photos" });
  await user.click(within(row).getByRole("button", { name: "Allow" }));
  await waitFor(() => expect(tools.writes).toContainEqual({ type: "permission", app: "com.acme.orders", id: "photos", decision: "grant" }));
  await user.click(within(row).getByRole("button", { name: "Deny" }));
  await waitFor(() => expect(tools.writes).toContainEqual({ type: "permission", app: "com.acme.orders", id: "photos", decision: "revoke" }));
  await user.click(within(row).getByRole("button", { name: "Ask" }));
  await waitFor(() => expect(tools.writes).toContainEqual({ type: "permission", app: "com.acme.orders", id: "photos", decision: "reset" }));
});

const ERRORS = [
  ["device_busy", "Another action is running on this device."],
  ["device_not_booted", "Start the device first."],
  ["action_unsupported", "This device cannot do that."],
  ["invalid_action", "That action is not valid."],
  ["tool_failed", "The device tool could not do that. Try again."],
  ["tool_timeout", "The device did not answer in time."],
  ["device_not_found", "That device is no longer there."],
  ["tool_output_too_large", "The device sent more than Orbyn can read."],
] as const;

it("shows each service sentence verbatim in one alert and re-enables the controls", async () => {
  for (const [code, sentence] of ERRORS) {
    const tools = createDeviceToolsApiMock();
    tools.failNextWrite(code);
    setDeviceToolsApi(tools);
    const view = render(<DeviceToolsDrawer device={iphone()} onClose={() => {}} />);
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "Dark" }));
    const alerts = await screen.findAllByRole("alert");
    expect(alerts).toHaveLength(1);
    expect(alerts[0]).toHaveTextContent(sentence);
    expect(screen.getByRole("button", { name: "Dark" })).toBeEnabled();
    view.unmount();
    setDeviceToolsApi(null);
  }
});
