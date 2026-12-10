import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Thread } from "../../../api/types";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { emptyLog } from "../../../product/timeline/projection";
import type { TimelineEntry } from "../../../product/timeline/types";
import { ActivityPanel } from "./ActivityPanel";

const at = (seq: number, label: string, ts: string): TimelineEntry => ({ seq, ts, label, detail: null, tone: "neutral" });
const load = (timeline: TimelineEntry[]) =>
  useThreadLogs.setState((state) => ({ logs: { ...state.logs, t: { ...emptyLog, timeline } } }));
const labels = () => [...document.querySelectorAll(".timeline .timeline-label")].map((label) => label.textContent);

beforeEach(() => useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} }));

it("x-activity-empty: says No activity yet, with no filters, before the agent makes its first call", () => {
  render(<ActivityPanel threadId="t" />);
  expect(screen.getByText("No activity yet")).toBeInTheDocument();
  expect(screen.queryByRole("radiogroup", { name: "Activity filter" })).toBeNull();
  expect(document.querySelector(".timeline")).toBeNull();
});

it("x-activity-filtered: filters the calls by kind, the summary keeps counting every call, and a kind with no match says so", async () => {
  const user = userEvent.setup();
  load([
    at(1, "Tool: Read", "2026-01-01T00:00:01Z"),
    at(2, "Tool: command", "2026-01-01T00:00:10Z"),
    at(3, "Tool: command", "2026-01-01T00:00:48Z"),
  ]);
  render(<ActivityPanel threadId="t" />);
  const group = screen.getByRole("radiogroup", { name: "Activity filter" });
  expect([...group.querySelectorAll("[role=radio]")].map((radio) => radio.textContent)).toEqual(["All", "Commands", "Edits"]);
  expect(screen.getByRole("radio", { name: "All" })).toBeChecked();
  expect(document.querySelector(".activity-summary")).toHaveTextContent("3 calls · 47s");
  expect(labels()).toEqual(["Tool: command", "Tool: command", "Tool: Read"]);
  await user.click(screen.getByRole("radio", { name: "Commands" }));
  expect(screen.getByRole("radio", { name: "Commands" })).toBeChecked();
  expect(labels()).toEqual(["Tool: command", "Tool: command"]);
  expect(document.querySelector(".activity-summary")).toHaveTextContent("3 calls · 47s");
  await user.click(screen.getByRole("radio", { name: "Edits" }));
  expect(screen.getByText("Nothing matches this filter")).toBeInTheDocument();
  expect(document.querySelector(".timeline")).toBeNull();
});

describe("panel-activity frames", () => {
  const thread = { id: "t", active_run: null } as unknown as Thread;
  const entry = (seq: number, ts: string, label: string, detail: string | null = null, tone: TimelineEntry["tone"] = "neutral"): TimelineEntry => ({ seq, ts, label, detail, tone });

  // The calls of the frame's thread, oldest first: seven calls over 1m 16s, an approval waiting at the end.
  const timeline: TimelineEntry[] = [
    entry(1, "2026-11-08T14:01:20Z", "Tool: Read"),
    entry(2, "2026-11-08T14:01:20Z", "Tool: Read"),
    entry(3, "2026-11-08T14:01:21Z", "Tool: Search"),
    entry(4, "2026-11-08T14:01:57Z", "Tool: Edit"),
    entry(5, "2026-11-08T14:01:57Z", "Files changed", "1 file"),
    entry(6, "2026-11-08T14:01:58Z", "Tool: Bash"),
    entry(7, "2026-11-08T14:02:12Z", "Tool: Edit"),
    entry(8, "2026-11-08T14:02:12Z", "Files changed", "1 file"),
    entry(9, "2026-11-08T14:02:36Z", "Tool: Bash"),
    entry(10, "2026-11-08T14:02:41Z", "Approval requested", "Run git push origin fix/login", "attention"),
  ];

  beforeEach(() => {
    useUi.setState({ timestampFormat: "24-hour" });
    useWorkspace.setState({ threads: { t: thread } });
    useThreadLogs.setState({ logs: { t: { ...emptyLog, timeline } }, streams: {}, prompts: {} });
  });

  const listed = () => screen.getAllByRole("listitem").map((item) => item.querySelector(".timeline-label")?.textContent);

  it("panel-activity: lists the thread's activity newest first with a clock time, and counts the calls and the time they took", () => {
    render(<ActivityPanel threadId="t" />);
    const filter = screen.getByRole("radiogroup", { name: "Activity filter" });
    expect(within(filter).getAllByRole("radio").map((radio) => radio.textContent)).toEqual(["All", "Commands", "Edits"]);
    expect(within(filter).getByRole("radio", { name: "All" })).toBeChecked();
    expect(screen.getByText("7 calls · 1m 16s")).toBeVisible();
    // Newest first: the approval waiting on the person leads, then the calls back to the first read.
    expect(listed()).toEqual(["Approval requested", "Tool: Bash", "Files changed", "Tool: Edit", "Tool: Bash", "Files changed", "Tool: Edit", "Tool: Search", "Tool: Read", "Tool: Read"]);
    const first = screen.getAllByRole("listitem")[0]!;
    expect(within(first).getByText("Run git push origin fix/login")).toBeVisible();
    expect(first).toHaveAttribute("data-tone", "attention");
    const clock = first.querySelector("time")!;
    expect(clock).toHaveAttribute("datetime", "2026-11-08T14:02:41Z");
    expect(clock.textContent).toMatch(/^\d{2}:\d{2}:\d{2}$/);
    expect(screen.getAllByText("1 file")).toHaveLength(2);
  });

  it("panel-activity: Commands and Edits filter the list, and a filter with no match says so", async () => {
    const user = userEvent.setup();
    render(<ActivityPanel threadId="t" />);
    await user.click(screen.getByRole("radio", { name: "Commands" }));
    expect(listed()).toEqual(["Tool: Bash", "Tool: Bash"]);
    await user.click(screen.getByRole("radio", { name: "Edits" }));
    expect(listed()).toEqual(["Files changed", "Tool: Edit", "Files changed", "Tool: Edit"]);
    await user.click(screen.getByRole("radio", { name: "All" }));
    expect(screen.getAllByRole("listitem")).toHaveLength(10);
    act(() => useThreadLogs.setState({ logs: { t: { ...emptyLog, timeline: [entry(1, "2026-11-08T14:01:20Z", "Tool: Read")] } } }));
    await user.click(await screen.findByRole("radio", { name: "Commands" }));
    expect(screen.getByText("Nothing matches this filter")).toBeVisible();
  });
});

describe("activity-long-thread", () => {
  const many = (n: number) => Array.from({ length: n }, (_, i) => at(i + 1, `Tool: Read ${i + 1}`, "2026-01-01T00:00:01Z"));

  it("activity-long-thread: mounts only the newest rows of a 2,000-row thread, newest first", () => {
    load(many(2000));
    render(<ActivityPanel threadId="t" />);
    const shown = labels();
    expect(shown.length).toBeLessThanOrEqual(60);
    expect(shown[0]).toBe("Tool: Read 2000");
    expect(document.querySelector(".activity-summary")).toHaveTextContent("2000 calls");
  });

  it("activity-long-thread: summarizes and mounts only the newest batch for a 10,000-row thread", () => {
    const entries = Array.from({ length: 10_000 }, (_, i) =>
      at(i + 1, `Tool: Read ${i + 1}`, i === 0 ? "2026-01-01T00:00:00Z" : "2026-01-01T00:05:00Z"),
    );
    load(entries);
    render(<ActivityPanel threadId="t" />);
    const shown = labels();
    expect(shown.length).toBeLessThanOrEqual(60);
    expect(shown[0]).toBe("Tool: Read 10000");
    expect(document.querySelector(".activity-summary")).toHaveTextContent("10000 calls · 5m");
  });

  it("activity-long-thread: mounts the next rows when the end of the list nears the view", () => {
    let seen: ((entries: { isIntersecting: boolean }[]) => void) | undefined;
    class Watch {
      constructor(callback: (entries: { isIntersecting: boolean }[]) => void) {
        seen = callback;
      }
      observe() {}
      disconnect() {}
    }
    vi.stubGlobal("IntersectionObserver", Watch);
    try {
      load(many(2000));
      render(<ActivityPanel threadId="t" />);
      const first = labels().length;
      act(() => seen?.([{ isIntersecting: true }]));
      expect(labels().length).toBeGreaterThan(first);
      expect(labels()[labels().length - 1]).not.toBe("Tool: Read 1");
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
