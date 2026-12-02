import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { ApiFailure } from "../../api/client";
import { PIXEL_PNG, createDevicesMock } from "../../../mock/devices";
import { DevicesPanel } from "./DevicesPanel";
import { DeviceView } from "./DeviceView";
import { setDevicesApi } from "./api";
import type { ActionResult, Device, DeviceAction, DevicesApi } from "./contract";
import { setDevicesPlannedApi } from "./planned";

const PIXEL: Device = {
  id: "android:Pixel_8_API_35",
  name: "Pixel 8",
  platform: "android",
  state: "booted",
  version: "15",
  foldable: false,
  orientation: "portrait",
};

afterEach(() => { setDevicesApi(null); setDevicesPlannedApi(null); vi.restoreAllMocks(); });

/** An Android device whose detail lists touch and typing, so the live screen and its type field are drawn. */
function install(act?: (action: DeviceAction) => Promise<ActionResult>) {
  const calls: DeviceAction[] = [];
  const api: DevicesApi = {
    list: async () => ({ devices: [PIXEL], platforms: [] }),
    detail: async () => ({ ...PIXEL, actions: ["screenshot", "frame", "tap", "swipe", "type_text", "power_off"] }),
    act: async (_id, action) => {
      calls.push(action);
      return act ? act(action) : { ok: true, device: PIXEL, image: PIXEL_PNG };
    },
    tools: async () => ({ tools: [], checked_at: "2026-11-08T10:00:00Z" }),
    installAgentDevice: async () => ({ state: "done" as const }),
    start: async () => { throw new Error("not used"); },
    restart: async () => { throw new Error("not used"); },
  };
  setDevicesApi(api);
  return calls;
}

async function renderLive() {
  render(<DeviceView device={PIXEL} onChanged={() => {}} onGone={() => {}} onRestart={() => {}} />);
  const image = await screen.findByRole("img", { name: "Live screen of Pixel 8" });
  const live = screen.getByLabelText("Live screen");
  vi.spyOn(live, "getBoundingClientRect").mockReturnValue({ x: 0, y: 0, left: 0, top: 0, right: 400, bottom: 800, width: 400, height: 800, toJSON: () => ({}) });
  return { image, live };
}

async function openTypeField() {
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Type text" }));
  const field = await screen.findByRole("textbox", { name: "Text to type" });
  return { user, field };
}

it("draws the Android touch frame: a tap and a swipe land on the live screen as fractions with a touch ring", async () => {
  const calls = install();
  const { live } = await renderLive();
  expect(screen.queryByText("Live screen · Planned")).toBeNull();

  fireEvent.pointerDown(live, { pointerId: 1, button: 0, clientX: 100, clientY: 560 });
  expect(live.querySelector<HTMLElement>(".dev-touch-ring")).toHaveStyle({ left: "25%", top: "70%" });
  fireEvent.pointerUp(live, { pointerId: 1, button: 0, clientX: 100, clientY: 560 });
  await waitFor(() => expect(calls.filter((call) => call.type === "tap")).toEqual([{ type: "tap", x: 0.25, y: 0.7 }]));

  fireEvent.pointerDown(live, { pointerId: 2, button: 0, clientX: 200, clientY: 640 });
  fireEvent.pointerUp(live, { pointerId: 2, button: 0, clientX: 200, clientY: 160 });
  await waitFor(() => expect(calls.filter((call) => call.type === "swipe")).toHaveLength(1));
  expect(calls.find((call) => call.type === "swipe")).toMatchObject({ type: "swipe", x1: 0.5, y1: 0.8, x2: 0.5, y2: 0.2 });
  expect(screen.queryByRole("alert")).toBeNull();
});

it("draws the Android type frame: the field under the device, the typed text, Send, and the field cleared once sent", async () => {
  const calls = install();
  await renderLive();
  expect(screen.getByText("Record · Planned")).toBeVisible();
  const { user, field } = await openTypeField();
  expect(field).toHaveAttribute("placeholder", "Text to type");
  const send = screen.getByRole("button", { name: "Send" });

  await user.type(field, "hi@orbyn.dev");
  expect(field).toHaveValue("hi@orbyn.dev");
  await user.click(send);
  await waitFor(() => expect(calls.filter((call) => call.type === "type_text")).toEqual([{ type: "type_text", text: "hi@orbyn.dev" }]));
  await waitFor(() => expect(field).toHaveValue(""));
  expect(screen.queryByRole("alert")).toBeNull();
});

it("draws the Android type-refused frame for text the client refuses, and sends nothing", async () => {
  const calls = install();
  await renderLive();
  const { user, field } = await openTypeField();

  await user.type(field, "héllo");
  await user.click(screen.getByRole("button", { name: "Send" }));
  expect(await screen.findByRole("alert")).toHaveTextContent(
    "Couldn’t type on Pixel 8. Only letters, digits, space and . , _ - @ : / + = can be typed on a device.",
  );
  expect(field).toHaveValue("héllo");
  expect(calls.filter((call) => call.type === "type_text")).toEqual([]);
});

it("draws the Android type-refused frame for text the service refuses, keeping the typed text", async () => {
  install(async (action) => {
    if (action.type === "type_text") throw new ApiFailure("invalid_action", "The device refused that text.", 400);
    return { ok: true, device: PIXEL, image: PIXEL_PNG };
  });
  await renderLive();
  const { user, field } = await openTypeField();

  await user.type(field, "hello");
  await user.click(screen.getByRole("button", { name: "Send" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t type on Pixel 8. The device refused that text.");
  expect(field).toHaveValue("hello");
});

it("draws the fold working state: the status sentence and every control disabled while Fold is pending", async () => {
  const mock = createDevicesMock();
  let release!: () => void;
  const gate = new Promise<void>((resolve) => { release = resolve; });
  const act = mock.act.bind(mock);
  // The Fold write answers only when the test releases it, so the pending state does not depend on a timer.
  mock.act = async (id, action) => {
    if (action.type === "fold") await gate;
    return act(id, action);
  };
  setDevicesApi(mock);
  render(<DevicesPanel />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: /Pixel Fold/ }));
  const bar = await screen.findByRole("toolbar", { name: "Device controls" });
  expect(screen.queryByText("Working on Pixel Fold…")).toBeNull();

  await user.click(within(bar).getByRole("button", { name: "Fold" }));
  expect(screen.getByText("Working on Pixel Fold…")).toBeVisible();
  for (const name of ["Fold", "Hinge angle", "Back", "Home", "Recents", "Rotate", "Screenshot", "Power off"]) {
    const button = within(bar).queryByRole("button", { name });
    if (button) expect(button, name).toBeDisabled();
  }
  expect(within(bar).getByRole("button", { name: "Fold" })).toBeDisabled();
  expect(within(bar).getByRole("button", { name: "Hinge angle" })).toBeDisabled();
  release();
  await waitFor(() => expect(screen.queryByText("Working on Pixel Fold…")).toBeNull());
  expect(await screen.findByText("Closed · 0°")).toBeVisible();
});
