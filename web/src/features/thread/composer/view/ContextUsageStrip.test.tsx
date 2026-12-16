import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { JsonValue, UsageSessionPage, UsageSessionRow } from "../../../../api/types";
import { emptyLog } from "../../../../product/timeline/projection";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import { api } from "../../api";
import { openUsageSession } from "../../../usage";
import { ContextUsageStrip } from "./ContextUsageStrip";

vi.mock("../../../usage", () => ({ openUsageSession: vi.fn() }));

const row = (over: Partial<UsageSessionRow> = {}): UsageSessionRow => ({
  thread_id: "t",
  project_id: "p",
  title: "Remember notifications",
  bot: null,
  engine: "claude",
  account: "claude",
  session: "sess-1",
  turns: 6,
  steps: 141,
  cumulative_tokens: 8_049_685,
  uncached_input_tokens: 500_000,
  cache_read_tokens: 6_000_000,
  cache_write_tokens: 0,
  output_tokens: 1_500_000,
  cache_hit: 0.8587,
  unknown_requests: 0,
  speed_tokens_per_second: 65,
  context_used_tokens: 43_520,
  context_window_tokens: 128_000,
  context_percent: 34,
  last_at: "2026-12-10T01:00:00Z",
  measured_zero: false,
  unknown: false,
  ...over,
});

const sessionPage = (over: Partial<UsageSessionRow> = {}): UsageSessionPage => ({ sessions: [row(over)], coverage: [] });

const setUsage = (usage: JsonValue) => {
  useThreadLogs.setState((state) => ({ logs: { ...state.logs, t: { ...emptyLog, usage } } }));
};

beforeEach(() => {
  useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} });
  vi.spyOn(api, "usageSessions").mockResolvedValue(sessionPage());
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.mocked(openUsageSession).mockReset();
});

it("draws nothing without a usable usage report", () => {
  const { container } = render(<ContextUsageStrip threadId="t" />);
  expect(container).toBeEmptyDOMElement();
});

it("shows current context beside cumulative session usage and explains both in a popover", async () => {
  setUsage({ total_tokens: 43_520, context_window: 128_000 });
  render(<ContextUsageStrip threadId="t" />);
  const meter = await screen.findByRole("button", {
    name: /Two readings: context 34% used, session 8,049,685 tokens/,
  });
  expect(meter).toHaveTextContent("Context 34%");
  expect(
    await screen.findByText("Session 8,049,685 tokens · 85.87% cache hit · ~65 tok/s · 6 turns · 141 steps"),
  ).toBeVisible();
  expect(api.usageSessions).toHaveBeenCalledWith(undefined, "t", expect.any(AbortSignal));
  expect(screen.queryByText("Two different readings")).toBeNull();

  await userEvent.hover(meter);
  expect(await screen.findByText("Two different readings")).toBeVisible();
  expect(
    screen.getByText(
      "Context occupancy — current prompt and conversation: 43,520 of 128,000 tokens. Not cumulative and not spending.",
    ),
  ).toBeVisible();
  expect(screen.getByText(/Session usage — cumulative across every model call in this session/)).toBeVisible();
  expect(screen.getByText(/Opens on hover or keyboard focus; Escape closes/)).toBeVisible();

  await userEvent.keyboard("{Escape}");
  await waitFor(() => expect(screen.queryByText("Two different readings")).toBeNull());

  await userEvent.click(screen.getByRole("button", { name: "Usage" }));
  expect(openUsageSession).toHaveBeenCalledTimes(1);
});

it("stays empty rather than throwing when the session answer has the wrong shape", async () => {
  setUsage({ total_tokens: 43_520, context_window: 128_000 });
  vi.mocked(api.usageSessions).mockResolvedValueOnce({ sessions: undefined, coverage: [] } as unknown as UsageSessionPage);
  render(<ContextUsageStrip threadId="t" />);
  expect(await screen.findByText("Session usage · not recorded")).toBeVisible();
  expect(screen.queryByText("Session Unknown · provider reported no usage")).toBeNull();
});

it("keeps Unknown and a measured zero apart in the strip and the popover", async () => {
  setUsage({ total_tokens: 43_520, context_window: 128_000 });
  vi.mocked(api.usageSessions).mockResolvedValueOnce(
    sessionPage({ turns: null, steps: null, cumulative_tokens: null, cache_hit: null, speed_tokens_per_second: null, unknown: true }),
  );
  const { unmount } = render(<ContextUsageStrip threadId="t" />);
  expect(await screen.findByText("Session Unknown · provider reported no usage")).toBeVisible();
  await userEvent.click(screen.getByRole("button", { name: /Two readings: context 34% used, session Unknown tokens/ }));
  expect(await screen.findByText("The provider reported no usage; Unknown is not zero.")).toBeVisible();
  unmount();

  vi.mocked(api.usageSessions).mockResolvedValueOnce(
    sessionPage({ turns: 0, steps: 0, cumulative_tokens: 0, cache_hit: null, speed_tokens_per_second: null, measured_zero: true, unknown: false }),
  );
  render(<ContextUsageStrip threadId="t" />);
  expect(await screen.findByText("Session 0 tokens · not started")).toBeVisible();
  await userEvent.click(screen.getByRole("button", { name: /Two readings: context 34% used, session 0 tokens/ }));
  expect(await screen.findByText("No call has run in this session yet: a measured zero.")).toBeVisible();
});
