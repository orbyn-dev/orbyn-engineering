import { act, cleanup, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, it, vi } from "vitest";
import { createAgentDeviceApiMock, createDevicesMock, createDevicesPlannedMock, stateFixture } from "../../../../mock/devices";
import { useUi } from "../../../product/state/ui";
import { DevicesPanel } from "../DevicesPanel";
import { agentApi, setAgentApi, type AgentDeviceDecision } from "../agentApi";
import { setDevicesApi } from "../api";
import { setDevicesPlannedApi } from "../planned";
import { AgentPermissionCard } from "./AgentDevice";
import { DevicesAgentRequest, useAgentWaiting } from "./AgentRequests";
import { useAgentAccess } from "./useAgentAccess";

afterEach(() => { cleanup(); setAgentApi(null); setDevicesApi(null); setDevicesPlannedApi(null); vi.unstubAllGlobals(); });

const device = stateFixture("booted", "ios");
const request = { id: "req-1", agent: "Claude Code", device: "iPhone 16", thread: "t-1" };
const byPerson = { agent: "Claude Code", device: device.id, scope: "thread" as const, thread: "t-1", paused: false };
const byLead = { ...byPerson, by: "lead" as const, mode: "autopilot_full" };

function openPanel(init: Parameters<typeof createAgentDeviceApiMock>[0]) {
  const agent = createAgentDeviceApiMock(init);
  setAgentApi(agent);
  setDevicesApi(createDevicesMock({ devices: [device] }));
  setDevicesPlannedApi(createDevicesPlannedMock());
  useUi.setState({ devices: { open: [device.id], active: device.id, names: {}, float: null } });
  render(<DevicesPanel threadId="t-1" />);
  return agent;
}

const card = () => screen.findByRole("group", { name: "Device permission request" });

// device-agent-panel-waiting
it("draws the waiting request at the top of the Devices panel, above the device tabs", async () => {
  openPanel({ access: true, request });
  const ask = await card();
  expect(ask).toHaveTextContent("Needs you");
  expect(ask).toHaveTextContent("Let Claude Code use the iPhone 16 simulator?");
  expect(within(ask).getByRole("button", { name: "Deny" })).toBeVisible();
  expect(within(ask).getByRole("button", { name: "Allow once" })).toBeVisible();
  expect(within(ask).getByRole("button", { name: "Allow for this thread" })).toBeVisible();
  const tabs = await screen.findByRole("tablist", { name: "Device tabs" });
  expect(ask.compareDocumentPosition(tabs) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
});

it("sends one answer for one press and clears the card (device-agent-panel-answered)", async () => {
  const agent = openPanel({ access: true, request });
  const user = userEvent.setup();
  await user.click(within(await card()).getByRole("button", { name: "Allow for this thread" }));
  await waitFor(() => expect(screen.queryByRole("group", { name: "Device permission request" })).toBeNull());
  expect(agent.writes).toEqual([{ type: "answer", id: "req-1", decision: "thread" }]);
  expect(screen.queryByText(/Lead allowed/)).toBeNull();
});

it.each<[AgentDeviceDecision]>([["deny"], ["once"]])("answers %s with its own decision", async (decision) => {
  const agent = openPanel({ access: true, request });
  const user = userEvent.setup();
  await user.click(within(await card()).getByRole("button", { name: decision === "deny" ? "Deny" : "Allow once" }));
  await waitFor(() => expect(screen.queryByRole("group", { name: "Device permission request" })).toBeNull());
  expect(agent.writes).toEqual([{ type: "answer", id: "req-1", decision }]);
});

it("shows the service's refusal and keeps the card when the answer fails", async () => {
  const agent = openPanel({ access: true, request });
  agent.failNextWrite("agent_access_off");
  const user = userEvent.setup();
  await user.click(within(await card()).getByRole("button", { name: "Deny" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Agent access is off.");
  expect(screen.getByRole("group", { name: "Device permission request" })).toBeVisible();
});

// The Devices-panel card and the thread's (Planned) card resolve the same request.
function ThreadCard() {
  const read = useAgentAccess("thread");
  const state = read.status === "ready" && !read.data.planned ? read.data.state : null;
  if (!state?.request) return <p>No card in the thread</p>;
  const id = state.request.id;
  return (
    <div data-testid="thread">
      <AgentPermissionCard request={state.request} onAnswer={(decision) => { void agentApi().answer(id, decision).then((next) => read.setData({ state: next, planned: false })); }} />
    </div>
  );
}

it("clears the thread's card when the Devices panel answers, with no second copy", async () => {
  const agent = createAgentDeviceApiMock({ access: true, request });
  setAgentApi(agent);
  render(<><DevicesAgentRequest deviceName={(id) => id} /><ThreadCard /></>);
  const user = userEvent.setup();
  await waitFor(() => expect(screen.getAllByRole("group", { name: "Device permission request" })).toHaveLength(2));
  const panelCard = screen.getAllByRole("group", { name: "Device permission request" });
  await user.click(within(panelCard[0]!).getByRole("button", { name: "Allow once" }));
  expect(await screen.findByText("No card in the thread")).toBeVisible();
  expect(screen.queryByRole("group", { name: "Device permission request" })).toBeNull();
  expect(agent.writes).toHaveLength(1);
});

it("clears the Devices panel's card when the thread answers", async () => {
  const agent = createAgentDeviceApiMock({ access: true, request });
  setAgentApi(agent);
  render(<><DevicesAgentRequest deviceName={(id) => id} /><ThreadCard /></>);
  const user = userEvent.setup();
  await waitFor(() => expect(screen.getAllByRole("group", { name: "Device permission request" })).toHaveLength(2));
  await user.click(within(screen.getByTestId("thread")).getByRole("button", { name: "Deny" }));
  await waitFor(() => expect(screen.queryByRole("group", { name: "Device permission request" })).toBeNull());
  expect(agent.writes).toEqual([{ type: "answer", id: "req-1", decision: "deny" }]);
});

// device-agent-panel-lead
it("replaces the card with the lead's one line when the lead answered", async () => {
  openPanel({ access: true, grant: byLead });
  const line = await screen.findByText(/Lead allowed/);
  expect(line.closest("p")).toHaveTextContent("Lead allowed iPhone 16 for this thread · Autopilot Full · Agent access is on");
  expect(screen.queryByRole("group", { name: "Device permission request" })).toBeNull();
});

it("draws no lead line for a person's own answer", async () => {
  const agent = openPanel({ access: true, grant: byPerson });
  await screen.findByRole("tablist", { name: "Device tabs" });
  await waitFor(() => expect(agent.reads).toBeGreaterThan(0));
  expect(screen.queryByText(/Lead allowed/)).toBeNull();
  expect(screen.queryByRole("group", { name: "Device permission request" })).toBeNull();
});

// The revoked and off words: nothing waits and nothing is drawn; the switch owns the off sentence.
it("draws nothing while agent access is off, even with a waiting request in the store", async () => {
  const agent = openPanel({ access: false, request });
  await screen.findByRole("tablist", { name: "Device tabs" });
  await waitFor(() => expect(agent.reads).toBeGreaterThan(0));
  expect(screen.queryByRole("group", { name: "Device permission request" })).toBeNull();
});

it("clears the lead line when the grant is revoked and the person comes back", async () => {
  const agent = openPanel({ access: true, grant: byLead });
  await screen.findByText(/Lead allowed/);
  await agent.revoke();
  document.dispatchEvent(new Event("visibilitychange"));
  await waitFor(() => expect(screen.queryByText(/Lead allowed/)).toBeNull());
});

it("draws nothing on a service with no agent-access route", async () => {
  const agent = createAgentDeviceApiMock({ access: true, request });
  agent.failNextRead("not_found");
  setAgentApi(agent);
  render(<DevicesAgentRequest deviceName={(id) => id} />);
  await waitFor(() => expect(agent.reads).toBe(1));
  expect(screen.queryByRole("group", { name: "Device permission request" })).toBeNull();
});

it("hides the three answers in a browser tab with no person key, and sends nothing", async () => {
  vi.stubGlobal("__ORBYN_PREVIEWS__", false);
  const agent = createAgentDeviceApiMock({ access: true, request });
  setAgentApi(agent);
  render(<DevicesAgentRequest deviceName={(id) => id} />);
  expect(await card()).toHaveTextContent("Needs you");
  expect(screen.queryByRole("button", { name: "Allow once" })).toBeNull();
  expect(agent.writes).toEqual([]);
});

// The count on the Devices tab.
it("counts one waiting request for the tab, and none once it is answered", async () => {
  const agent = createAgentDeviceApiMock({ access: true, request });
  setAgentApi(agent);
  const { result } = renderHook(() => useAgentWaiting(true));
  await waitFor(() => expect(result.current).toBe(1));
  render(<DevicesAgentRequest deviceName={(id) => id} />);
  const user = userEvent.setup();
  await user.click(within(await card()).getByRole("button", { name: "Allow once" }));
  await waitFor(() => expect(result.current).toBe(0));
});

it("counts nothing, and reads nothing, while the tab is not shown", async () => {
  const agent = createAgentDeviceApiMock({ access: true, request });
  setAgentApi(agent);
  const { result } = renderHook(() => useAgentWaiting(false));
  await act(async () => { await Promise.resolve(); });
  expect(result.current).toBe(0);
  expect(agent.reads).toBe(0);
});

// device-agent-panel-waiting-several
it("stacks multiple waiting requests oldest-first with the mirrored sub-line, and answering one keeps the rest", async () => {
  const first = { id: "req-1", agent: "Claude Code", device: "iPhone 16", thread: "t-1" };
  const second = { id: "req-2", agent: "Claude Code", device: "iPad Pro", thread: "t-2" };
  const agent = openPanel({ access: true, requests: [first, second] });
  await waitFor(() => expect(screen.getAllByRole("group", { name: "Device permission request" })).toHaveLength(2));
  const cards = screen.getAllByRole("group", { name: "Device permission request" });
  expect(cards[0]).toHaveTextContent("Let Claude Code use the iPhone 16 simulator?");
  expect(cards[1]).toHaveTextContent("Let Claude Code use the iPad Pro simulator?");
  expect(cards[0]).toHaveTextContent("Same request · mirrored in thread");
  expect(cards[1]).toHaveTextContent("Same request · mirrored in thread");
  expect(cards[0]!.compareDocumentPosition(cards[1]!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

  const user = userEvent.setup();
  await user.click(within(cards[0]!).getByRole("button", { name: "Deny" }));
  await waitFor(() => expect(screen.getAllByRole("group", { name: "Device permission request" })).toHaveLength(1));
  expect(screen.getByRole("group", { name: "Device permission request" })).toHaveTextContent("Let Claude Code use the iPad Pro simulator?");
  expect(agent.writes).toEqual([{ type: "answer", id: "req-1", decision: "deny" }]);
});

it("counts multiple waiting requests on the tab and decrements as each is answered", async () => {
  const first = { id: "req-1", agent: "Claude Code", device: "iPhone 16", thread: "t-1" };
  const second = { id: "req-2", agent: "Claude Code", device: "iPad Pro", thread: "t-2" };
  const agent = createAgentDeviceApiMock({ access: true, requests: [first, second] });
  setAgentApi(agent);
  const { result } = renderHook(() => useAgentWaiting(true));
  await waitFor(() => expect(result.current).toBe(2));

  render(<DevicesAgentRequest deviceName={(id) => id} />);
  const user = userEvent.setup();
  const cards = await screen.findAllByRole("group", { name: "Device permission request" });
  await user.click(within(cards[0]!).getByRole("button", { name: "Allow once" }));
  await waitFor(() => expect(result.current).toBe(1));

  const last = screen.getByRole("group", { name: "Device permission request" });
  await user.click(within(last).getByRole("button", { name: "Allow once" }));
  await waitFor(() => expect(result.current).toBe(0));
});

it("distinguishes concurrent requests by the same agent on different threads before and after denial", async () => {
  const first = { id: "req-1", agent: "Claude Code", device: "iPhone 16", thread: "thread-alpha" };
  const second = { id: "req-2", agent: "Claude Code", device: "iPhone 16", thread: "thread-beta" };
  const agent = openPanel({ access: true, requests: [first, second] });
  await waitFor(() => expect(screen.getAllByRole("group", { name: "Device permission request" })).toHaveLength(2));
  const cards = screen.getAllByRole("group", { name: "Device permission request" });
  expect(cards[0]).toHaveTextContent("Thread: thread-alpha");
  expect(cards[1]).toHaveTextContent("Thread: thread-beta");

  const user = userEvent.setup();
  await user.click(within(cards[0]!).getByRole("button", { name: "Deny" }));
  await waitFor(() => expect(screen.getAllByRole("group", { name: "Device permission request" })).toHaveLength(1));
  const remaining = screen.getByRole("group", { name: "Device permission request" });
  expect(remaining).toHaveTextContent("Thread: thread-beta");
  expect(remaining).not.toHaveTextContent("thread-alpha");
  expect(agent.writes).toEqual([{ type: "answer", id: "req-1", decision: "deny" }]);
});

it("disables and marks busy all sibling request cards while an answer is in flight and re-enables on completion or error", async () => {
  const first = { id: "req-1", agent: "Claude Code", device: "iPhone 16", thread: "t-1" };
  const second = { id: "req-2", agent: "Claude Code", device: "iPad Pro", thread: "t-2" };
  const agent = openPanel({ access: true, requests: [first, second] });
  await waitFor(() => expect(screen.getAllByRole("group", { name: "Device permission request" })).toHaveLength(2));
  const user = userEvent.setup();

  agent.failNextWrite("agent_access_off");
  const releaseFailure = agent.holdNextWrite();
  const cards = screen.getAllByRole("group", { name: "Device permission request" });
  await user.click(within(cards[0]!).getByRole("button", { name: "Deny" }));

  for (const one of cards) {
    expect(one).toHaveAttribute("aria-busy", "true");
    for (const button of within(one).getAllByRole("button")) expect(button).toBeDisabled();
  }
  expect(agent.writes).toEqual([{ type: "answer", id: "req-1", decision: "deny" }]);

  releaseFailure();
  expect(await screen.findByRole("alert")).toHaveTextContent("Agent access is off.");
  for (const one of screen.getAllByRole("group", { name: "Device permission request" })) {
    expect(one).not.toHaveAttribute("aria-busy");
    for (const button of within(one).getAllByRole("button")) expect(button).toBeEnabled();
  }

  const releaseSuccess = agent.holdNextWrite();
  await user.click(within(screen.getAllByRole("group", { name: "Device permission request" })[0]!).getByRole("button", { name: "Allow once" }));
  for (const one of screen.getAllByRole("group", { name: "Device permission request" })) {
    expect(one).toHaveAttribute("aria-busy", "true");
    for (const button of within(one).getAllByRole("button")) expect(button).toBeDisabled();
  }
  releaseSuccess();
  await waitFor(() => expect(screen.getAllByRole("group", { name: "Device permission request" })).toHaveLength(1));
  const nextCard = screen.getByRole("group", { name: "Device permission request" });
  expect(nextCard).not.toHaveAttribute("aria-busy");
  for (const button of within(nextCard).getAllByRole("button")) expect(button).toBeEnabled();
});
