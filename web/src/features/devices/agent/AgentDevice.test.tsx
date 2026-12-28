import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { createAgentDeviceApiMock } from "../../../../mock/devices";
import { setAgentApi } from "../agentApi";
import { AgentAccessSetting, AgentDeviceChip, AgentPermissionCard } from "./AgentDevice";

afterEach(() => { cleanup(); setAgentApi(null); vi.unstubAllGlobals(); });

const request = { id: "req-1", agent: "Claude Code", device: "iPhone 16", thread: "preview-thread" };

const switchOff = () => screen.findByRole("switch", { name: "Let agents use devices" });

it("reads the real state, then turns access on and off with one write each", async () => {
  const api = createAgentDeviceApiMock();
  setAgentApi(api);
  const user = userEvent.setup();
  render(<AgentAccessSetting />);
  const toggle = await switchOff();
  await waitFor(() => expect(toggle).toBeEnabled());
  expect(toggle).toHaveAttribute("aria-checked", "false");
  expect(api.writes).toEqual([]);
  expect(screen.getByText("Off. Agents cannot use devices.")).toBeVisible();

  await user.click(toggle);
  await waitFor(() => expect(api.writes).toEqual([{ type: "access", enabled: true }]));
  await waitFor(() => expect(toggle).toHaveAttribute("aria-checked", "true"));
  expect(screen.getByText("On. An agent can use a device when a run asks.")).toBeVisible();

  await user.click(toggle);
  await waitFor(() => expect(api.writes).toEqual([
    { type: "access", enabled: true },
    { type: "access", enabled: false },
  ]));
  await waitFor(() => expect(toggle).toHaveAttribute("aria-checked", "false"));
});

it("ignores a second switch press while one write is in flight", async () => {
  const api = createAgentDeviceApiMock();
  setAgentApi(api);
  const release = api.holdNextWrite();
  render(<AgentAccessSetting />);
  const toggle = await switchOff();
  await waitFor(() => expect(toggle).toBeEnabled());
  fireEvent.click(toggle);
  fireEvent.click(toggle);
  expect(api.writes).toEqual([{ type: "access", enabled: true }]);
  release();
  await waitFor(() => expect(toggle).toHaveAttribute("aria-checked", "true"));
  expect(api.writes).toHaveLength(1);
});

it("shows the service's refusal sentence and stays off", async () => {
  const api = createAgentDeviceApiMock();
  api.failNextWrite("invalid_input");
  setAgentApi(api);
  const user = userEvent.setup();
  render(<AgentAccessSetting />);
  const toggle = await switchOff();
  await waitFor(() => expect(toggle).toBeEnabled());
  await user.click(toggle);
  expect(await screen.findByRole("alert")).toHaveTextContent("Agent device access is built, but this build keeps it off. It has not run on a real device yet.");
  expect(screen.getByRole("switch", { name: "Let agents use devices" })).toHaveAttribute("aria-checked", "false");
  expect(screen.getByText("Off. Agents cannot use devices.")).toBeVisible();
});

it("stays off with the service's install sentence until the pinned install exists", async () => {
  const api = createAgentDeviceApiMock({ installed: false });
  setAgentApi(api);
  const user = userEvent.setup();
  render(<AgentAccessSetting />);
  const toggle = await switchOff();
  await waitFor(() => expect(toggle).toBeEnabled());
  await user.click(toggle);
  await waitFor(() => expect(api.writes).toEqual([{ type: "access", enabled: true }]));
  expect(await screen.findByRole("alert")).toHaveTextContent("Install agent-device first.");
  expect(toggle).toHaveAttribute("aria-checked", "false");
});

it("reads off with the install sentence when the service has the switch on but no pinned install", async () => {
  setAgentApi(createAgentDeviceApiMock({ access: true, installed: false }));
  render(<AgentAccessSetting />);
  const toggle = await switchOff();
  await waitFor(() => expect(toggle).toBeEnabled());
  expect(toggle).toHaveAttribute("aria-checked", "false");
  expect(await screen.findByRole("alert")).toHaveTextContent("Install agent-device first.");
  expect(screen.getByText("Off. Agents cannot use devices.")).toBeVisible();
});

it("keeps the unavailable note and Unavailable pill when the read is a 404", async () => {
  const api = createAgentDeviceApiMock();
  api.failNextRead("not_found");
  setAgentApi(api);
  render(<AgentAccessSetting />);
  expect(await screen.findByText(/not available on this service yet/i)).toBeVisible();
  expect(screen.getByText("Unavailable")).toBeVisible();
  const toggle = screen.getByRole("switch", { name: "Let agents use devices" });
  expect(toggle).toBeDisabled();
  expect(toggle).toHaveAttribute("aria-checked", "false");
});

it("hides the switch in a browser tab with no person key, while the read still answers", async () => {
  vi.stubGlobal("__ORBYN_PREVIEWS__", false);
  const api = createAgentDeviceApiMock();
  setAgentApi(api);
  render(<AgentAccessSetting />);
  await waitFor(() => expect(api.reads).toBe(1));
  expect(screen.getByText("Off. Agents cannot use devices.")).toBeVisible();
  expect(screen.queryByRole("switch", { name: "Let agents use devices" })).toBeNull();
});

it("re-reads the state when the tab becomes visible again", async () => {
  const api = createAgentDeviceApiMock();
  setAgentApi(api);
  render(<AgentAccessSetting />);
  const toggle = await switchOff();
  await waitFor(() => expect(toggle).toBeEnabled());
  const reads = api.reads;
  document.dispatchEvent(new Event("visibilitychange"));
  await waitFor(() => expect(api.reads).toBe(reads + 1));
});

it("never auto-grants: rendering a request does not answer it", () => {
  const onAnswer = vi.fn();
  render(<AgentPermissionCard request={request} onAnswer={onAnswer} />);
  expect(screen.getByText(/Needs you/)).toBeVisible();
  expect(onAnswer).not.toHaveBeenCalled();
  expect(screen.getByRole("button", { name: "Allow for this thread" })).toBeVisible();
});

it("offers Deny, Allow once and Allow for this thread, and only a choice answers", async () => {
  const onAnswer = vi.fn();
  const user = userEvent.setup();
  render(<AgentPermissionCard request={request} onAnswer={onAnswer} />);
  expect(screen.getByText("Claude Code")).toBeVisible();
  expect(screen.getByText("iPhone 16")).toBeVisible();
  expect(screen.getByText("Can open, tap, type, and screenshot. Installing apps still asks.")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Deny" }));
  expect(onAnswer).toHaveBeenLastCalledWith("deny");
  await user.click(screen.getByRole("button", { name: "Allow once" }));
  expect(onAnswer).toHaveBeenLastCalledWith("once");
  await user.click(screen.getByRole("button", { name: "Allow for this thread" }));
  expect(onAnswer).toHaveBeenLastCalledWith("thread");
});

it("hides the three answers in a browser tab with no person key", () => {
  vi.stubGlobal("__ORBYN_PREVIEWS__", false);
  render(<AgentPermissionCard request={request} onAnswer={() => {}} />);
  expect(screen.getByText(/Needs you/)).toBeVisible();
  expect(screen.queryByRole("button", { name: "Deny" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Allow once" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Allow for this thread" })).toBeNull();
});

it("takes no choice while the unavailable state keeps the answers disabled", async () => {
  const user = userEvent.setup();
  const onAnswer = vi.fn();
  render(<AgentPermissionCard request={request} onAnswer={onAnswer} planned />);
  expect(screen.getByText("Unavailable")).toBeVisible();
  expect(screen.getByRole("button", { name: "Allow once" })).toBeDisabled();
  await user.click(screen.getByRole("button", { name: "Allow once" }));
  expect(onAnswer).not.toHaveBeenCalled();
});

it("shows who holds the device and the scope in the chip's tooltip", async () => {
  const onOpen = vi.fn();
  const user = userEvent.setup();
  render(<AgentDeviceChip grant={{ agent: "Claude Code", device: "iPhone 16", scope: "thread", thread: "preview-thread", paused: false }} onOpen={onOpen} />);
  const chip = screen.getByRole("button", { name: "Device" });
  expect(chip).toHaveAttribute("title", "Claude Code · this thread");
  await user.click(chip);
  expect(onOpen).toHaveBeenCalledTimes(1);
});

it("reads the grant state without changing it", async () => {
  const grant = { agent: "Claude Code", device: "iPhone 16", scope: "thread" as const, thread: "preview-thread", paused: false };
  const api = createAgentDeviceApiMock({ access: true, grant });
  setAgentApi(api);
  render(<AgentAccessSetting />);
  const toggle = await switchOff();
  await waitFor(() => expect(toggle).toHaveAttribute("aria-checked", "true"));
  expect(api.writes).toEqual([]);
  expect(screen.getByText("On. An agent can use a device when a run asks.")).toBeVisible();
});

it("surfaces the request thread identity on the permission card and omits it when absent", () => {
  const { rerender } = render(<AgentPermissionCard request={request} onAnswer={() => {}} />);
  expect(screen.getByText(/Thread:/)).toHaveTextContent("Thread: preview-thread");

  rerender(<AgentPermissionCard request={{ ...request, thread: null }} onAnswer={() => {}} />);
  expect(screen.queryByText(/Thread:/)).toBeNull();

  rerender(<AgentPermissionCard request={{ ...request, thread: "   " }} onAnswer={() => {}} />);
  expect(screen.queryByText(/Thread:/)).toBeNull();
});
