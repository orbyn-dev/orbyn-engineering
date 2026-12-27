import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { createDeviceToolsApiMock, stateFixture } from "../../../../mock/devices";
import type { DeviceToolsState } from "../toolsApi";
import { setDeviceToolsApi } from "../toolsApi";
import { DeviceToolsDrawer } from "./DeviceTools";

afterEach(() => { cleanup(); setDeviceToolsApi(null); vi.unstubAllGlobals(); });

const iphone = () => stateFixture("booted");
const pixel = () => stateFixture("booted", "android");

function renderPush(platform: "android" | "ios" = "ios", state?: Partial<DeviceToolsState>) {
  const tools = createDeviceToolsApiMock({ platform, ...(state ? { state } : {}) });
  setDeviceToolsApi(tools);
  const view = render(
    <DeviceToolsDrawer
      device={platform === "ios" ? iphone() : pixel()}
      initialTab="push"
      onClose={() => {}}
    />,
  );
  return { tools, view };
}

it("counts the payload under the editor and disables Send past 4,000", async () => {
  renderPush();
  const payload = await screen.findByRole("textbox", { name: "Notification payload" });
  expect(screen.getByText(/^\d+ \/ 4,000$/)).toBeVisible();
  expect(screen.getByRole("button", { name: "Send" })).toBeEnabled();
  const user = userEvent.setup();
  await user.clear(payload);
  await user.paste("a".repeat(4_001));
  await waitFor(() => expect(screen.getByText("4001 / 4,000")).toBeVisible());
  expect(screen.getByText("4001 / 4,000")).toHaveClass("dt-counter-over");
  expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
});

it("shows only the installed apps and a disabled select when there are none", async () => {
  const { tools, view } = renderPush();
  const user = userEvent.setup();
  const app = await screen.findByRole("button", { name: "App" });
  expect(app).toHaveTextContent("com.acme.orders");
  await user.click(app);
  expect(screen.getByRole("option", { name: "com.acme.orders" })).toBeVisible();
  expect(screen.getByRole("option", { name: "com.orbyn.preview" })).toBeVisible();
  await user.keyboard("{Escape}");
  expect(tools.readState().push.apps).toEqual(["com.acme.orders", "com.orbyn.preview"]);
  view.unmount();
  setDeviceToolsApi(null);

  renderPush("ios", { push: { apps: [] } });
  const emptyApp = await screen.findByRole("button", { name: "App" });
  expect(emptyApp).toBeDisabled();
  expect(emptyApp).toHaveTextContent("No apps installed");
  expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
});

it("sends the payload to the selected app and says Sent. in green", async () => {
  const { tools } = renderPush();
  const payload = await screen.findByRole("textbox", { name: "Notification payload" });
  const user = userEvent.setup();
  await user.clear(payload);
  await user.paste('{"aps":{"alert":"Hello"}}');
  await user.click(screen.getByRole("button", { name: "Send" }));
  expect(await screen.findByText("Sent.")).toHaveClass("dt-ok");
  expect(tools.pushes).toEqual([{ app: "com.acme.orders", payload: '{"aps":{"alert":"Hello"}}' }]);
});

it("shows the fixed refusal for a not-ok answer and never the raw reason", async () => {
  const { tools } = renderPush();
  tools.nextPush({ ok: false, reason: "raw tool output" });
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Send" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("The simulator did not accept the notification.");
  expect(screen.queryByText("raw tool output")).toBeNull();
});

it("refuses a payload that is not an object with an aps object before sending", async () => {
  const { tools } = renderPush();
  const payload = await screen.findByRole("textbox", { name: "Notification payload" });
  const user = userEvent.setup();
  for (const text of ['{"hello":"world"}', "[]", "not json", '{"aps": "no"}']) {
    await user.clear(payload);
    await user.paste(text);
    await user.click(screen.getByRole("button", { name: "Send" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("The payload must be a JSON object with an aps object.");
  }
  expect(tools.pushes).toEqual([]);
});

it("shows a push timeout as the service sentence and re-enables Send", async () => {
  const { tools } = renderPush();
  tools.failNextPush("tool_timeout");
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Send" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("The device did not answer in time.");
  expect(screen.getByRole("button", { name: "Send" })).toBeEnabled();
});

it("says push is not available on Android and offers nothing to send", async () => {
  renderPush("android");
  expect(await screen.findByText("Not available on Android")).toBeVisible();
  expect(screen.getByText("Sending a test notification to the app")).toBeVisible();
  expect(screen.queryByRole("textbox", { name: "Notification payload" })).toBeNull();
  expect(screen.getByRole("button", { name: "Send" })).toBeDisabled();
  const app = screen.getByRole("button", { name: "App" });
  expect(app).toBeDisabled();
  expect(app).toHaveTextContent("No apps installed");
});

it("hides the push editor and explains the desktop requirement where there is no person key", async () => {
  vi.stubGlobal("__ORBYN_PREVIEWS__", false);
  const { tools, view } = renderPush();
  expect(await screen.findByText("Not seen on a real device yet")).toBeVisible();
  expect(screen.getByText("Sending test notifications requires the desktop app.")).toBeVisible();
  expect(screen.queryByRole("textbox", { name: "Notification payload" })).toBeNull();
  expect(screen.queryByRole("button", { name: "App" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Send" })).toBeNull();
  expect(tools.pushes).toEqual([]);
  view.unmount();
  setDeviceToolsApi(null);

  renderPush("ios", { controls: ["appearance"] });
  expect(await screen.findByText("Push is not available for this device.")).toBeVisible();
  expect(screen.queryByText("Sending test notifications requires the desktop app.")).toBeNull();
});
