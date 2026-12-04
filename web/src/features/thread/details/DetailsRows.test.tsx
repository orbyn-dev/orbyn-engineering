import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { StrictMode } from "react";
import { afterEach, expect, it, vi } from "vitest";
import type { LocalServer } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import { DetailsDismiss } from "./DetailsDismiss";
import { ChangesRow, LimitsRow, LimitValue, ServersRow, tokensShort, UsageRow } from "./DetailsRows";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { emptyLog } from "../../../product/timeline/projection";
import * as api from "../api";
import { dataChanged } from "../../../api/shell";
import { COALESCE_MS, startDataRefresh } from "../../../lib/dataRefresh";

afterEach(() => vi.restoreAllMocks());

const ready = <T,>(data: T) => ({ status: "ready" as const, data, error: null, refreshing: false, reload: () => Promise.resolve() });
const server = (port: number, in_checkout = true): LocalServer => ({ port, pid: port, process: "node", in_checkout });

it("thread-details-limit-near, thread-details-limit-reached: shows every limit window in the same ink: 18% left and 0% left are not amber", () => {
  const { container } = render(
    <LimitValue
      windows={[
        { label: "5h", used_percent: 82 },
        { label: "Weekly", used_percent: 12 },
        { label: "Monthly", used_percent: 100 },
      ]}
    />,
  );
  expect(screen.getByText("5h 18% left")).toBeInTheDocument();
  expect(screen.getByText("Monthly 0% left")).toBeInTheDocument();
  expect(container.querySelector(".amb, .tg-card-bad")).toBeNull();
});

it("shortens token counts as 38k, 1.5k and 1.5M", () => {
  expect([950, 1500, 38_000, 1_500_000, 2_000_000].map(tokensShort)).toEqual(["950", "1.5k", "38k", "1.5M", "2M"]);
});

it("reads Not reported on the Limits row for OpenCode, Claude and a custom engine", () => {
  for (const engine of ["opencode", "claude", "my-own-engine"]) {
    const { unmount } = render(<LimitsRow threadId="t-1" engine={engine} />);
    expect(screen.getByText("Limits").closest(".drow")).toHaveTextContent("Not reported");
    unmount();
  }
});

it("leaves Codex to its own window: no Not reported while it has none", async () => {
  render(<LimitsRow threadId="t-1" engine="codex" />);
  // Real wait: asserts that nothing more happens after a pause; there is no event to wait for.
  await new Promise((resolve) => setTimeout(resolve, 50));
  expect(screen.queryByText("Not reported")).toBeNull();
});

it("reads again on remount instead of showing another account's five-minute promise", async () => {
  const read = vi.spyOn(api.api, "threadLimits").mockResolvedValueOnce({
    engine: "codex", checked_at: "", limits: {}, plan: null,
    windows: [{ id: "primary", label: "5h", used_percent: 37, window_minutes: 300, resets_at: null }],
  }).mockRejectedValue(new Error("new account unavailable"));
  const first = render(<LimitsRow threadId="account-a" engine="codex" />);
  expect(await screen.findByText("5h 63% left")).toBeVisible();
  first.unmount();
  // The account changed: the service says so, and the five-minute window is dropped with it.
  const stop = startDataRefresh();
  try {
    act(() => { dataChanged("limits"); });
    // Real wait: asserts that nothing more happens after a pause; there is no event to wait for.
    await new Promise((done) => setTimeout(done, COALESCE_MS + 50));
  } finally { stop(); }
  render(<LimitsRow threadId="account-b" engine="codex" />);
  await act(async () => { await Promise.resolve(); });
  expect(screen.queryByText("5h 63% left")).toBeNull();
  expect(read).toHaveBeenCalledTimes(2);
});

it("Changes says No changes without a chevron, and with changes shows the totals and opens the Changes tab", async () => {
  useUi.setState({ panelOpen: false });
  const toggle = vi.spyOn(useUi.getState(), "togglePanel");
  const dismiss = vi.fn();
  const none = render(<ChangesRow diff={ready([])} />);
  expect(screen.getByRole("button", { name: /Changes/ })).toHaveTextContent("No changes");
  none.unmount();
  const files = [{ path: "a", additions: 3, deletions: 1 }, { path: "b", additions: 1, deletions: 2 }] as never;
  render(
    <DetailsDismiss.Provider value={dismiss}>
      <ChangesRow diff={ready(files)} />
    </DetailsDismiss.Provider>,
  );
  const row = screen.getByRole("button", { name: /Changes/ });
  expect(row).toHaveTextContent("+4 −3 · 2 files");
  await userEvent.setup().click(row);
  expect(toggle).toHaveBeenCalledWith("diff");
  expect(dismiss).toHaveBeenCalled();
});

it("thread-details-servers: Local servers reads None running, one address, or N servers with each address a link", async () => {
  const open = vi.fn();
  useUi.setState({ showInBrowser: open } as never);
  const none = render(<ServersRow threadId="t" servers={ready([])} />);
  expect(screen.getByText("None running")).toBeInTheDocument();
  none.unmount();
  const one = render(<ServersRow threadId="t" servers={ready([server(5173)])} />);
  await userEvent.setup().click(screen.getByRole("button", { name: /Local servers/ }));
  expect(open).toHaveBeenCalledWith("http://localhost:5173");
  one.unmount();
  render(<ServersRow threadId="t" servers={ready([server(5173), server(6006)])} />);
  expect(screen.getByText("2 servers")).toBeInTheDocument();
  await userEvent.setup().click(screen.getByRole("button", { name: "localhost:6006" }));
  expect(open).toHaveBeenLastCalledWith("http://localhost:6006");
});

it("with more than three servers, reads the count, the first three addresses and +N more; the chevron opens each one's Open, Copy and Stop", async () => {
  const user = userEvent.setup();
  const stop = vi.spyOn(api, "stopThreadServer").mockResolvedValue(undefined);
  const reload = vi.fn(() => Promise.resolve());
  const list = [5173, 3000, 3001, 3002, 3003, 3004, 3005].map((port) => server(port));
  render(<ServersRow threadId="t" servers={{ ...ready(list), reload }} />);
  expect(screen.getByText("7 running")).toBeInTheDocument();
  expect(screen.getByText("localhost:5173 · :3000 · :3001 · +4 more")).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: /Local servers/ }));
  const menu = await screen.findByRole("menu", { name: "Local servers" });
  await user.click(within(menu).getByRole("menuitem", { name: "localhost:3000" }));
  const sub = await screen.findAllByRole("menuitem");
  expect(sub.map((item) => item.textContent)).toEqual(expect.arrayContaining(["Open", "Copy", "Stop"]));
  await act(async () => {
    await user.click(screen.getByRole("menuitem", { name: "Stop" }));
  });
  expect(stop).toHaveBeenCalledWith("t", 3000);
  expect(reload).toHaveBeenCalled();
});

it("a server outside the checkout can be opened and copied but not stopped", async () => {
  const user = userEvent.setup();
  const list = [1, 2, 3, 4].map((n) => server(4000 + n, n !== 1));
  render(<ServersRow threadId="t" servers={ready(list)} />);
  await user.click(screen.getByRole("button", { name: /Local servers/ }));
  await user.click(await screen.findByRole("menuitem", { name: "localhost:4001" }));
  expect((await screen.findAllByRole("menuitem")).map((item) => item.textContent)).not.toContain("Stop");
});

it("thread-details-loading: while loading, Local servers shows a still bar after 400 ms but Changes keeps its label and shows none", async () => {
  vi.useFakeTimers();
  try {
    const wait = { status: "loading" as const, data: null, error: null, refreshing: true, reload: () => Promise.resolve() };
    const { container } = render(
      <>
        <ChangesRow diff={wait} />
        <ServersRow threadId="t" servers={wait} />
      </>,
    );
    await act(() => vi.advanceTimersByTimeAsync(300));
    expect(container.querySelector(".sk")).toBeNull();
    await act(() => vi.advanceTimersByTimeAsync(200));
    expect(container.querySelectorAll(".sk")).toHaveLength(1);
    expect(screen.getByText("Changes")).toBeInTheDocument();
    expect(screen.getByText("Local servers")).toBeInTheDocument();
  } finally {
    vi.useRealTimers();
  }
});

const codexRead = (used: number) => ({
  engine: "codex", checked_at: "", limits: {}, plan: null,
  windows: [{ id: "primary", label: "5h", used_percent: used, window_minutes: 300, resets_at: null }],
});

it("gives the Limits row an age line and a refresh that forces a read and keeps the figures", async () => {
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "Date"] });
  try {
    const read = vi.spyOn(api.api, "threadLimits").mockResolvedValueOnce(codexRead(38) as never).mockRejectedValue(new Error("down"));
    render(<LimitsRow threadId="row-a" engine="codex" />);
    expect(await screen.findByText("Checked just now")).toBeVisible();
    act(() => { vi.advanceTimersByTime(3 * 60 * 60_000); });
    expect(screen.getByText("Checked 3 hr ago")).toBeVisible();
    await userEvent.setup({ advanceTimers: vi.advanceTimersByTime }).click(screen.getByRole("button", { name: "Refresh limits" }));
    expect(read).toHaveBeenLastCalledWith("row-a", expect.any(AbortSignal), true);
    expect(await screen.findByText("Couldn\u2019t check limits")).toBeVisible();
    expect(screen.getByText("5h 62% left")).toBeVisible();
    expect(screen.getByRole("button", { name: "Try again" })).toBeEnabled();
  } finally { vi.useRealTimers(); }
});

it("J19: usage-checked-row-failed, usage-checked-row-minutes: a failed refresh after 12 minutes keeps the figures, alerts, and still reads Checked 12 min ago", async () => {
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "Date"] });
  try {
    const read = vi.spyOn(api.api, "threadLimits").mockResolvedValueOnce(codexRead(38) as never).mockRejectedValue(new Error("down"));
    render(<LimitsRow threadId="row-minutes" engine="codex" />);
    expect(await screen.findByText("Checked just now")).toBeVisible();
    act(() => { vi.advanceTimersByTime(12 * 60_000); });
    expect(screen.getByText("Checked 12 min ago")).toBeVisible();
    await userEvent.setup({ advanceTimers: vi.advanceTimersByTime }).click(screen.getByRole("button", { name: "Refresh limits" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn\u2019t check limits");
    expect(screen.getByText("5h 62% left")).toBeVisible();
    expect(screen.getByText("Checked 12 min ago")).toBeVisible();
    expect(read).toHaveBeenCalledTimes(2);
  } finally { vi.useRealTimers(); }
});

it("J19: usage-checked-row-failed: a service limits event whose read fails blanks the figures and the row", async () => {
  const read = vi.spyOn(api.api, "threadLimits").mockResolvedValueOnce(codexRead(38) as never).mockRejectedValue(new Error("new account unavailable"));
  const stop = startDataRefresh();
  try {
    render(<LimitsRow threadId="row-event" engine="codex" />);
    expect(await screen.findByText("5h 62% left")).toBeVisible();
    act(() => { dataChanged("limits"); });
    await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
    await waitFor(() => expect(screen.queryByText("5h 62% left")).toBeNull());
    expect(screen.queryByText(/Checked/)).toBeNull();
  } finally { stop(); }
});

it("draws the Limits row through StrictMode's replay, which cancels the first read", async () => {
  let reads = 0;
  const read = vi.spyOn(api.api, "threadLimits").mockImplementation(
    ((_threadId: string, signal?: AbortSignal) => {
      reads += 1;
      if (reads > 1) return Promise.resolve(codexRead(38));
      return new Promise<ReturnType<typeof codexRead>>((_done, fail) => {
        const cancelled = () => fail(new DOMException("The request was aborted.", "AbortError"));
        if (signal?.aborted) cancelled();
        else signal?.addEventListener("abort", cancelled, { once: true });
      });
    }) as never,
  );
  // StrictMode's replay cancels the first mount's read and joins it; the row must still draw.
  render(<StrictMode><LimitsRow threadId="replayed" engine="codex" /></StrictMode>);
  expect(await screen.findByText("5h 62% left")).toBeVisible();
  expect(read).toHaveBeenCalledTimes(2);
});

it("thread-details-usage: the Usage row reads this thread's token use as 38k tokens with This thread under it, and draws nothing without usage", () => {
  useThreadLogs.setState({ logs: { t: { ...emptyLog, usage: { total_tokens: 38_000, context_window: 200_000 } } } });
  const view = render(<UsageRow threadId="t" />);
  const row = screen.getByText("Usage").closest(".drow");
  expect(row).toHaveTextContent("38k tokens");
  expect(row).toHaveTextContent("This thread");
  view.unmount();
  useThreadLogs.setState({ logs: { t: { ...emptyLog } } });
  const none = render(<UsageRow threadId="t" />);
  expect(none.container).toBeEmptyDOMElement();
});
