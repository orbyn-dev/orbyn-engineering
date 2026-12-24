import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TimelineRow } from "../timeline/items";
import { TimelineThread } from "../timeline/timelineThread";
import { rangesIn } from "../view/ThreadFind";
import type { ToolItem } from "../../../product/timeline/types";
import { entryText } from "../view/threadSearch";
import { callFindText } from "../tools/toolCalls";
import { forgetOpenState, OpenStateScope } from "../../../ui/openState";
import { arrangeTimeline, groupWork } from "../../../product/timeline/timeline";
import { useUi } from "../../../product/state/ui";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { emptyLog } from "../../../product/timeline/projection";

const make = (name: string, args: unknown, extra: Partial<ToolItem> = {}): ToolItem => ({
  kind: "tool",
  key: `tool:${name}:${Math.random()}`,
  callId: "c",
  seq: 1,
  runId: "r",
  ts: "2026-11-08T10:00:00.000Z",
  endedAt: "2026-11-08T10:00:03.900Z",
  name,
  args: JSON.stringify(args),
  output: "",
  result: "ok",
  done: true,
  exitCode: null,
  ...extra,
});

function Trail({ items, live = false }: { items: ToolItem[]; live?: boolean }) {
  return (
    <TimelineThread value="t1">
      <OpenStateScope value="t1">{groupWork(items).map((entry) => (
        <TimelineRow key={entry.key} entry={entry} live={live} tools={[]} />
      ))}</OpenStateScope>
    </TimelineThread>
  );
}

const openAll = async () => {
  for (let pass = 0; pass < 3; pass++) for (const row of rows()) if (row.getAttribute("aria-expanded") === "false") await act(async () => row.click());
};
const rows = () => [...document.querySelectorAll<HTMLButtonElement>("button.tcr")];

/** The thread's one run was interrupted, so its resultless calls are unknown rather than unanswered. */
const cancelRun = () =>
  useThreadLogs.setState((state) => ({
    logs: { ...state.logs, t1: { ...emptyLog, runs: { r: { startedAt: "2026-11-08T10:00:00.000Z", endedAt: "2026-11-08T10:00:09.000Z", outcome: "cancelled" } } } },
  }));

/** The thread's one run is still going, so its unfinished calls are not missing yet. */
const startRun = () =>
  useThreadLogs.setState((state) => ({
    logs: { ...state.logs, t1: { ...emptyLog, runs: { r: { startedAt: "2026-11-08T10:00:00.000Z", endedAt: null, outcome: null } } } },
  }));

beforeEach(() => {
  forgetOpenState();
  useThreadLogs.setState({ logs: {} });
});
afterEach(() => vi.restoreAllMocks());

describe("the trail of tool calls", () => {
  it("shows one command as one row with its duration, and one click shows its output", async () => {
    render(<Trail items={[make("Bash", { command: "git status --short" }, { exitCode: 0, result: " M a.ts" })]} />);
    const row = screen.getByRole("button", { name: "git status --short 3.9s" });
    expect(rows()).toHaveLength(1);
    await userEvent.click(row);
    expect(screen.getByText("M a.ts")).toBeInTheDocument();
  });

  it("marks a failed command with the design's Failed · exit code words, and says so to a screen reader", () => {
    render(<Trail items={[make("Bash", { command: "npm test" }, { exitCode: 1, result: "1 failed" })]} />);
    const row = screen.getByRole("button", { name: "npm test Failed · exit code 1" });
    expect(row).toHaveClass("s-fail");
    expect(row.querySelector(".du .fail")).toHaveTextContent(/^Failed$/);
    expect(row.querySelector(".du")).toHaveTextContent(/^Failed · exit code 1$/);
    // The outcome words replace the duration on the row; the block footer still keeps both.
    expect(row).not.toHaveTextContent("3.9s");
  });

  it("shows a running command with a spinner, and says it is running", () => {
    const running = make("Bash", { command: "npm test" }, { result: null, done: false, endedAt: undefined, output: "line" });
    render(<Trail items={[running]} live />);
    expect(rows()[0]).toHaveClass("s-run");
    expect(rows()[0]?.querySelector(".spin")).not.toBeNull();
    expect(rows()[0]).toHaveAccessibleName(/, running$/);
  });

  it("shows a call with no result as a muted row with a minus mark and the design's words", () => {
    render(<Trail items={[make("Bash", { command: "sleep 9" }, { result: null, done: false, endedAt: undefined })]} />);
    const row = rows()[0]!;
    expect(row).toHaveClass("s-stop");
    expect(row.querySelector(".tic .lucide-minus")).not.toBeNull();
    expect(row).toHaveAccessibleName("sleep 9 No result reported · ended without one");
    expect(row.querySelector(".du")).toHaveTextContent(/^No result reported · ended without one$/);
    expect(row.querySelector(".du")).not.toHaveTextContent(/\d+s/);
  });

  it("calls a resultless call outcome unknown when its run was interrupted", () => {
    interrupt();
    render(<Trail items={[make("Bash", { command: "npm run build" }, { result: null, done: false, endedAt: undefined })]} />);
    const row = rows()[0]!;
    expect(row.querySelector(".tic .lucide-minus")).not.toBeNull();
    expect(row).toHaveAccessibleName("npm run build Outcome unknown · run interrupted");
    expect(row.querySelector(".du")).toHaveTextContent(/^Outcome unknown · run interrupted$/);
  });

  it("reads a finished call that reported no outcome as outcome unknown", () => {
    render(<Trail items={[make("Bash", { command: "npm run build" }, { exitCode: null, result: "built" })]} />);
    expect(rows()[0]).toHaveAccessibleName("npm run build Outcome unknown");
    expect(rows()[0]!.querySelector(".du")).toHaveTextContent(/^Outcome unknown$/);
  });

  it("keeps the bare outcome word for an answered older-log call in a cancelled run", () => {
    interrupt();
    render(<Trail items={[make("Bash", { command: "npm run build" }, { exitCode: null, result: "built" })]} />);
    expect(rows()[0]).toHaveAccessibleName("npm run build Outcome unknown");
    expect(rows()[0]!.querySelector(".du")).toHaveTextContent(/^Outcome unknown$/);
  });

  it("shows a failed call with no exit code as Failed alone, never inventing one", () => {
    render(<Trail items={[make("Read", { file_path: "/p/a.ts" }, { outcome: "failure", result: "denied" })]} />);
    const row = rows()[0]!;
    expect(row).toHaveAccessibleName("Read /p/a.ts Failed");
    expect(row.querySelector(".du")).toHaveTextContent(/^Failed$/);
    expect(row).not.toHaveTextContent("exit code");
  });

  const ok = (command: string) => make("Bash", { command }, { exitCode: 0 });
  const failed = (command: string) => make("Bash", { command }, { exitCode: 1, result: "1 failed" });
  const noResult = (name: string, args: unknown) => make(name, args, { result: null, done: false, endedAt: undefined });
  const interrupt = cancelRun;

  it("tc-failed-collapsed: counts a collapsed group's failed calls apart and keeps its count, without naming the call or its exit code", () => {
    render(<Trail items={[ok("ls"), failed("npm test")]} />);
    const group = screen.getByRole("button", { name: "Ran 2 commands · 1 failed 7.8s, failed" });
    expect(group).toHaveAttribute("aria-expanded", "false");
    // The group keeps its kind icon and plain styling; only the failed count is danger.
    expect(group).not.toHaveClass("s-fail");
    expect(group.querySelector(".tic [aria-label='Tool call failed']")).toBeNull();
    expect(group.querySelector(".tic svg")).not.toBeNull();
    expect(group.querySelector(".tla")).toHaveTextContent("Ran 2 commands · 1 failed");
    expect(group.querySelector(".tlb")).toBeNull();
    expect(group.querySelector(".du")).toHaveTextContent(/^7\.8s$/);
  });

  it("keeps a single failed call's own failed styling, and only the count is danger on a group", async () => {
    const { unmount } = render(<Trail items={[failed("npm test")]} />);
    expect(rows()[0]).toHaveClass("s-fail");
    expect(rows()[0]!.querySelector("[aria-label='Tool call failed']")).not.toBeNull();
    unmount();
    render(<Trail items={[ok("ls"), failed("npm test")]} />);
    await userEvent.click(rows()[0]!);
    const call = screen.getByRole("button", { name: "npm test Failed · exit code 1" });
    expect(call).toHaveClass("s-fail");
    expect(call.querySelector("[aria-label='Tool call failed']")).not.toBeNull();
    expect(rows()[0]).not.toHaveClass("s-fail");
  });

  it("colours only the failed count, inside the verb, and still names the failed call in the opened list", async () => {
    render(<Trail items={[ok("ls"), failed("npm test")]} />);
    const group = rows()[0]!;
    await userEvent.click(group);
    const fail = group.querySelector(".tla .tla-fail");
    expect(fail).toHaveTextContent(/^1 failed$/);
    expect(group.querySelector(".tla")).toHaveTextContent(/^Ran 2 commands · 1 failed$/);
    expect(group.querySelector(".tln")).toBeNull();
    expect(screen.getByRole("button", { name: "npm test Failed · exit code 1" })).toBeInTheDocument();
  });

  it("says in the group row that a fetch ended without a result, and does not mark the row failed", () => {
    render(<Trail items={[make("WebFetch", { url: "https://example.com/a" }, { exitCode: 0 }), noResult("WebFetch", { url: "https://example.com/b" })]} />);
    const group = rows()[0]!;
    expect(group.querySelector(".tla")).toHaveTextContent("Fetched 2 pages · 1 no result reported");
    expect(group.querySelector(".tla-fail")).toBeNull();
    expect(group).not.toHaveClass("s-fail");
    expect(group).toHaveAccessibleName(/^Fetched 2 pages · 1 no result reported/);
  });

  it("calls a resultless command outcome unknown when its run was interrupted, not no result reported", () => {
    interrupt();
    render(<Trail items={[ok("ls"), noResult("Bash", { command: "npm run build" })]} />);
    expect(rows()[0]!.querySelector(".tla")).toHaveTextContent("Ran 2 commands · 1 outcome unknown");
    expect(rows()[0]).not.toHaveTextContent("no result reported");
  });

  it("shows only the failure count for a group that mixes failed, no-result and unknown calls", () => {
    render(
      <Trail
        items={[ok("npm test"), failed("npm run lint"), noResult("Bash", { command: "git fetch" }), make("Bash", { command: "npm run build" }, { exitCode: null, result: "built" })]}
      />,
    );
    const group = rows()[0]!;
    expect(group.querySelector(".tla")).toHaveTextContent(/^Ran 4 commands · 1 failed$/);
    expect(group).not.toHaveTextContent("no result reported");
    expect(group).not.toHaveTextContent("outcome unknown");
  });

  it("summary-outcomes: an open group shows each call's own outcome, and an interrupted call names its cause", async () => {
    // The build's run was interrupted; the fetch's run ended normally without a result for it.
    useThreadLogs.setState((state) => ({
      logs: { ...state.logs, t1: { ...emptyLog, runs: { r2: { startedAt: "2026-11-08T10:00:00.000Z", endedAt: "2026-11-08T10:00:09.000Z", outcome: "cancelled" } } } },
    }));
    render(
      <Trail
        items={[
          make("Bash", { command: "npm test auth" }, { exitCode: 0, endedAt: "2026-11-08T10:00:04.100Z" }),
          failed("npm run lint"),
          noResult("Bash", { command: "git fetch origin" }),
          make("Bash", { command: "npm run build" }, { result: null, done: false, endedAt: undefined, runId: "r2" }),
        ]}
      />,
    );
    const group = rows()[0]!;
    expect(group.querySelector(".tla")).toHaveTextContent(/^Ran 4 commands · 1 failed$/);
    await userEvent.click(group);
    expect(screen.getByRole("button", { name: "npm test auth 4.1s" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "npm run lint Failed · exit code 1" })).toHaveClass("s-fail");
    expect(screen.getByRole("button", { name: "git fetch origin No result reported · ended without one" })).toHaveClass("s-stop");
    expect(screen.getByRole("button", { name: "npm run build Outcome unknown · run interrupted" })).toBeInTheDocument();
  });

  it("keeps an edit group's diff stat and appends the outcome note", () => {
    const edit = (outcome?: "success") =>
      make("Edit", { file_path: "/w/a.ts", old_string: "a\nb", new_string: "a\nc\nd" }, { exitCode: null, ...(outcome ? { outcome } : {}) });
    const { unmount } = render(<Trail items={[edit("success"), edit("success")]} />);
    const stat = rows()[0]!.querySelector(".tln")?.textContent;
    expect(stat).toMatch(/^· \+\d+ [−-]\d+$/);
    expect(rows()[0]!.querySelector(".tla")).toHaveTextContent(/^Edited 1 file$/);
    unmount();
    render(<Trail items={[edit(), edit()]} />);
    expect(rows()[0]!.querySelector(".tla")).toHaveTextContent("Edited 1 file · 2 outcomes unknown");
    expect(rows()[0]!.querySelector(".tln")?.textContent).toBe(stat);
    expect(rows()[0]).toHaveAccessibleName(`Edited 1 file · 2 outcomes unknown ${stat} 7.8s`);
  });

  it("names the running call on a collapsed live group and says nothing about it as missing", () => {
    render(<Trail items={[ok("ls"), noResult("Bash", { command: "npm test" })]} live />);
    expect(rows()[0]!.querySelector(".tla")).toHaveTextContent(/^Running$/);
    expect(rows()[0]!.querySelector(".tlb")).toHaveTextContent("npm test");
  });

  it("starts a capped output at its first line, not its end", async () => {
    const output = Array.from({ length: 20 }, (_, n) => `line ${n}`).join("\n");
    render(<Trail items={[make("Bash", { command: "seq 20" }, { exitCode: 0, result: output })]} />);
    await openAll();
    expect(document.querySelector(".co.cap")).not.toBeNull();
    expect((document.querySelector(".co.cap") as HTMLElement).scrollTop).toBe(0);
    await userEvent.click(screen.getByRole("button", { name: /Show all 20 lines/ }));
    expect(document.querySelector(".co.cap")).toBeNull();
    expect(screen.getByRole("button", { name: /Show less/ })).toBeInTheDocument();
  });

  it("resets a capped block to its first line when a watched run ends, and after Show less", async () => {
    const output = Array.from({ length: 20 }, (_, n) => `line ${n}`).join("\n");
    const live = make("Bash", { command: "seq 20" }, { result: null, done: false, endedAt: undefined, output });
    const view = render(<Trail items={[live]} live />);
    await openAll();
    const block = () => document.querySelector(".co") as HTMLElement;
    block().scrollTop = 400;
    view.rerender(<Trail items={[{ ...live, result: output, done: true, exitCode: 0, endedAt: "2026-11-08T10:00:04.000Z" }]} />);
    expect(block()).toHaveClass("cap");
    expect(block().scrollTop).toBe(0);
    await userEvent.click(screen.getByRole("button", { name: /Show all 20 lines/ }));
    block().scrollTop = 120;
    await userEvent.click(screen.getByRole("button", { name: /Show less/ }));
    expect(block()).toHaveClass("cap");
    expect(block().scrollTop).toBe(0);
  });

  it("tc-long-lines: offers Wrap lines only when a line is wider than the block", async () => {
    const width = vi.spyOn(HTMLElement.prototype, "scrollWidth", "get");
    width.mockReturnValue(0);
    const first = render(<Trail items={[make("Bash", { command: "echo" }, { exitCode: 0, result: "short" })]} />);
    await openAll();
    expect(screen.queryByRole("button", { name: /Wrap lines/ })).toBeNull();
    first.unmount();
    forgetOpenState();
    width.mockImplementation(function (this: HTMLElement) {
      return this.classList.contains("co") ? 900 : 0;
    });
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockReturnValue(300);
    render(<Trail items={[make("Bash", { command: "echo" }, { exitCode: 0, result: "x".repeat(400) })]} />);
    await openAll();
    expect(await screen.findByRole("button", { name: /Wrap lines/ })).toBeInTheDocument();
  });

  it("tc-empty: says when a command printed nothing, and keeps the footer", async () => {
    render(<Trail items={[make("Bash", { command: "true" }, { exitCode: 0, result: "" })]} />);
    await openAll();
    expect(screen.getByText("No output")).toBeInTheDocument();
    expect(document.querySelector(".cf")).toHaveTextContent("exit 0");
  });

  it("copies the command and says Copied for a moment", async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    render(<Trail items={[make("Bash", { command: "git status" }, { exitCode: 0 })]} />);
    await openAll();
    await userEvent.click(screen.getByRole("button", { name: "Copy command" }));
    expect(writeText).toHaveBeenCalledWith("git status");
    expect(await screen.findByText("Copied")).toBeInTheDocument();
  });

  it("tc-focus: moves between rows with the arrow keys, opens with Right, closes with Left, and shows a key hint", async () => {
    render(<Trail items={[make("Bash", { command: "a" }, { exitCode: 0 }), make("Read", { file_path: "/x/f.ts" }), make("Grep", { pattern: "q" })]} />);
    const user = userEvent.setup();
    await user.tab();
    expect(rows()[0]).toHaveFocus();
    expect(screen.getByText("Copy command")).toBeInTheDocument();
    await user.keyboard("{ArrowRight}");
    expect(rows()[0]).toHaveAttribute("aria-expanded", "true");
    await user.keyboard("{ArrowLeft}");
    expect(rows()[0]).toHaveAttribute("aria-expanded", "false");
    await user.keyboard("{ArrowDown}");
    expect(rows()[1]).toHaveFocus();
    expect(screen.queryByText("Copy command")).toBeNull();
  });

  it("tc-focus: copies the focused command with C and says Copied", async () => {
    const user = userEvent.setup();
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    render(<Trail items={[make("Bash", { command: "git status" }, { exitCode: 0 })]} />);
    await user.tab();
    await user.keyboard("c");
    expect(writeText).toHaveBeenCalledWith("git status");
    expect(await screen.findByRole("status")).toHaveTextContent("Copied");
  });

  it("draws an edit as a small diff with its counts on the row", async () => {
    render(<Trail items={[make("Edit", { file_path: "/p/auth/redirect.ts", old_string: 'return "/home"', new_string: "const next = 1\nreturn next" })]} />);
    expect(rows()[0]).toHaveTextContent("+2 −1");
    await userEvent.click(rows()[0]!);
    expect(document.querySelectorAll(".hunk .add")).toHaveLength(2);
    expect(document.querySelectorAll(".hunk .del")).toHaveLength(1);
  });

  it("counts the files an edit group touched, not its calls", () => {
    const edit = (n: number) => make("Edit", { file_path: "/p/same.ts", old_string: `a${n}`, new_string: `b${n}` });
    render(<Trail items={[edit(1), edit(2), edit(3)]} />);
    expect(rows()[0]).toHaveTextContent("Edited 1 file");
  });

  it("reads a block of a read: numbered lines and Open in Code", async () => {
    render(<Trail items={[make("Read", { file_path: "/p/a.ts", offset: 12, limit: 2 }, { result: "    12→const a = 1\n    13→const b = 2" })]} />);
    expect(rows()[0]).toHaveTextContent("· lines 12–13");
    await userEvent.click(rows()[0]!);
    expect(screen.getByText("const a = 1")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Open in Code" })).toBeInTheDocument();
  });

  it("shows a new file's first lines with its total", async () => {
    render(<Trail items={[make("Write", { file_path: "/p/n.ts", content: "one\ntwo\nthree" }, { result: "File created successfully at: /p/n.ts" })]} />);
    expect(rows()[0]).toHaveTextContent("Created");
    await userEvent.click(rows()[0]!);
    expect(screen.getByText("two")).toBeInTheDocument();
    expect(document.querySelector(".cf")).toHaveTextContent("New file · 3 lines");
  });

  it("lists search results as path and text, capped at seven with the rest on request", async () => {
    const result = Array.from({ length: 10 }, (_, n) => `src/f${n}.ts:${n + 1}:match ${n}`).join("\n");
    render(<Trail items={[make("Grep", { pattern: "match" }, { result })]} />);
    expect(rows()[0]).toHaveTextContent("Searched for “match”");
    expect(rows()[0]).toHaveTextContent("· 10 results");
    await userEvent.click(rows()[0]!);
    expect(document.querySelector(".rs.cap7")).not.toBeNull();
    await userEvent.click(screen.getByRole("button", { name: /Show all 10 results/ }));
    expect(document.querySelector(".rs.cap7")).toBeNull();
  });

  it("lists a folder's entries, capped at six", async () => {
    const result = ["- /p/", ...Array.from({ length: 9 }, (_, n) => `  - file${n}.ts`)].join("\n");
    render(<Trail items={[make("LS", { path: "/p" }, { result })]} />);
    await userEvent.click(rows()[0]!);
    expect(document.querySelector(".rs.cap6")).not.toBeNull();
    expect(screen.getByRole("button", { name: /Show all \d+ entries/ })).toBeInTheDocument();
  });

  it("names an MCP call by server then tool and lists its arguments as pairs", async () => {
    render(<Trail items={[make("mcp__orbyn-memory__find", { query: "login redirect", limit: 5 }, { result: "2 entries" })]} />);
    expect(rows()[0]).toHaveTextContent("orbyn-memory");
    await userEvent.click(rows()[0]!);
    expect(document.querySelector(".kvs")).toHaveTextContent("login redirect");
  });

  it("draws a refused crew start as Start task, with Not started and the disk sentence from the numbers, never the answer's sentence", async () => {
    const refusal = {
      v: 0,
      code: "disk_low",
      message: "A different sentence that is not the disk one.",
      free_bytes: 3_400_000_000,
      floor_gb: 5,
    };
    render(
      <Trail
        items={[
          make(
            "mcp__orbyn_engineering__crew_start",
            { brief: { outcome: "Rename returnTo to next in the session code" }, answer_key: {} },
            { result: JSON.stringify(refusal), outcome: "failure" },
          ),
        ]}
      />,
    );
    const row = rows()[0]!;
    expect(row).toHaveTextContent(/Start task:\s*Rename returnTo to next in the session code/);
    expect(row).toHaveTextContent("Not started");
    await userEvent.click(row);
    expect(screen.getByText("Not started: 3.1 GB free, Crew needs 5 GB. Free space and try again.")).toBeVisible();
    expect(screen.queryByText(/A different sentence/)).toBeNull();
  });

  it("still writes the disk sentence when a refused crew start's own message is empty", async () => {
    render(
      <Trail
        items={[
          make(
            "mcp__orbyn_engineering__crew_start",
            { brief: { outcome: "Use next in the auth redirect" }, answer_key: {} },
            { result: JSON.stringify({ v: 0, code: "disk_low", message: "", free_bytes: 640 * 1024 * 1024, floor_gb: 5 }), outcome: "failure" },
          ),
        ]}
      />,
    );
    await userEvent.click(rows()[0]!);
    expect(screen.getByText("Not started: 640 MB free, Crew needs 5 GB. Free space and try again.")).toBeVisible();
  });

  it("shows a subagent's task, falling back to its prompt, and its result", async () => {
    render(<Trail items={[make("Task", { subagent_type: "Explore", description: "", prompt: "Find every reader" }, { result: "4 files" })]} />);
    await userEvent.click(rows()[0]!);
    expect(document.querySelector(".kvs")).toHaveTextContent("Find every reader");
    expect(document.querySelector(".kvs")).toHaveTextContent("4 files");
  });

  it("opens a fetched page in the Browser only for an http or https address", async () => {
    const showInBrowser = vi.fn();
    const state = useUi.getState();
    vi.spyOn(useUi, "getState").mockReturnValue({ ...state, showInBrowser });
    vi.spyOn(useUi, "getState");
    for (const [url, shown] of [["https://example.com/a", true], ["file:///etc/passwd", false], ["javascript:alert(1)", false], ["chrome://settings", false]] as const) {
      forgetOpenState();
      const view = render(<Trail items={[make("WebFetch", { url }, { result: "text" })]} />);
      await userEvent.click(rows()[0]!);
      expect(screen.queryByRole("button", { name: "Open in Browser" }) !== null, url).toBe(shown);
      view.unmount();
    }
  });

  it("groups several searches, MCP calls or fetches into one counted row", () => {
    render(
      <Trail
        items={[make("Grep", { pattern: "a" }), make("Grep", { pattern: "b" }), make("Grep", { pattern: "c" }), make("mcp__s__t", {}), make("mcp__s__t", {}), make("WebFetch", { url: "https://a.b" }), make("WebFetch", { url: "https://c.d" })]}
      />,
    );
    const names = rows().map((row) => row.textContent);
    expect(names.some((name) => name?.includes("Searched the code 3 times"))).toBe(true);
    expect(names.some((name) => name?.includes("2 MCP calls"))).toBe(true);
    expect(names.some((name) => name?.includes("Fetched 2 pages"))).toBe(true);
  });

  it("opens the group with it when a second call joins a row that was open", async () => {
    const first = make("Read", { file_path: "/p/a.ts" }, { result: "    1→a" });
    const view = render(<Trail items={[first]} />);
    await userEvent.click(rows()[0]!);
    expect(rows()[0]).toHaveAttribute("aria-expanded", "true");
    view.rerender(<Trail items={[first, make("Read", { file_path: "/p/b.ts" }, { result: "    1→b" })]} />);
    expect(rows()[0]).toHaveTextContent("Read 2 files");
    expect(rows()[0]).toHaveAttribute("aria-expanded", "true");
    expect(rows()[1]).toHaveAttribute("aria-expanded", "true");
  });

  it("opens a new group for an open row after the rows remounted, and leaves a group someone closed shut", async () => {
    const first = make("Read", { file_path: "/p/a.ts" }, { result: "    1→a" });
    const second = make("Read", { file_path: "/p/b.ts" }, { result: "    1→b" });
    const alone = render(<Trail items={[first]} />);
    await userEvent.click(rows()[0]!);
    alone.unmount();
    // The thread's open state is kept; the rows mount again, now as a group.
    const joined = render(<Trail items={[first, second]} />);
    expect(rows()[0]).toHaveAttribute("aria-expanded", "true");
    await userEvent.click(rows()[0]!);
    expect(rows()[0]).toHaveAttribute("aria-expanded", "false");
    joined.unmount();
    render(<Trail items={[first, second]} />);
    expect(rows()[0]).toHaveAttribute("aria-expanded", "false");
  });

  it("opens the call's raw result from the footer, on every kind that has one", async () => {
    render(<Trail items={[make("Bash", { command: "ls" }, { exitCode: 0 })]} />);
    await openAll();
    await userEvent.click(screen.getByRole("button", { name: "Raw result" }));
    expect(await screen.findByRole("dialog", { name: "Item details" })).toBeInTheDocument();
  });

  it("x-chat-tool: offers Open full log for a capped output and opens the whole output in a dialog", async () => {
    const output = Array.from({ length: 20 }, (_, n) => `line ${n}`).join("\n");
    render(<Trail items={[make("Bash", { command: "seq 20" }, { exitCode: 0, result: output })]} />);
    await openAll();
    // The block is capped, so the last lines sit under the fade and are not reachable inline.
    expect(document.querySelector(".co.cap")).not.toBeNull();
    const open = screen.getByRole("button", { name: /Open full log/ });
    expect(open).toHaveTextContent("8 more lines");
    await userEvent.click(open);
    const dialog = await screen.findByRole("dialog", { name: "Full log" });
    expect(dialog).toHaveTextContent("line 19");
    await userEvent.click(within(dialog).getByRole("button", { name: "Close" }));
    expect(screen.queryByRole("dialog", { name: "Full log" })).toBeNull();
  });

  it("x-chat-tool: does not offer Open full log for a short output", async () => {
    render(<Trail items={[make("Bash", { command: "echo hi" }, { exitCode: 0, result: "hi\nthere" })]} />);
    await openAll();
    expect(screen.queryByRole("button", { name: /Open full log/ })).toBeNull();
  });

  it("x-chat-tool: does not reopen the full log after the thread unmounts with it open and comes back", async () => {
    const output = Array.from({ length: 20 }, (_, n) => `line ${n}`).join("\n");
    // One item kept across both renders: its key is stable, so the thread's retained bucket would carry a kept flag.
    const item = make("Bash", { command: "seq 20" }, { exitCode: 0, result: output });
    const first = render(<Trail items={[item]} />);
    await openAll();
    await userEvent.click(screen.getByRole("button", { name: /Open full log/ }));
    expect(await screen.findByRole("dialog", { name: "Full log" })).toBeInTheDocument();
    // The thread leaves the page with the dialog still open, then comes back within the bucket's retention.
    first.unmount();
    render(<Trail items={[item]} />);
    await openAll();
    expect(screen.queryByRole("dialog", { name: "Full log" })).toBeNull();
  });

  it("renders dropped-output sentinels as a calm muted note across search, list, read, write, and command blocks", async () => {
    const dropped = "[output not kept: this run has had many tools]";
    render(
      <Trail
        items={[
          make("Grep", {}, { result: dropped }),
          make("LS", { path: "/p/src" }, { result: dropped }),
          make("Read", { file_path: "/p/a.ts" }, { result: dropped }),
          make("Write", { file_path: "/p/new.ts", content: "one\ntwo" }, { result: dropped }),
          make("Bash", { cwd: "/p" }, { exitCode: 0, result: dropped }),
          make("Mystery", {}, { result: dropped }),
        ]}
      />,
    );
    expect(rows()[0]).not.toHaveTextContent("1 result");
    expect(rows()[1]).not.toHaveTextContent("1 entry");
    expect(rows()[3]).toHaveTextContent("Created");
    await openAll();
    expect(screen.getAllByText("Output not kept (this run had many tools)")).toHaveLength(5);
    expect(screen.getByText("Code search")).toBeInTheDocument();
    expect(screen.getByText("New file · 2 lines")).toBeInTheDocument();
    expect(screen.getByText("None")).toBeInTheDocument();
    expect(document.body.textContent).not.toContain("{}");
    expect(document.body.textContent).not.toContain(dropped);
  });

  it("renders compact dropped metadata with error and file summaries without raw JSON", async () => {
    const dropped = "[output not kept: this run has had many tools]";
    const compact = JSON.stringify({
      output: dropped,
      exitCode: 1,
      error: "cargo test failed on 1 test",
      metadata: {
        files: [{ relativePath: "src/lib.rs", additions: 5, deletions: 2, type: "update" }],
      },
    });
    render(<Trail items={[make("Bash", { command: "cargo test" }, { exitCode: 1, result: compact })]} />);
    await openAll();
    expect(screen.getByText("cargo test failed on 1 test")).toBeInTheDocument();
    expect(screen.getByText("src/lib.rs (+5 −2)")).toBeInTheDocument();
    expect(screen.getByText("Output not kept (this run had many tools)")).toBeInTheDocument();
  });
});

describe("Expand all and Collapse all", () => {
  const kinds = [
    make("Bash", { command: "a" }, { exitCode: 0 }),
    make("Read", { file_path: "/p/a.ts" }, { outcome: "success" }),
    make("Grep", { pattern: "q" }, { outcome: "success" }),
    make("Edit", { file_path: "/p/a.ts", old_string: "a", new_string: "b" }, { outcome: "success" }),
  ];
  const turn = (items: ToolItem[], said: readonly [string, string] = ["go", "done"]) => [
    { kind: "message" as const, key: "u", seq: 0, runId: "r", ts: "", role: "user", text: said[0], done: true },
    ...items,
    { kind: "message" as const, key: "a", seq: 99, runId: "r", ts: "", role: "assistant", text: said[1], done: true },
  ];
  const renderTurn = (items: ToolItem[], live = false, said?: readonly [string, string]) =>
    render(
      <TimelineThread value="t1">
        <OpenStateScope value="t1">
          {arrangeTimeline(turn(items, said), {}, null).map((entry) => (
            <TimelineRow key={entry.key} entry={entry} live={live} tools={[]} />
          ))}
        </OpenStateScope>
      </TimelineThread>,
    );

  it("tc-many: opens and folds every group of a turn with four or more", async () => {
    renderTurn(kinds);
    await userEvent.click(document.querySelector<HTMLElement>("button.work-summary")!);
    expect(screen.getByText("4 tool calls · 4 succeeded")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Expand all" }));
    expect(rows().map((row) => row.getAttribute("aria-expanded"))).toEqual(["true", "true", "true", "true"]);
    await userEvent.click(screen.getByRole("button", { name: "Collapse all" }));
    expect(rows().map((row) => row.getAttribute("aria-expanded"))).toEqual(["false", "false", "false", "false"]);
  });

  it("targets the rows the view shows when reasoning splits a run, and counts them as groups", async () => {
    const reasoning = { kind: "reasoning" as const, key: "think", seq: 3, runId: "r", ts: "", text: "hm", done: true };
    const a = make("Read", { file_path: "/p/a.ts" }, { outcome: "success" });
    const b = make("Read", { file_path: "/p/b.ts" }, { outcome: "success" });
    renderTurn([a, reasoning, b, make("Bash", { command: "x" }, { exitCode: 0 }), make("Grep", { pattern: "q" }, { outcome: "success" })] as never);
    await userEvent.click(document.querySelector<HTMLElement>("button.work-summary")!);
    expect(screen.getByText("4 tool calls · 4 succeeded")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Expand all" }));
    const open = rows().filter((row) => row.getAttribute("aria-expanded") === "true");
    expect(open.some((row) => row.textContent?.includes("a.ts"))).toBe(true);
    expect(open.some((row) => row.textContent?.includes("b.ts"))).toBe(true);
    expect(open.some((row) => row.textContent?.includes("Read 2 files"))).toBe(false);
  });

  it("counts a finished turn's calls by outcome, listing only the outcomes the turn has", async () => {
    renderTurn([
      make("Bash", { command: "npm test" }, { exitCode: 0 }),
      make("Read", { file_path: "/p/a.ts" }, { result: null, done: false, endedAt: undefined }),
      make("Edit", { file_path: "/p/b.ts", old_string: "a", new_string: "b" }, { outcome: "failure" }),
      make("Grep", { pattern: "q" }, { exitCode: null, result: "ok" }),
    ]);
    await userEvent.click(document.querySelector<HTMLElement>("button.work-summary")!);
    expect(screen.getByText("4 tool calls · 1 succeeded · 1 failed · 1 no result reported · 1 outcome unknown")).toBeInTheDocument();
  });

  it("calls a finished turn's resultless calls outcome unknown when its run was interrupted", async () => {
    cancelRun();
    renderTurn([
      make("Bash", { command: "npm test" }, { exitCode: 0 }),
      make("Read", { file_path: "/p/a.ts" }, { result: null, done: false, endedAt: undefined }),
      make("Grep", { pattern: "q" }, { outcome: "success" }),
      make("Edit", { file_path: "/p/b.ts", old_string: "a", new_string: "b" }, { outcome: "success" }),
    ]);
    await userEvent.click(document.querySelector<HTMLElement>("button.work-summary")!);
    expect(screen.getByText("4 tool calls · 3 succeeded · 1 outcome unknown")).toBeInTheDocument();
  });

  it("summary-outcomes: draws the count line under an open single-group trail, without the bulk controls", async () => {
    renderTurn([
      make("Bash", { command: "npm test" }, { exitCode: 0 }),
      make("Bash", { command: "npm run lint" }, { exitCode: 1, result: "1 failed" }),
      make("Bash", { command: "git fetch" }, { result: null, done: false, endedAt: undefined }),
      make("Bash", { command: "npm run build" }, { exitCode: null, result: "built" }),
    ]);
    await userEvent.click(document.querySelector<HTMLElement>("button.work-summary")!);
    expect(screen.getByText("4 tool calls · 1 succeeded · 1 failed · 1 no result reported · 1 outcome unknown")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Expand all" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Collapse all" })).toBeNull();
  });

  it("reads an older interrupted turn from its own ended run, not the page's later run", async () => {
    cancelRun();
    // The page reports a live run (a later one); this fold's run ended cancelled.
    renderTurn([
      make("Bash", { command: "npm test" }, { exitCode: 0 }),
      make("Read", { file_path: "/p/a.ts" }, { result: null, done: false, endedAt: undefined }),
      make("Grep", { pattern: "q" }, { outcome: "success" }),
      make("Edit", { file_path: "/p/b.ts", old_string: "a", new_string: "b" }, { outcome: "success" }),
    ], true);
    await userEvent.click(document.querySelector<HTMLElement>("button.work-summary")!);
    // The fold's run is over, so its missing call is unknown; it is not still running.
    expect(screen.getByText("4 tool calls · 3 succeeded · 1 outcome unknown")).toBeInTheDocument();
    expect(screen.queryByText("4 tool calls · 3 succeeded")).toBeNull();
  });

  it("keeps a genuinely running turn's unfinished call in the total, not in the missing counts", async () => {
    startRun();
    renderTurn([
      make("Bash", { command: "npm test" }, { exitCode: 0 }),
      make("Read", { file_path: "/p/a.ts" }, { result: null, done: false, endedAt: undefined }),
      make("Grep", { pattern: "q" }, { outcome: "success" }),
      make("Edit", { file_path: "/p/b.ts", old_string: "a", new_string: "b" }, { outcome: "success" }),
    ], true);
    await userEvent.click(document.querySelector<HTMLElement>("button.work-summary")!);
    expect(screen.getByText("4 tool calls · 3 succeeded")).toBeInTheDocument();
  });

  it("summary-work-group: names each kind of action with its count, counts failures apart, and totals only what the engine reported", async () => {
    const read = (name: string) => make("Read", { file_path: `/p/${name}.ts` }, { outcome: "success" });
    const edit = (name: string) => make("Edit", { file_path: `/p/${name}.ts`, old_string: "a", new_string: "b" }, { outcome: "success" });
    const failed = (command: string) => make("Bash", { command }, { exitCode: 1, result: "1 failed" });
    const noResult = (name: string, args: unknown) => make(name, args, { result: null, done: false, endedAt: undefined });
    const ask = "Run the tests, fix what fails and check the docs link.";
    const answer = "The failing test is fixed. I could not confirm the docs link: the page fetch returned no result.";
    renderTurn(
      [
        read("a"), read("b"), read("c"),
        edit("a"), edit("b"),
        ...["a", "b", "c", "d", "e"].map((n) => make("Bash", { command: `npm run step-${n}` }, { exitCode: 0 })),
        failed("npm test"),
        make("Grep", { pattern: "x" }, { outcome: "success" }), make("Grep", { pattern: "y" }, { outcome: "success" }), make("Grep", { pattern: "z" }, { outcome: "success" }),
        make("WebFetch", { url: "https://example.com/a" }, { exitCode: 0 }),
        noResult("WebFetch", { url: "https://example.com/b" }),
      ],
      false,
      [ask, answer],
    );
    expect(screen.getByText(ask)).toBeInTheDocument();
    expect(screen.getByText(answer)).toBeInTheDocument();
    await userEvent.click(document.querySelector<HTMLElement>("button.work-summary")!);
    // The group rows only: each names its kind and count. The failed command stays inside the "Ran"
    // group, so it reads the frame's "Ran 6 commands · 1 failed"; the two fetches read "Fetched 2 pages".
    const visible = rows().filter((row) => !row.closest("[hidden]"));
    const groups = visible.filter((row) => /^(Read|Edited|Ran|Searched) .*\d/.test(row.querySelector(".tla")?.textContent ?? ""));
    expect(groups.map((row) => row.querySelector(".tla")?.textContent)).toEqual([
      "Read 3 files",
      "Edited 2 files",
      "Ran 6 commands · 1 failed",
      "Searched the code 3 times",
    ]);
    // The two fetches stand as one visible row, outside the groups.
    const standalone = visible.filter((row) => !groups.includes(row));
    expect(standalone.map((row) => row.querySelector(".tla")?.textContent)).toEqual(["Fetched 2 pages · 1 no result reported"]);
    // The unanswered fetch is not drawn as a failure.
    expect(standalone.some((row) => row.querySelector(".tla-fail"))).toBe(false);
  });

  it("is not offered for a turn with fewer than four groups", async () => {
    renderTurn(kinds.slice(0, 3));
    await userEvent.click(document.querySelector<HTMLElement>("button.work-summary")!);
    expect(screen.queryByRole("button", { name: "Expand all" })).toBeNull();
  });
});

describe("find counts what a block shows", () => {
  const cases: [string, ToolItem][] = [
    ["a command", make("Bash", { command: "echo needle" }, { exitCode: 0, result: "needle out\nplain" })],
    ["a command with no text", make("Bash", { command: "" }, { exitCode: 0, result: "needle" })],
    ["a read", make("Read", { file_path: "/x/f.ts" }, { result: "     1→const needle = 1\n     2→const b = 2" })],
    ["an edit", make("Edit", { file_path: "/x/f.ts", old_string: "old needle", new_string: "new needle" })],
    ["a new file", make("Write", { file_path: "/x/f.ts", content: "needle\nsecond" }, { result: "File created successfully at: /x/f.ts" })],
    ["a search", make("Grep", { pattern: "needle" }, { result: "src/a.ts:1:needle here\nsrc/b.ts:2:other" })],
    ["a listing", make("LS", { path: "/x" }, { result: "- /x/\n  - needle.ts\n  - other.ts" })],
    ["a page fetch", make("WebFetch", { url: "https://example.com/needle" }, { result: "A \u001b[32mneedle\u001b[0m excerpt" })],
    ["an MCP call", make("mcp__srv__tool", { query: "needle" }, { result: "\u001b[1mneedle\u001b[0m result" })],
    ["a subagent", make("Task", { description: "", prompt: "needle prompt" }, { result: "\u001b[31mneedle\u001b[0m done" })],
    ["another tool", make("Mystery", { subject: "needle" }, { result: "needle result" })],
  ];
  it.each(cases)("%s: the highlights match the count", async (_name, item) => {
    const entries = groupWork([item]);
    render(<Trail items={[item]} />);
    await openAll();
    const counted = entries.map(entryText).join("\n").split("needle").length - 1;
    const painted = rangesIn(document.body, "needle").length;
    expect(painted).toBe(counted);
    expect(callFindText(item).join("\n").toLowerCase().split("needle").length - 1).toBe(counted);
  });
});
