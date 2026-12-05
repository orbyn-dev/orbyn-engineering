import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { DevicesToolsPreview } from "./DevicesToolsPreview";
import { agentApi, setAgentApi } from "./agentApi";
import { setDevicesApi } from "./api";
import { setDevicesPlannedApi } from "./planned";
import { setDeviceToolsApi } from "./toolsApi";
import type { AgentDeviceApiMock } from "../../../mock/agentDeviceApi";

afterEach(() => {
  setDevicesApi(null);
  setDevicesPlannedApi(null);
  setDeviceToolsApi(null);
  setAgentApi(null);
  vi.unstubAllGlobals();
});

it("draws the appearance drawer over the built device panel", async () => {
  render(<DevicesToolsPreview frame="device-tools-appearance" />);
  const drawer = await screen.findByRole("region", { name: "Device tools" });
  expect(within(drawer).getByRole("tab", { name: "Appearance" })).toHaveAttribute("aria-selected", "true");
  expect(await within(drawer).findByRole("group", { name: "Appearance" })).toBeVisible();
  expect(within(drawer).getAllByText("Light").length).toBeGreaterThan(0);
  expect(screen.getAllByText("iPhone 16").length).toBeGreaterThan(0);
  expect(screen.getAllByText("Running").length).toBeGreaterThan(0);
});

it("draws the push frame on Android with Send disabled", async () => {
  render(<DevicesToolsPreview frame="device-tools-push-android" />);
  const drawer = await screen.findByRole("region", { name: "Device tools" });
  expect(await within(drawer).findByText("Not available on Android")).toBeVisible();
  expect(within(drawer).getByRole("button", { name: "Send" })).toBeDisabled();
  expect(screen.getAllByText("Pixel 8").length).toBeGreaterThan(0);
});

it("draws the unavailable note for an older service with no tools route", async () => {
  render(<DevicesToolsPreview frame="device-tools-unavailable" />);
  const drawer = await screen.findByRole("region", { name: "Device tools" });
  expect(await within(drawer).findByText(/Device tools are Planned/)).toBeVisible();
  expect(within(drawer).queryByRole("switch")).toBeNull();
});

it("draws the Android elements frames, each answering the seeded read only when Read again is pressed", async () => {
  const user = userEvent.setup();
  const frames: [string, string][] = [
    ["device-tools-accessibility-elements", "6 elements on the screen now"],
    ["device-tools-accessibility-empty", "Nothing on the screen has a label."],
    ["device-tools-accessibility-truncated", "Showing the first 500 elements."],
    ["device-tools-accessibility-error-refused", "The device tool could not do that. Try again."],
    ["device-tools-accessibility-error-adb", "Android tools were not found. Install Android platform-tools and the emulator."],
    ["device-tools-accessibility-error-not-ready", "Start the device first."],
    ["device-tools-accessibility-loading", "Reading the screen…"],
  ];
  for (const [frame, text] of frames) {
    const view = render(<DevicesToolsPreview frame={frame} />);
    const drawer = await screen.findByRole("region", { name: "Device tools" });
    expect(await within(drawer).findByText("Not read yet")).toBeVisible();
    await user.click(within(drawer).getByRole("button", { name: "Read again" }));
    expect(await within(drawer).findByText(text)).toBeVisible();
    view.unmount();
  }
});

it("draws the platform table as its own panel", async () => {
  render(<DevicesToolsPreview frame="device-tools-platforms" />);
  expect(await screen.findByRole("heading", { name: "Device tools by platform" })).toBeVisible();
  expect(screen.getByText("Hardware keys")).toBeVisible();
  expect(screen.queryByRole("region", { name: "Device tools" })).toBeNull();
});

it("draws the waiting permission card with the thread header saying Waiting for you", async () => {
  render(<DevicesToolsPreview frame="device-agent-permission" />);
  expect(await screen.findByText("Waiting for you")).toBeVisible();
  expect(await screen.findByText("Claude Code")).toBeVisible();
  expect(screen.getByText(/use the/)).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Deny" })).toBeVisible();
  expect(screen.getByPlaceholderText("Type a reply to decline with feedback")).toBeVisible();
});

it("draws the lead's answer, the granted chip and the revoked chip state", async () => {
  const lead = render(<DevicesToolsPreview frame="device-agent-permission-lead" />);
  expect(await screen.findByText(/Lead allowed/)).toBeVisible();
  expect(screen.getByText("Autopilot Full")).toBeVisible();
  expect(screen.getByText("Agent access is on")).toBeVisible();
  lead.unmount();

  render(<DevicesToolsPreview frame="device-agent-permission-granted" />);
  const chip = await screen.findByRole("button", { name: "Device" });
  expect(chip).toHaveAttribute("title", "Claude Code · this thread");
  expect(screen.queryByText("Waiting for you")).toBeNull();
});

it("draws the revoked state without the chip and with the agent's plain message", async () => {
  render(<DevicesToolsPreview frame="device-agent-permission-revoked" />);
  expect(await screen.findByText("Access to devices was turned off")).toBeVisible();
  expect(screen.getByText("I lost access to the device, so I cannot take a screenshot. Turn on Agent access in the Devices tab ⋯ › Agent access if you want me to continue.")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Device" })).toBeNull();
});

it("draws agent access off with the failed call and no ask", async () => {
  render(<DevicesToolsPreview frame="device-agent-off" />);
  expect(await screen.findByText("Agent access is off")).toBeVisible();
  expect(screen.getByText("Devices are off for agents, so I cannot open the simulator. Turn on Agent access in the Devices tab ⋯ › Agent access, or open the device yourself and I will read screenshots you attach.")).toBeVisible();
  expect(screen.queryByRole("button", { name: "Allow once" })).toBeNull();
  expect(screen.queryByText("Waiting for you")).toBeNull();
});

it("answers a waiting request only when the person chooses, one write per answer", async () => {
  const user = userEvent.setup();
  for (const [label, decision] of [["Deny", "deny"], ["Allow once", "once"], ["Allow for this thread", "thread"]] as const) {
    const view = render(<DevicesToolsPreview frame="device-agent-permission" />);
    const button = await view.findByRole("button", { name: label });
    const api = agentApi() as AgentDeviceApiMock;
    expect(api.writes).toEqual([]);
    await user.click(button);
    await waitFor(() => expect(api.writes).toEqual([{ type: "answer", id: "req-1", decision }]));
    await waitFor(() => expect(view.queryByText("Waiting for you")).toBeNull());
    if (decision === "thread") expect(view.getByRole("button", { name: "Device" })).toBeVisible();
    else expect(view.queryByRole("button", { name: "Device" })).toBeNull();
    view.unmount();
  }
});

it("ignores a second answer while one write is in flight", async () => {
  render(<DevicesToolsPreview frame="device-agent-permission" />);
  const button = await screen.findByRole("button", { name: "Deny" });
  const api = agentApi() as AgentDeviceApiMock;
  const release = api.holdNextWrite();
  fireEvent.click(button);
  fireEvent.click(button);
  expect(api.writes).toEqual([{ type: "answer", id: "req-1", decision: "deny" }]);
  release();
  await waitFor(() => expect(screen.queryByText("Waiting for you")).toBeNull());
  expect(api.writes).toHaveLength(1);
});

it("shows the service's own answer refusal in one alert", async () => {
  const user = userEvent.setup();
  render(<DevicesToolsPreview frame="device-agent-permission" />);
  const button = await screen.findByRole("button", { name: "Allow once" });
  const api = agentApi() as AgentDeviceApiMock;
  api.failNextWrite("agent_access_off");
  await user.click(button);
  expect(await screen.findByRole("alert")).toHaveTextContent("Agent access is off.");
  expect(screen.getAllByRole("alert")).toHaveLength(1);
});
