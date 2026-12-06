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
    const viewLogBtn = within(blockedRow).getByRole("button", { name: "View log" });
    expect(viewLogBtn).toHaveAttribute("aria-expanded", "false");
    await user.click(viewLogBtn);
    expect(within(blockedRow).getByRole("button", { name: "Hide log" })).toHaveAttribute("aria-expanded", "true");
    const logPre = within(blockedRow).getByLabelText("Fix redirect host check log");
    expect(logPre).toHaveTextContent("FAIL auth/redirect.test.ts");
    expect(logPre).toHaveAttribute("tabindex", "0");
    expect(logPre.closest('[role="cell"]')).toHaveAttribute("aria-colspan", "5");

    await user.click(within(blockedRow).getByRole("button", { name: "Copy log" }));
    expect(writeText).toHaveBeenCalledTimes(1);
    expect(writeText).toHaveBeenCalledWith(sampleHistory.entries[0]!.log);
    await waitFor(() => expect(useUi.getState().toasts.at(-1)?.text).toBe("Log copied"));

    await user.click(within(blockedRow).getByRole("button", { name: "Hide log" }));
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
    expect(screen.getByText("No review gate runs yet")).toBeVisible();
  });

  it("renders honest empty state with zero network requests when readHistory is absent or returns null", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    const view = render(<GateHistoryPage />);

    await act(async () => {
      await Promise.resolve();
    });
    expect(screen.getByText("No review gate runs yet")).toBeVisible();
    expect(screen.queryByRole("table", { name: "Review gate history" })).toBeNull();
    expect(fetchSpy).not.toHaveBeenCalled();

    act(() => {
      setGateApi({
        read: async () => null,
        readHistory: async () => null,
      });
    });
    await act(async () => {
      await Promise.resolve();
    });
    expect(screen.getByText("No review gate runs yet")).toBeVisible();

    act(() => {
      setGateApi({
        read: async () => null,
        readHistory: async () => ({
          periodLabel: "Last 7 days",
          counts: { reviews: 0, passed: 0, blocked: 0, overridden: 0 },
          entries: [],
        }),
      });
    });
    await waitFor(() => expect(screen.getByText("Last 7 days")).toBeVisible());
    expect(screen.getByText("No review gate runs yet")).toBeVisible();
    expect(fetchSpy).not.toHaveBeenCalled();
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

    // Switching back to provisional client resets cleanly.
    act(() => {
      setGateApi(null);
    });
    await waitFor(() => expect(screen.getByText("No review gate runs yet")).toBeVisible());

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
});
