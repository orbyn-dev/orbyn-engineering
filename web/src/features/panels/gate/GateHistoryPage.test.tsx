import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useUi } from "../../../product/state/ui";
import { GateHistoryPage } from "./GateHistoryPage";
import { notifyGateChanged, setGateApi } from "./gateClient";
import type { GateHistorySummary } from "./gateTypes";

const sampleHistory: GateHistorySummary = {
  periodLabel: "Last 7 days",
  counts: {
    reviews: 14,
    passed: 10,
    blocked: 2,
    overridden: 1,
  },
  errorNotice: {
    message: "One review couldn’t run: the reviewer model was signed out. Sign in again in Providers.",
    canOpenProviders: true,
  },
  entries: [
    {
      id: "run-1",
      title: "Fix redirect host check",
      branch: "fix/redirect-allowlist",
      whenLabel: "12m ago",
      outcome: "blocked",
      exitCode: 1,
      log: "FAIL auth/redirect.test.ts\nExpected safe redirect to reject external host",
      threadId: "thread-redirect-1",
    },
    {
      id: "run-2",
      title: "Tighten session token redaction",
      branch: "feat/redact-session-log",
      whenLabel: "2h ago",
      outcome: "passed",
      log: "PASS auth/session.test.ts\nAll 12 tests passed",
      threadId: "thread-session-2",
    },
    {
      id: "run-3",
      title: "Update retry backoff documentation",
      branch: "docs/retry-notes",
      whenLabel: "1d ago",
      outcome: "overridden",
    },
    {
      id: "run-4",
      title: "Verify provider sign-in guard",
      branch: "fix/provider-guard",
      whenLabel: "2d ago",
      outcome: "error",
      exitCode: 2,
      log: "ERR reviewer model signed out",
    },
  ],
};

beforeEach(() => {
  useUi.setState({ toasts: [] });
  window.location.hash = "#/gate";
});

afterEach(() => {
  setGateApi(null);
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("GateHistoryPage (Pass 551: t-gate-log)", () => {
  it("renders summary stats, all four outcomes, error banner, log toggle + copy, and thread links", async () => {
    const user = userEvent.setup();
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText },
      configurable: true,
    });

    setGateApi({
      read: async () => null,
      readHistory: async () => sampleHistory,
    });

    render(<GateHistoryPage />);

    const heading = screen.getByRole("heading", { name: "Review gate" });
    expect(heading).toHaveAttribute("data-page-title");
    expect(await screen.findByText("Last 7 days")).toBeVisible();

    const stats = screen.getByLabelText("Review gate summary");
    expect(stats).toHaveTextContent("Reviews14");
    expect(stats).toHaveTextContent("Passed10");
    expect(stats).toHaveTextContent("Blocked2");
    expect(stats).toHaveTextContent("Overridden1");

    const banner = screen.getByRole("alert");
    expect(banner).toHaveTextContent(
      "One review couldn’t run: the reviewer model was signed out. Sign in again in Providers.",
    );

    const table = screen.getByRole("table", { name: "Review gate history" });
    const rows = within(table).getAllByRole("row");
    expect(rows).toHaveLength(5);

    const blockedRow = rows[1]!;
    expect(blockedRow).toHaveTextContent("Fix redirect host check");
    expect(blockedRow).toHaveTextContent("fix/redirect-allowlist");
    expect(blockedRow).toHaveTextContent("12m ago");
    expect(blockedRow).toHaveTextContent("Blocked");
    expect(blockedRow).toHaveTextContent("exit code 1");
    expect(blockedRow.querySelector(".gate-hist-pill")).toHaveAttribute("data-outcome", "blocked");
    expect(blockedRow.querySelector(".gate-hist-branch")).toHaveTextContent("fix/redirect-allowlist");

    const passedRow = rows[2]!;
    expect(passedRow.querySelector(".gate-hist-pill")).toHaveAttribute("data-outcome", "passed");
    expect(passedRow).toHaveTextContent("Passed");

    const overriddenRow = rows[3]!;
    expect(overriddenRow.querySelector(".gate-hist-pill")).toHaveAttribute("data-outcome", "overridden");
    expect(overriddenRow).toHaveTextContent("Overridden");
    expect(within(overriddenRow).queryByRole("button", { name: /log/i })).toBeNull();

    const errorRow = rows[4]!;
    expect(errorRow.querySelector(".gate-hist-pill")).toHaveAttribute("data-outcome", "error");
    expect(errorRow).toHaveTextContent("Couldn’t run");
    expect(errorRow).toHaveTextContent("exit code 2");
    expect(within(errorRow).queryByRole("button", { name: "Verify provider sign-in guard" })).toBeNull();

    // Toggle inline log and copy it.
    const viewLogBtn = within(blockedRow).getByRole("button", { name: "View log: Fix redirect host check" });
    expect(viewLogBtn).toHaveAttribute("aria-expanded", "false");
    await user.click(viewLogBtn);
    expect(within(blockedRow).getByRole("button", { name: "Hide log: Fix redirect host check" })).toHaveAttribute("aria-expanded", "true");
    const logPre = within(blockedRow).getByLabelText("Fix redirect host check log");
    expect(logPre).toHaveTextContent("FAIL auth/redirect.test.ts");
    expect(logPre).toHaveAttribute("tabindex", "0");
    expect(logPre.closest('[role="cell"]')).toHaveAttribute("aria-colspan", "5");

    await user.click(within(blockedRow).getByRole("button", { name: "Copy log" }));
    expect(writeText).toHaveBeenCalledTimes(1);
    expect(writeText).toHaveBeenCalledWith(sampleHistory.entries[0]!.log);
    await waitFor(() => expect(useUi.getState().toasts.at(-1)?.text).toBe("Log copied"));

    await user.click(within(blockedRow).getByRole("button", { name: "Hide log: Fix redirect host check" }));
    expect(within(blockedRow).queryByLabelText("Fix redirect host check log")).toBeNull();

    // Navigate to thread from run title.
    await user.click(within(blockedRow).getByRole("button", { name: "Fix redirect host check" }));
    expect(window.location.hash).toBe("#/threads/thread-redirect-1");

    // Navigate to Providers from error banner.
    await user.click(within(banner).getByRole("button", { name: "Open Providers" }));
    expect(window.location.hash).toBe("#/settings/providers");
  });

  it("hides Open Providers button when canOpenProviders is false", async () => {
    setGateApi({
      read: async () => null,
      readHistory: async () => ({
        periodLabel: "Last 7 days",
        counts: { reviews: 1, passed: 0, blocked: 0, overridden: 0 },
        errorNotice: {
          message: "Reviewer model is unavailable.",
          canOpenProviders: false,
        },
        entries: [],
      }),
    });

    render(<GateHistoryPage />);

    const banner = await screen.findByRole("alert");
    expect(banner).toHaveTextContent("Reviewer model is unavailable.");
    expect(within(banner).queryByRole("button", { name: "Open Providers" })).toBeNull();
    expect(screen.getByText("No review gate runs")).toBeVisible();
  });

  it("issues zero requests when readHistory is absent, and fetches live /api/gate/history empty, populated, and retry states by default", async () => {
    const user = userEvent.setup();
    const fetchMock = vi.fn<typeof fetch>();
    vi.stubGlobal("fetch", fetchMock);

    // 1. Omitting readHistory issues zero network requests and shows honest empty state.
    setGateApi({ read: async () => null });
    const view = render(<GateHistoryPage />);
    await act(async () => {
      await Promise.resolve();
    });
    expect(screen.getByText("No review gate runs")).toBeVisible();
    expect(screen.queryByRole("table", { name: "Review gate history" })).toBeNull();
    expect(fetchMock).not.toHaveBeenCalled();

    // 2. Explicit readHistory returning null also shows empty state with zero fetch calls.
    act(() => {
      setGateApi({
        read: async () => null,
        readHistory: async () => null,
      });
    });
    await act(async () => {
      await Promise.resolve();
    });
    expect(screen.getByText("No review gate runs")).toBeVisible();
    expect(fetchMock).not.toHaveBeenCalled();

    // 3. Default client fetches GET /api/gate/history: empty response.
    fetchMock.mockResolvedValueOnce(
      new Response(
        JSON.stringify({
          period_label: "Last 7 days",
          counts: { reviews: 0, passed: 0, blocked: 0, overridden: 0 },
          entries: [],
        }),
        { status: 200 },
      ),
    );
    act(() => {
      setGateApi(null);
    });
    await waitFor(() => expect(screen.getByText("Last 7 days")).toBeVisible());
    expect(screen.getByText("No review gate runs")).toBeVisible();
    expect(fetchMock).toHaveBeenCalledTimes(1);
    expect(String(fetchMock.mock.calls[0]?.[0])).toBe("/api/gate/history");

    // 4. Default client fetches GET /api/gate/history: populated wire payload.
    const twelveMinAgo = Math.floor(Date.now() / 1000) - 12 * 60;
    fetchMock.mockResolvedValueOnce(
      new Response(
        JSON.stringify({
          period_label: "Last 7 days",
          counts: { reviews: 1, passed: 0, blocked: 1, overridden: 0 },
          entries: [
            {
              id: "sha256:abc",
              title: "Fix redirect host check",
              branch: "fix/redirect-allowlist",
              created_at_unix: twelveMinAgo,
              outcome: "blocked",
              exit_code: 1,
              log: "FAIL auth/redirect.test.ts",
              thread_id: "thread-redirect-1",
            },
          ],
          error_notice: {
            message: "One review couldn’t run.",
            can_open_providers: true,
          },
        }),
        { status: 200 },
      ),
    );
    act(() => {
      notifyGateChanged();
    });
    const row = await waitFor(() => within(screen.getByRole("table", { name: "Review gate history" })).getAllByRole("row")[1]!);
    expect(row).toHaveTextContent("Fix redirect host check");
    expect(row).toHaveTextContent("fix/redirect-allowlist");
    expect(row).toHaveTextContent("12m ago");
    expect(row).toHaveTextContent("Blocked");
    expect(row).toHaveTextContent("exit code 1");
    expect(screen.getByRole("alert")).toHaveTextContent("One review couldn’t run.");

    // 5. Failed /api/gate/history shows ErrorState and Retry recovers.
    fetchMock.mockResolvedValueOnce(
      new Response(JSON.stringify({ code: "internal", message: "Store unavailable." }), { status: 500 }),
    );
    act(() => {
      notifyGateChanged();
    });
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Couldn’t load review gate history");
    expect(alert).toHaveTextContent("Store unavailable.");

    fetchMock.mockResolvedValueOnce(
      new Response(
        JSON.stringify({
          period_label: "Last 7 days",
          counts: { reviews: 1, passed: 1, blocked: 0, overridden: 0 },
          entries: [
            {
              id: "sha256:def",
              title: "Retry succeeded",
              branch: "feat/retry-ok",
              created_at_unix: twelveMinAgo,
              outcome: "passed",
            },
          ],
        }),
        { status: 200 },
      ),
    );
    await user.click(within(alert).getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("Retry succeeded")).toBeVisible();
    view.unmount();
  });

  it("aborts stale reads on version bump and unmount and resets cleanly", async () => {
    const signals: AbortSignal[] = [];
    let resolveFirst: (value: GateHistorySummary | null) => void = () => {};
    let call = 0;

    setGateApi({
      read: async () => null,
      readHistory: (signal) => {
        if (signal) signals.push(signal);
        call += 1;
        if (call === 1) {
          return new Promise<GateHistorySummary | null>((resolve) => {
            resolveFirst = resolve;
          });
        }
        return Promise.resolve({
          periodLabel: "Last 24 hours",
          counts: { reviews: 1, passed: 1, blocked: 0, overridden: 0 },
          entries: [sampleHistory.entries[1]!],
        });
      },
    });

    const view = render(<GateHistoryPage />);
    expect(signals).toHaveLength(1);
    expect(signals[0]!.aborted).toBe(false);

    // Bump version before first read resolves: first signal must abort.
    act(() => notifyGateChanged());
    expect(signals).toHaveLength(2);
    expect(signals[0]!.aborted).toBe(true);
    expect(signals[1]!.aborted).toBe(false);

    // Resolving stale first promise must not overwrite second result.
    await act(async () => {
      resolveFirst(sampleHistory);
      await Promise.resolve();
    });

    await waitFor(() => expect(screen.getByText("Last 24 hours")).toBeVisible());
    expect(screen.queryByText("Fix redirect host check")).toBeNull();
    expect(screen.getByText("Tighten session token redaction")).toBeVisible();

    // Switching back to default client resets cleanly via /api/gate/history.
    vi.stubGlobal(
      "fetch",
      vi.fn(async () =>
        new Response(
          JSON.stringify({
            period_label: "Last 7 days",
            counts: { reviews: 0, passed: 0, blocked: 0, overridden: 0 },
            entries: [],
          }),
          { status: 200 },
        ),
      ),
    );
    act(() => {
      setGateApi(null);
    });
    await waitFor(() => expect(screen.getByText("No review gate runs")).toBeVisible());

    // Unmount aborts active signal when a new read is in-flight.
    let resolveThird: (value: GateHistorySummary | null) => void = () => {};
    act(() => {
      setGateApi({
        read: async () => null,
        readHistory: (signal) => {
          if (signal) signals.push(signal);
          return new Promise((resolve) => {
            resolveThird = resolve;
          });
        },
      });
    });
    expect(signals).toHaveLength(3);
    view.unmount();
    expect(signals[2]!.aborted).toBe(true);
    resolveThird(null);
  });

  it("SA-PAN-13: wires roving tabIndex and keyboard navigation on gate-hist-tabs", async () => {
    const user = userEvent.setup();
    setGateApi({ read: async () => null, readHistory: async () => sampleHistory });
    render(<GateHistoryPage embeddedInReviews />);
    await screen.findByText("Fix redirect host check");
    const pullsTab = screen.getByRole("tab", { name: "Pull requests" });
    const gateTab = screen.getByRole("tab", { name: "Review gate" });
    expect(pullsTab).toHaveAttribute("tabindex", "-1");
    expect(gateTab).toHaveAttribute("tabindex", "0");
    gateTab.focus();
    await user.keyboard("{ArrowLeft}");
    expect(pullsTab).toHaveFocus();
    expect(window.location.hash).toBe("#/pulls");
  });

  it("UX-484: shares column tracks via subgrid and reserves the log column across all rows", async () => {
    setGateApi({ read: async () => null, readHistory: async () => sampleHistory });
    render(<GateHistoryPage />);
    await screen.findByText("Fix redirect host check");

    const table = screen.getByRole("table", { name: "Review gate history" });
    const headers = within(table).getAllByRole("columnheader");
    expect(headers.map((h) => h.textContent?.trim())).toEqual(["Run", "Branch", "When", "Outcome", "Log"]);
    // Header Log cell stays in grid flow (sr-only is inside it, not on the columnheader itself).
    expect(headers[4]).not.toHaveClass("sr-only");
    expect(headers[4]!.querySelector(".sr-only")).toHaveTextContent("Log");

    // Every data row (including run-3 without a log) keeps all 5 cells so Outcome never shifts.
    const rows = within(table).getAllByRole("row").slice(1);
    for (const row of rows) {
      expect(within(row).getAllByRole("cell")).toHaveLength(5);
    }

    const css = readFileSync(join(process.cwd(), "src/features/panels/gate/gate.css"), "utf8");
    expect(css).toMatch(/\.gate-hist-table\s*\{[^}]*display:\s*grid;[^}]*grid-template-columns:/s);
    expect(css).toMatch(/\.gate-hist-row\s*\{[^}]*grid-template-columns:\s*subgrid;/s);
  });
});
