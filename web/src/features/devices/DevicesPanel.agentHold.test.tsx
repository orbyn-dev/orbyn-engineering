import { cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { createAgentDeviceApiMock, createDevicesMock, createDevicesPlannedMock, stateFixture } from "../../../mock/devices";
import { useUi } from "../../product/state/ui";
import { DevicesPanel } from "./DevicesPanel";
import { setAgentApi } from "./agentApi";
import { setDevicesApi } from "./api";
import { setDevicesPlannedApi } from "./planned";

afterEach(() => { cleanup(); setDevicesApi(null); setDevicesPlannedApi(null); setAgentApi(null); vi.unstubAllGlobals(); });

const device = stateFixture("booted", "android");

function open(paused: boolean) {
  const agent = createAgentDeviceApiMock({
    access: true,
    grant: { agent: "claude", device: device.id, scope: "thread", thread: "t-1", paused },
  });
  setAgentApi(agent);
  setDevicesApi(createDevicesMock({ devices: [device] }));
  setDevicesPlannedApi(createDevicesPlannedMock());
  useUi.setState({ devices: { open: [device.id], active: device.id, names: {}, float: null } });
  render(<DevicesPanel />);
  return agent;
}

it("draws no agent cursor on a grant alone", async () => {
  open(false);
  await screen.findByText("claude can use this device");
  expect(document.querySelector(".dev-agent-cursor")).toBeNull();
});

it("takes the device over from the agent that holds a grant, with one write", async () => {
  const agent = open(false);
  const user = userEvent.setup();
  expect(await screen.findByText("claude can use this device")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Take over" }));
  expect(await screen.findByText("Paused. You are in control.")).toBeVisible();
  expect(agent.writes).toEqual([{ type: "paused", thread: "t-1", device: device.id, paused: true }]);
  expect(agent.readState().grant?.paused).toBe(true);
});

it("hands the device back from the paused state", async () => {
  const agent = open(true);
  const user = userEvent.setup();
  expect(await screen.findByText("Paused. You are in control.")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Hand back" }));
  expect(await screen.findByText("claude can use this device")).toBeVisible();
  expect(agent.writes).toEqual([{ type: "paused", thread: "t-1", device: device.id, paused: false }]);
});

it("says why when the service refuses the take over, and keeps the chip", async () => {
  const agent = open(false);
  const user = userEvent.setup();
  await screen.findByText("claude can use this device");
  agent.failNextWrite("not_found");
  await user.click(screen.getByRole("button", { name: "Take over" }));
  await waitFor(() => expect(screen.getByText("No such route.")).toBeVisible());
  expect(screen.getByText("claude can use this device")).toBeVisible();
});

it("draws no agent chip for a grant on another device", async () => {
  const agent = createAgentDeviceApiMock({ access: true, grant: { agent: "claude", device: "ios:other", scope: "thread", thread: "t-1", paused: false } });
  setAgentApi(agent);
  setDevicesApi(createDevicesMock({ devices: [device] }));
  setDevicesPlannedApi(createDevicesPlannedMock());
  useUi.setState({ devices: { open: [device.id], active: device.id, names: {}, float: null } });
  render(<DevicesPanel />);
  await waitFor(() => expect(agent.reads).toBeGreaterThan(0));
  expect(screen.queryByText("claude can use this device")).toBeNull();
});

it("takes over and hands back by keyboard alone, and the button keeps focus through the write", async () => {
  const agent = open(false);
  const user = userEvent.setup();
  const take = await screen.findByRole("button", { name: "Take over" });
  take.focus();
  expect(take).toHaveFocus();
  await user.keyboard("{Enter}");
  const back = await screen.findByRole("button", { name: "Hand back" });
  expect(back).toHaveFocus();
  await user.keyboard(" ");
  expect(await screen.findByRole("button", { name: "Take over" })).toHaveFocus();
  expect(agent.writes.map((write) => write.type === "paused" && write.paused)).toEqual([true, false]);
});
