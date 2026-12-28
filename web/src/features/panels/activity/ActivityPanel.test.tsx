import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { invoiceSkillsLog, projects, threads } from "../../../../mock/fixtures";
import type { Thread, WireThreadEvent } from "../../../api/types";
import { useConnection } from "../../../product/state/connection";
import { parseRoute } from "../../../product/state/route";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { emptyLog } from "../../../product/timeline/projection";
import type { TimelineEntry, ToolItem } from "../../../product/timeline/types";
import { ActivityDestination, ActivityPanel } from "./ActivityPanel";
import { openActivityAt, openActivityDetails, openActivityWorkLog, useActivityTarget } from "./activityTarget";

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
  expect([...group.querySelectorAll("[role=radio]")].map((radio) => radio.textContent)).toEqual(["All", "Commands", "Edits", "Failures"]);
  expect(screen.getByRole("radio", { name: "All" })).toBeChecked();
  expect(screen.getByText("47s")).toBeVisible();
  expect(screen.getByText("3")).toBeVisible();
  expect(labels()).toEqual(["Shell command", "Shell command", "File read"]);
  await user.click(screen.getByRole("radio", { name: "Commands" }));
  expect(screen.getByRole("radio", { name: "Commands" })).toBeChecked();
  expect(labels()).toEqual(["Shell command", "Shell command"]);
  expect(screen.getByText("47s")).toBeVisible();
  expect(screen.getByText("3")).toBeVisible();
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
    expect(within(filter).getAllByRole("radio").map((radio) => radio.textContent)).toEqual(["All", "Commands", "Edits", "Failures"]);
    expect(within(filter).getByRole("radio", { name: "All" })).toBeChecked();
    expect(screen.getByText("7")).toBeVisible();
    expect(screen.getByText("1m 16s")).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "All events" }));
    // Newest first: the approval waiting on the person leads, then the calls back to the first read.
    expect(listed()).toEqual(["Approval requested", "Shell command", "Files changed", "File edit", "Shell command", "Files changed", "File edit", "Code search", "File read", "File read"]);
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
    expect(listed()).toEqual(["Shell command", "Shell command"]);
    await user.click(screen.getByRole("radio", { name: "Edits" }));
    expect(listed()).toEqual(["Files changed", "File edit", "Files changed", "File edit"]);
    await user.click(screen.getByRole("radio", { name: "All" }));
    await user.click(screen.getByRole("button", { name: "All events" }));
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
    fireEvent.click(screen.getByRole("button", { name: "All events" }));
    const shown = labels();
    expect(shown.length).toBeLessThanOrEqual(60);
    expect(document.querySelector(".timeline li")).toHaveAttribute("data-activity-seq", "2000");
    expect(screen.getByText("2000")).toBeVisible();
  });

  it("activity-long-thread: summarizes and mounts only the newest batch for a 10,000-row thread", () => {
    const entries = Array.from({ length: 10_000 }, (_, i) =>
      at(i + 1, `Tool: Read ${i + 1}`, i === 0 ? "2026-01-01T00:00:00Z" : "2026-01-01T00:05:00Z"),
    );
    load(entries);
    render(<ActivityPanel threadId="t" />);
    fireEvent.click(screen.getByRole("button", { name: "All events" }));
    const shown = labels();
    expect(shown.length).toBeLessThanOrEqual(60);
    expect(document.querySelector(".timeline li")).toHaveAttribute("data-activity-seq", "10000");
    expect(screen.getByText("10000")).toBeVisible();
    expect(screen.getByText("5m")).toBeVisible();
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
      fireEvent.click(screen.getByRole("button", { name: "All events" }));
      const first = labels().length;
      act(() => seen?.([{ isIntersecting: true }]));
      expect(labels().length).toBeGreaterThan(first);
      expect(document.querySelectorAll("[data-activity-seq]").length).toBe(120);
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

it("keeps the scroll position during streaming and names partial history", async () => {
  const user = userEvent.setup();
  const event = (seq: number) => at(seq, "Tool: Bash", "2026-12-13T10:00:00Z");
  useThreadLogs.setState({ streams: { t: { status: "reconnecting", failure: null } } });
  load([event(1)]);
  render(<div className="tabpanel" role="tabpanel"><ActivityPanel threadId="t" /></div>);
  const panel = screen.getByRole("tabpanel");
  expect(screen.getByText(/tool call loaded/)).toBeVisible();
  fireEvent.scroll(panel, { target: { scrollTop: 200 } });
  act(() => { load([event(1), event(2)]); });
  expect(labels()).toHaveLength(1);
  await user.click(screen.getByRole("button", { name: /1 newer event · Jump to live/ }));
  expect(labels()).toHaveLength(2);
});

it("bounds the mounted rows when jumping to an old event", () => {
  const timeline = Array.from({ length: 5000 }, (_, index) => at(index + 1, "Tool: Read", "2026-12-13T10:00:00Z"));
  load(timeline);
  render(<ActivityPanel threadId="t" initialSeq={83} />);
  expect(labels().length).toBeLessThanOrEqual(60);
  expect(document.querySelector('[data-activity-seq="83"] .timeline-label')).toHaveFocus();
});

function trustedSkillThread() {
  const thread = { ...threads().find((item) => item.id === "t-done")!, id: "t" };
  useConnection.setState({ remote: false });
  useWorkspace.setState({
    threads: { t: thread }, projects: { data: projects, loading: false, error: null },
    threadIds: { [thread.project_id]: { data: ["t"], loading: false, error: null } },
  });
  return thread;
}

it("opens Details in Activity and returns to Events for a targeted run", async () => {
  trustedSkillThread();
  render(<ActivityDestination threadId="t" sections={{
    details: <div role="group" aria-label="Thread details" />,
    linked: <div>Family tree</div>,
  }} />);
  const sections = within(screen.getByRole("group", { name: "Activity section" }));
  expect(sections.getByRole("button", { name: "Events" })).toHaveAttribute("aria-pressed", "true");
  act(() => openActivityDetails("t"));
  expect(screen.getByRole("group", { name: "Thread details" })).toBeVisible();
  await userEvent.click(sections.getByRole("button", { name: "Linked threads" }));
  expect(sections.getByRole("button", { name: "Linked threads" })).toHaveAttribute("aria-pressed", "true");
  expect(screen.queryByRole("group", { name: "Thread details" })).toBeNull();
  expect(screen.getByText("Family tree")).toBeVisible();
  act(() => openActivityAt("t", "run-1"));
  expect(sections.getByRole("button", { name: "Events" })).toHaveAttribute("aria-pressed", "true");
});

it("renders the Work log slot in ActivityDestination and focuses it via openActivityWorkLog", async () => {
  trustedSkillThread();
  useActivityTarget.setState({ pending: null, workLogTarget: null });
  const { rerender } = render(
    <ActivityDestination
      threadId="t"
      sections={{
        workLog: <div data-testid="chief-worklog-slot">Chief Work Log Content</div>,
        details: <div role="group" aria-label="Thread details" />,
        linked: <div>Family tree</div>,
      }}
    />,
  );
  const sections = within(screen.getByRole("group", { name: "Activity section" }));
  expect(sections.getAllByRole("button").map((btn) => btn.textContent)).toEqual([
    "Work log",
    "Events",
    "Details",
    "Linked threads",
  ]);
  expect(sections.getByRole("button", { name: "Events" })).toHaveAttribute("aria-pressed", "true");

  act(() => openActivityWorkLog("t", "run-9"));
  expect(sections.getByRole("button", { name: "Work log" })).toHaveAttribute("aria-pressed", "true");
  expect(screen.getByTestId("chief-worklog-slot")).toBeVisible();
  expect(useActivityTarget.getState().workLogTarget).toMatchObject({ threadId: "t", runId: "run-9" });

  act(() => openActivityAt("t", "run-1"));
  expect(useActivityTarget.getState().workLogTarget).toBeNull();
  expect(sections.getByRole("button", { name: "Events" })).toHaveAttribute("aria-pressed", "true");

  await userEvent.click(sections.getByRole("button", { name: "Details" }));
  expect(screen.queryByTestId("chief-worklog-slot")).toBeNull();
  await userEvent.click(sections.getByRole("button", { name: "Work log" }));
  expect(screen.getByTestId("chief-worklog-slot")).toBeVisible();

  // When the workLog slot is absent, Work log button is hidden and Activity falls back cleanly to Events.
  rerender(
    <ActivityDestination
      threadId="t"
      sections={{
        details: <div role="group" aria-label="Thread details" />,
        linked: <div>Family tree</div>,
      }}
    />,
  );
  expect(sections.queryByRole("button", { name: "Work log" })).toBeNull();
  expect(sections.getByRole("button", { name: "Events" })).toHaveAttribute("aria-pressed", "true");
});

it("eng2-skill-loaded: shows only scoped skill receipts, with source, revision and served bytes digest", async () => {
  const user = userEvent.setup();
  trustedSkillThread();
  const revision = "ab".repeat(20);
  const digest = "cd".repeat(32);
  const receipt = { skill_id: "invoice-export", source: "library", digest, library_revision: revision };
  const events = [
    { ...receipt, source: "device", library_revision: null, skill_id: "csv-review" },
    { ...receipt, digest: "invalid" },
    { ...receipt, source: "device" },
    { ...receipt, skill_id: "/private/foo" },
    { ...receipt, source: "unknown" },
    { ...receipt, skill_id: "draft", library_revision: null },
    receipt,
  ].map((value, seq) => ({
    thread_id: "t", run_id: "run", seq: seq + 2, ts: "2026-12-01T00:00:00Z",
    event: { type: "CUSTOM" as const, name: "skill.loaded", value },
  }));
  useThreadLogs.setState({ logs: { t: { ...emptyLog, events: [
    { ...events[0]!, seq: 1, event: { type: "RUN_STARTED", threadId: "t", runId: "run" } },
    ...events, { ...events[0]!, seq: 9, run_id: null },
    { ...events[0]!, seq: 10, event: { type: "CUSTOM", name: "skill.search", value: receipt } },
  ] } } });
  render(<ActivityPanel threadId="t" />);
  expect(labels()).toEqual(["Loaded · invoice-export", "Loaded · draft", "Loaded · csv-review"]);
  expect(screen.getByText("Library · Revision unknown")).toBeVisible();
  expect(screen.getByText("Device")).toBeVisible();
  expect(screen.queryByText(/memory used/i)).toBeNull();
  await user.click(screen.getAllByText("Skill details")[0]!);
  expect(screen.getByText(revision)).toBeVisible();
  expect(screen.getByText(digest)).toBeVisible();
  await user.click(screen.getByRole("radio", { name: "Commands" }));
  expect(screen.queryByText(/Loaded ·/)).toBeNull();
});

it("eng2-skill-extended: accepts referenced-file and truncation evidence and rejects inconsistent receipts", async () => {
  const user = userEvent.setup();
  trustedSkillThread();
  const revision = "ab".repeat(20);
  const delivered = "cd".repeat(32);
  const original = "ef".repeat(32);
  const base = { skill_id: "invoice-export", source: "library", digest: delivered, library_revision: revision };
  const extended = { ...base, file: "references/guide.md", original_digest: original, original_bytes: 500,
    delivered_bytes: 100, truncated: true, pinned: true, body_digest: original };
  const invalid = [
    { ...extended, truncated: true, original_digest: delivered },
    { ...extended, truncated: false, digest: original, original_digest: original, original_bytes: 100, delivered_bytes: 200 },
    { ...extended, file: "../escape" },
    { ...extended, file: "/private/work" },
    { ...extended, original_digest: "short" },
    { ...extended, delivered_bytes: -1 },
    { ...extended, pinned: "yes" },
    { ...extended, body: "private body" },
  ];
  const events = [extended, ...invalid].map((value, seq) => ({
    thread_id: "t", run_id: "run", seq: seq + 2, ts: "2026-12-01T00:00:00Z",
    event: { type: "CUSTOM" as const, name: "skill.loaded", value },
  }));
  useThreadLogs.setState({ logs: { t: { ...emptyLog, events: [
    { ...events[0]!, seq: 1, event: { type: "RUN_STARTED", threadId: "t", runId: "run" } },
    ...events,
  ] } } });
  render(<ActivityPanel threadId="t" />);
  expect(labels()).toEqual(["Loaded · invoice-export"]);
  await user.click(screen.getByText("Skill details"));
  expect(screen.getByText(delivered)).toBeVisible();
  expect(screen.queryByText(/private body/)).toBeNull();
});

it("retains each distinct load in Activity and removes open evidence immediately on loss of trust", async () => {
  const user = userEvent.setup();
  const thread = trustedSkillThread();
  const events: WireThreadEvent[] = invoiceSkillsLog().filter(({ run_id }) => run_id === "r-export")
    .map((wire) => ({ ...wire, thread_id: "t",
      event: wire.event.type === "RUN_STARTED" || wire.event.type === "RUN_FINISHED"
        ? { ...wire.event, threadId: "t" } : wire.event }));
  const setEvents = (rows: WireThreadEvent[]) => useThreadLogs.setState({
    logs: { t: { ...emptyLog, events: rows } },
  });
  setEvents(events);
  render(<ActivityPanel threadId="t" />);
  const both = () => expect(labels()).toEqual(["Loaded · invoice-export", "Loaded · invoice-export"]);
  const hidden = () => {
    expect(screen.queryByText(/Loaded · invoice-export/)).toBeNull();
    expect(screen.queryByText("Skill details")).toBeNull();
    expect(document.body).not.toHaveTextContent("7a".repeat(32));
  };
  both();
  for (const seq of [13, 14]) {
    const item = document.querySelector<HTMLElement>(`[data-activity-seq="${seq}"]`)!;
    await user.click(within(item).getByText("Skill details"));
    expect(within(item).getByText("7a".repeat(32))).toBeVisible();
  }
  const ready = { data: projects, loading: false, error: null };
  act(() => useWorkspace.setState({ projects: { ...ready, data: projects.map((project) => ({ ...project, trusted: false })) } }));
  hidden();
  act(() => useWorkspace.setState({ projects: ready }));
  both();
  act(() => useConnection.setState({ remote: true }));
  hidden();
  act(() => useConnection.setState({ remote: false }));
  both();
  act(() => useWorkspace.setState({ threads: { t: { ...thread, id: "stale" } } }));
  hidden();
  act(() => useWorkspace.setState({ threads: { t: thread } }));
  both();
  act(() => setEvents(events.slice(1)));
  hidden();
  act(() => setEvents([{ ...events[0]!, event: { type: "RUN_STARTED", threadId: "t", runId: "other" } }, ...events.slice(1)]));
  hidden();
});

it("shows both local dates across midnight, including years when the year changes", () => {
  const from = new Date(2026, 11, 31, 23, 55);
  const to = new Date(2027, 0, 1, 1, 10);
  const date = new Intl.DateTimeFormat(undefined, { month: "short", day: "numeric", year: "numeric" });
  useUi.setState({ timestampFormat: "24-hour" });
  load([at(1, "Tool: Read", from.toISOString()), at(2, "Tool: Read", to.toISOString())]);
  render(<ActivityPanel threadId="t" />);
  const totals = screen.getByText("2").parentElement;
  expect(totals).toHaveTextContent(`${date.format(from)} 23:55 – ${date.format(to)} 01:10`);
  expect(screen.getByText("1h 15m")).toBeVisible();
});

it("keeps a same-day call range compact", () => {
  useUi.setState({ timestampFormat: "24-hour" });
  load([at(1, "Tool: Read", new Date(2026, 11, 13, 9).toISOString()),
    at(2, "Tool: Read", new Date(2026, 11, 13, 13, 31).toISOString())]);
  render(<ActivityPanel threadId="t" />);
  expect(screen.getByText("2").parentElement).toHaveTextContent("2 tool calls · 4h 31m · 09:00–13:31");
});

describe("contextual links from Activity rows", () => {
  beforeEach(() => {
    window.history.replaceState(null, "", "#/");
  });

  const toolItem = (overrides: Partial<ToolItem> & Pick<ToolItem, "seq" | "name">): ToolItem => ({
    kind: "tool",
    key: `call-${overrides.seq}`,
    callId: `call-${overrides.seq}`,
    runId: "run-1",
    ts: "2026-12-13T10:00:00Z",
    endedAt: "2026-12-13T10:00:01Z",
    args: "{}",
    output: "",
    result: "ok",
    done: true,
    exitCode: 0,
    ...overrides,
  });

  it("offers Open in Skills for skill receipt rows and navigates to the matching Skills route", async () => {
    const user = userEvent.setup();
    trustedSkillThread();
    const revision = "ab".repeat(20);
    const digest = "cd".repeat(32);
    useThreadLogs.setState({
      logs: {
        t: {
          ...emptyLog,
          events: [
            { thread_id: "t", run_id: "run", seq: 1, ts: "2026-12-01T00:00:00Z", event: { type: "RUN_STARTED", threadId: "t", runId: "run" } },
            {
              thread_id: "t", run_id: "run", seq: 2, ts: "2026-12-01T00:00:01Z",
              event: { type: "CUSTOM", name: "skill.loaded", value: { skill_id: "invoice-export", source: "library", digest, library_revision: revision } },
            },
            {
              thread_id: "t", run_id: "run", seq: 3, ts: "2026-12-01T00:00:02Z",
              event: { type: "CUSTOM", name: "skill.loaded", value: { skill_id: "csv-review", source: "device", digest, library_revision: null } },
            },
          ],
        },
      },
    });
    render(<ActivityPanel threadId="t" />);

    const libraryItem = document.querySelector<HTMLElement>('[data-activity-seq="2"]')!;
    await user.click(within(libraryItem).getByText("Skill details"));
    expect(within(libraryItem).queryByRole("button", { name: "Tools & connectors" })).toBeNull();
    expect(within(libraryItem).getByRole("button", { name: "Locate original event" })).toBeVisible();
    await user.click(within(libraryItem).getByRole("button", { name: "Open in Skills" }));
    expect(parseRoute(window.location.hash)).toEqual({ name: "skills", skill: "invoice-export" });

    const deviceItem = document.querySelector<HTMLElement>('[data-activity-seq="3"]')!;
    await user.click(within(deviceItem).getByText("Skill details"));
    await user.click(within(deviceItem).getByRole("button", { name: "Open in Skills" }));
    expect(parseRoute(window.location.hash)).toEqual({ name: "skills" });
  });

  it("offers Tools & connectors for failed tool calls and MCP/connector tool calls", async () => {
    const user = userEvent.setup();
    const failedBash = toolItem({ seq: 1, name: "Bash", args: '{"command":"npm test"}', result: "exit 1", exitCode: 1 });
    const mcpCall = toolItem({ seq: 2, name: "mcp__linear__list_issues", args: '{"team":"ENG"}', result: "[]" });
    useThreadLogs.setState({
      logs: {
        t: {
          ...emptyLog,
          items: [failedBash, mcpCall],
          timeline: [
            { seq: 1, ts: "2026-12-13T10:00:00Z", label: "Tool: Bash", detail: null, tone: "error", call: failedBash.key },
            { seq: 2, ts: "2026-12-13T10:00:02Z", label: "Tool: mcp__linear__list_issues", detail: null, tone: "neutral", call: mcpCall.key },
          ],
        },
      },
    });
    render(<ActivityPanel threadId="t" />);

    const failedItem = document.querySelector<HTMLElement>('[data-activity-seq="1"]')!;
    await user.click(within(failedItem).getByText("Show details"));
    expect(within(failedItem).queryByRole("button", { name: "Open in Skills" })).toBeNull();
    expect(within(failedItem).getByRole("button", { name: "Locate original event" })).toBeVisible();
    await user.click(within(failedItem).getByRole("button", { name: "Tools & connectors" }));
    expect(parseRoute(window.location.hash)).toEqual({ name: "plugins", plugin: "mcp" });

    window.history.replaceState(null, "", "#/");
    const mcpItem = document.querySelector<HTMLElement>('[data-activity-seq="2"]')!;
    await user.click(within(mcpItem).getByText("Show details"));
    await user.click(within(mcpItem).getByRole("button", { name: "Tools & connectors" }));
    expect(parseRoute(window.location.hash)).toEqual({ name: "plugins", plugin: "mcp" });
  });

  it("omits contextual links on non-tool, non-skill, and ordinary successful built-in rows", async () => {
    const user = userEvent.setup();
    const okRead = toolItem({ seq: 1, name: "Read", args: '{"file_path":"src/app.ts"}', result: "ok" });
    const longDetail = "Long assignment ".repeat(15);
    useThreadLogs.setState({
      logs: {
        t: {
          ...emptyLog,
          items: [okRead],
          timeline: [
            { seq: 1, ts: "2026-12-13T10:00:00Z", label: "Tool: Read", detail: null, tone: "neutral", call: okRead.key },
            { seq: 2, ts: "2026-12-13T10:00:05Z", label: "Assignment updated", detail: longDetail, tone: "neutral" },
          ],
        },
      },
    });
    render(<ActivityPanel threadId="t" />);
    await user.click(screen.getByRole("button", { name: "All events" }));

    const readItem = document.querySelector<HTMLElement>('[data-activity-seq="1"]')!;
    await user.click(within(readItem).getByText("Show details"));
    expect(within(readItem).queryByRole("button", { name: "Open in Skills" })).toBeNull();
    expect(within(readItem).queryByRole("button", { name: "Tools & connectors" })).toBeNull();
    expect(within(readItem).getByRole("button", { name: "Locate original event" })).toBeVisible();

    const longItem = document.querySelector<HTMLElement>('[data-activity-seq="2"]')!;
    await user.click(within(longItem).getByText("Original assignment"));
    expect(within(longItem).queryByRole("button", { name: "Open in Skills" })).toBeNull();
    expect(within(longItem).queryByRole("button", { name: "Tools & connectors" })).toBeNull();
    expect(within(longItem).getByRole("button", { name: "Locate original event" })).toBeVisible();
  });

  it("UX-545: reserves vertical focus-outline clearance inside the horizontal Activity section scroller", async () => {
    const user = userEvent.setup();
    render(
      <ActivityDestination
        threadId="t"
        sections={{ workLog: <p>Work log body</p>, details: <p>Details body</p>, linked: <p>Linked body</p> }}
      />,
    );
    const strip = screen.getByRole("group", { name: "Activity section" });
    expect(strip).toHaveClass("segment", "activity-sections");
    const detailsBtn = within(strip).getByRole("button", { name: "Details" });
    await user.click(detailsBtn);
    expect(detailsBtn).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByText("Details body")).toBeVisible();

    const css = readFileSync(resolve(process.cwd(), "src/features/panels/activity/ActivityPanel.css"), "utf8");
    expect(css).toMatch(/\.segment\.activity-sections\s*\{[^}]*padding:\s*4px;[^}]*overflow-x:\s*auto;/s);
    expect(css).toMatch(/\.segment\.activity-sections button:focus-visible\s*\{[^}]*outline:\s*2px solid var\(--color-focus\);[^}]*outline-offset:\s*1px;/s);
  });
});
