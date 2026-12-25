import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { openRun } from "../codemode/openRun";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useUi } from "../../product/state/ui";
import { Transcript } from "./Transcript";
import { Minimap } from "./view/Minimap";
import { ThreadFind } from "./view/ThreadFind";
import type { Approval } from "../../api/types";
import { forgetOpenState } from "../../ui/openState";
import { useWorkspace } from "../../product/state/workspace";
import { LedgerPin } from "./session/LedgerPin";
import { findMatches } from "./view/threadSearch";
import { rangesIn } from "./view/ThreadFind";
import { emptyLog } from "../../product/timeline/projection";
import type { ApprovalItem, MessageItem, ThreadItem, ToolItem } from "../../product/timeline/types";
import { useThreadLogs } from "../../product/state/threadLogs";
import { arrangeTimeline } from "../../product/timeline/timeline";
import { transcriptFor } from "./timeline/transcriptRegistry";
import { estimateRow, sizesFor } from "./timeline/windowing";

/**
 * jsdom has no layout, so this gives the transcript a small one: every `.item` is HEIGHT tall
 * unless a test says otherwise, rows stack with the 16px gap under a 24px top padding, and the
 * scroller is VIEW tall with a settable scrollTop. It is enough to check what is mounted and
 * where the view sits, which is what windowing decides.
 */
const VIEW = 600;
const HEIGHT = 100;
const heights = new Map<string, number>();
let width = 800;
let deferScroll = false;
let callbacks: ResizeObserverCallback[] = [];

const stackHeight = (children: Element[]): number =>
  children.reduce((sum, child) => sum + blockHeight(child) + 16, 0);
function blockHeight(child: Element): number {
  const key = (child as HTMLElement).dataset?.entry;
  if (key) return heights.get(key) ?? HEIGHT;
  return Number.parseFloat((child as HTMLElement).style?.height || "0") || 0;
}

function layout() {
  const proto = HTMLElement.prototype;
  const scrollTops = new WeakMap<Element, number>();
  Object.defineProperty(proto, "scrollTop", {
    configurable: true,
    get(this: HTMLElement) {
      return scrollTops.get(this) ?? 0;
    },
    set(this: HTMLElement, value: number) {
      const max = Math.max(0, (this as HTMLElement).scrollHeight - VIEW);
      scrollTops.set(this, Math.min(max, Math.max(0, value)));
      if (!deferScroll) this.dispatchEvent(new Event("scroll"));
    },
  });
  Object.defineProperty(proto, "clientHeight", { configurable: true, get: () => VIEW });
  Object.defineProperty(proto, "clientWidth", { configurable: true, get: () => width });
  Object.defineProperty(proto, "scrollHeight", {
    configurable: true,
    get(this: HTMLElement) {
      if (!this.classList.contains("transcript")) return 0;
      const inner = this.querySelector(".transcript-inner");
      return 24 + stackHeight([...(inner?.children ?? [])]) - 16 + 24;
    },
  });
  proto.getBoundingClientRect = function (this: HTMLElement) {
    const make = (top: number, height: number) => ({ top, bottom: top + height, height, left: 0, right: 800, width: 800, x: 0, y: top, toJSON: () => ({}) }) as DOMRect;
    if (this.classList.contains("transcript")) return make(0, VIEW);
    const scroller = this.closest(".transcript") as HTMLElement | null;
    // Anything inside a row sits at the row's top; only the rows themselves are laid out here.
    const inside = this.closest(".item");
    if (inside && inside !== this) return make(inside.getBoundingClientRect().top, 20);
    const parent = this.parentElement;
    if (!scroller || !parent) return make(0, 0);
    const before = [...parent.children].slice(0, [...parent.children].indexOf(this));
    return make(24 + stackHeight(before) - scroller.scrollTop, blockHeight(this));
  };
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(callback: ResizeObserverCallback) {
        callbacks.push(callback);
      }
      observe() {}
      unobserve() {}
      disconnect() {}
    },
  );
  Element.prototype.scrollIntoView = function (this: HTMLElement, options?: boolean | ScrollIntoViewOptions) {
    const scroller = this.closest(".transcript") as HTMLElement | null;
    const block = typeof options === "object" ? options.block : "start";
    if (!scroller) return;
    const lead = block === "center" ? VIEW / 2 - HEIGHT / 2 : 0;
    scroller.scrollTop = this.getBoundingClientRect().top + scroller.scrollTop - lead;
  };
}

const message = (key: string, role: "user" | "assistant", text: string, runId: string, done = true, ts = "2026-01-01T00:00:00Z"): MessageItem => ({
  kind: "message",
  key: `msg:${key}`,
  seq: 0,
  ts,
  runId,
  role,
  text,
  done,
});

/** Turn n: your prompt and the answer, as two rows. */
function turns(count: number): ThreadItem[] {
  return Array.from({ length: count }, (_, n) => [
    message(`u${n}`, "user", `Question ${n}`, `r${n}`),
    message(`a${n}`, "assistant", `Answer ${n}`, `r${n}`),
  ]).flat();
}

const load = (threadId: string, items: ThreadItem[]) =>
  useThreadLogs.setState((state) => ({ logs: { ...state.logs, [threadId]: { ...emptyLog, items } } }));

const scroller = () => screen.getByRole("log", { name: "Thread messages" });
const later = () => new Date(Date.now() + 60_000).toISOString();
const mountedRows = () => document.querySelectorAll(".transcript .item").length;
const mountedKeys = () => [...document.querySelectorAll<HTMLElement>(".transcript .item")].map((row) => row.dataset.entry);
const scrollTo = (top: number) => act(() => { scroller().scrollTop = top; });
const resize = () =>
  act(() => {
    const rows = [...document.querySelectorAll<HTMLElement>(".transcript .item")].map((target) => ({ target }) as unknown as ResizeObserverEntry);
    callbacks.forEach((callback) => callback(rows, {} as ResizeObserver));
  });

beforeEach(() => {
  heights.clear();
  deferScroll = false;
  width = 800;
  callbacks = [];
  layout();
  // The windowed rows need an animation frame for find; run it at once.
  vi.stubGlobal("requestAnimationFrame", (run: FrameRequestCallback) => setTimeout(() => run(0), 0));
  vi.stubGlobal("cancelAnimationFrame", (id: number) => clearTimeout(id));
});
afterEach(() => {
  forgetOpenState();
  vi.unstubAllGlobals();
  useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} });
  useUi.setState({ messageReveal: null });
});

describe("Transcript windowing", () => {
  it("uses a shorter buffer at rest and restores the full window while reading", () => {
    load("t-buffer", turns(500));
    render(<Transcript threadId="t-buffer" active={false} />);
    const atEnd = mountedRows();
    expect(atEnd).toBeLessThan(12);
    scrollTo(0);
    expect(mountedRows()).toBeGreaterThan(atEnd);
    expect(screen.getByText("Question 0")).toBeInTheDocument();
  });

  it("keeps the full scroll height with fewer than 40 mounted rows across 10,000 messages", () => {
    const items = turns(5_000);
    load("t-window", items);
    render(<Transcript threadId="t-window" active={false} />);
    expect(mountedKeys()).toContain("msg:a4999");
    expect(mountedRows()).toBeLessThan(40);
    // The page is as tall as if every row were mounted: each row at its measured height, or at its
    // estimate until it has been on screen, with the 16px gaps and the column's 24px padding.
    const sizes = sizesFor("t-window");
    let expected = 24 + 24 - 16;
    for (const entry of arrangeTimeline(items, {}, null)) expected += (sizes.get(entry.key) ?? estimateRow(entry)) + 16;
    expect(scroller().scrollHeight).toBe(expected);
  });

  it("opens at the end of the thread", () => {
    load("t-end", turns(500));
    render(<Transcript threadId="t-end" active={false} />);
    expect(scroller().scrollTop).toBe(scroller().scrollHeight - VIEW);
    expect(mountedKeys()).toContain("msg:a499");
    expect(screen.getByText("Answer 499")).toBeInTheDocument();
    expect(screen.queryByText("Question 0")).not.toBeInTheDocument();
  });

  it("mounts the rows of the new place after a long scroll and drops the old ones", () => {
    load("t-far", turns(500));
    render(<Transcript threadId="t-far" active={false} />);
    scrollTo(0);
    expect(screen.getByText("Question 0")).toBeInTheDocument();
    expect(screen.queryByText("Answer 499")).not.toBeInTheDocument();
    expect(mountedRows()).toBeLessThan(40);
  });

  it("pauses streaming follow while reading and resumes it with one jump", async () => {
    load("t-stream", turns(100));
    const { rerender } = render(<Transcript threadId="t-stream" active />);
    const end = () => scroller().scrollHeight - VIEW;
    expect(scroller().scrollTop).toBe(end());
    heights.set("msg:a99", 400); // streaming text wraps onto more lines
    resize();
    expect(scroller().scrollTop).toBe(end());
    scrollTo(2000);
    expect(screen.getByRole("button", { name: "Jump to latest" })).toBeInTheDocument();
    const reading = scroller().scrollTop;
    heights.set("msg:a99", 900);
    resize();
    rerender(<Transcript threadId="t-stream" active />);
    expect(scroller().scrollTop).toBe(reading);
    await userEvent.click(screen.getByRole("button", { name: "Jump to latest" }));
    expect(scroller().scrollTop).toBe(end());
    heights.set("msg:a99", 1200);
    resize();
    expect(scroller().scrollTop).toBe(end());
    expect(screen.queryByRole("button", { name: "Jump to latest" })).not.toBeInTheDocument();
  });

  it("lets go of the end for a jump to the top even when no earlier scroll event was seen", () => {
    load("t-first", turns(300));
    // The scroll events of opening at the end never reach the view, as when a frame coalesces them.
    deferScroll = true;
    render(<Transcript threadId="t-first" active={false} />);
    deferScroll = false;
    scrollTo(0);
    expect(screen.getByRole("button", { name: "Jump to latest" })).toBeInTheDocument();
  });

  it("Jump to latest returns to the end from a far scroll", async () => {
    load("t-jump", turns(300));
    render(<Transcript threadId="t-jump" active={false} />);
    scrollTo(500);
    await userEvent.click(screen.getByRole("button", { name: "Jump to latest" }));
    expect(scroller().scrollTop).toBe(scroller().scrollHeight - VIEW);
    expect(screen.queryByRole("button", { name: "Jump to latest" })).not.toBeInTheDocument();
    expect(screen.getByText("Answer 299")).toBeInTheDocument();
  });

  it("x-chat-long: a very long thread draws one Jump to latest button only away from the end, with no load-earlier row or new count", async () => {
    load("t-frame-long", turns(300));
    render(<Transcript threadId="t-frame-long" active={false} />);
    expect(screen.queryByRole("button", { name: "Jump to latest" })).not.toBeInTheDocument();
    scrollTo(500);
    const jump = screen.getByRole("button", { name: "Jump to latest" });
    expect(screen.getAllByRole("button", { name: /Jump to latest/ })).toHaveLength(1);
    expect(screen.queryByText(/earlier messages/)).not.toBeInTheDocument();
    expect(screen.queryByText(/\d+ new/)).not.toBeInTheDocument();
    await userEvent.click(jump);
    expect(screen.queryByRole("button", { name: "Jump to latest" })).not.toBeInTheDocument();
    expect(screen.getByText("Answer 299")).toBeInTheDocument();
  });

  it("keeps the row you are reading in place when rows above it turn out taller", () => {
    load("t-above", turns(300));
    render(<Transcript threadId="t-above" active={false} />);
    scrollTo(6000);
    const reading = mountedKeys().find((key) => document.querySelector<HTMLElement>(`[data-entry="${key}"]`)!.getBoundingClientRect().top >= 0)!;
    const before = document.querySelector<HTMLElement>(`[data-entry="${reading}"]`)!.getBoundingClientRect().top;
    // Rows above the view get a taller measurement: an image or a code block finished loading.
    for (const key of mountedKeys()) {
      const row = document.querySelector<HTMLElement>(`[data-entry="${key}"]`)!;
      if (row.getBoundingClientRect().top < before - 300) heights.set(key!, 260);
    }
    resize();
    const after = document.querySelector<HTMLElement>(`[data-entry="${reading}"]`)!.getBoundingClientRect().top;
    expect(after).toBeCloseTo(before, 0);
  });

  it("comes back to the same place after switching threads", () => {
    load("t-back", turns(300));
    const first = render(<Transcript threadId="t-back" active={false} />);
    scrollTo(8000);
    const top = mountedKeys().find((key) => document.querySelector<HTMLElement>(`[data-entry="${key}"]`)!.getBoundingClientRect().top >= 0)!;
    const topAt = document.querySelector<HTMLElement>(`[data-entry="${top}"]`)!.getBoundingClientRect().top;
    first.unmount();
    render(<Transcript threadId="t-back" active={false} />);
    const again = document.querySelector<HTMLElement>(`[data-entry="${top}"]`);
    expect(again).not.toBeNull();
    expect(again!.getBoundingClientRect().top).toBeCloseTo(topAt, 0);
    expect(screen.getByRole("button", { name: "Jump to latest" })).toBeInTheDocument();
  });

  it("brings a message far outside the window into view for a deep link", async () => {
    load("t-link", turns(500));
    render(<Transcript threadId="t-link" active={false} />);
    expect(screen.queryByText("Answer 7")).not.toBeInTheDocument();
    act(() => useUi.getState().revealMessage("t-link", "a7"));
    expect(await screen.findByText("Answer 7")).toBeInTheDocument();
    const row = document.querySelector<HTMLElement>('[data-entry="msg:a7"]')!;
    expect(row.getBoundingClientRect().top).toBeGreaterThanOrEqual(0);
    expect(row.getBoundingClientRect().top).toBeLessThan(VIEW);
    expect(row).toHaveAttribute("data-revealed", "true");
    expect(useUi.getState().messageReveal).toBeNull();
  });

  it("keeps the row with focus mounted while the view is far away", () => {
    load("t-focus", turns(300));
    render(<Transcript threadId="t-focus" active={false} />);
    scrollTo(0);
    const row = document.querySelector<HTMLElement>('[data-entry="msg:u0"]')!;
    row.tabIndex = 0;
    act(() => row.focus());
    scrollTo(30000);
    expect(mountedKeys()).toContain("msg:u0");
    expect(document.activeElement).toBe(row);
  });

  it("keeps both ends of a selection mounted so copy does not lose them", () => {
    load("t-select", turns(300));
    render(<Transcript threadId="t-select" active={false} />);
    scrollTo(0);
    const range = document.createRange();
    const start = screen.getByText("Question 0");
    range.setStart(start.firstChild!, 0);
    range.setEnd(start.firstChild!, 4);
    const selection = document.getSelection()!;
    selection.removeAllRanges();
    selection.addRange(range);
    act(() => {
      document.dispatchEvent(new Event("selectionchange"));
    });
    scrollTo(30000);
    expect(mountedKeys()).toContain("msg:u0");
    expect(document.getSelection()?.toString()).toBe("Ques");
  });

  it("keeps its log role and label, and its prompts landmark", () => {
    load("t-a11y", turns(50));
    render(<Transcript threadId="t-a11y" active={false} />);
    expect(scroller()).toHaveAttribute("tabindex", "0");
    expect(screen.getByRole("navigation", { name: "Prompts in this thread" })).toBeInTheDocument();
    expect(scroller()).toHaveAttribute("aria-live", "off");
  });

  it("has a spacer on each side of the window in the middle of a long thread, and nothing in them", () => {
    load("t-gaps", turns(500));
    render(<Transcript threadId="t-gaps" active={false} />);
    scrollTo(30000);
    const children = [...document.querySelectorAll(".transcript-inner > *")];
    const rows = children.filter((child) => child.classList.contains("item"));
    const gaps = children.filter((child) => child.getAttribute("aria-hidden") === "true");
    expect(gaps).toHaveLength(2);
    expect(children.indexOf(gaps[0]!)).toBeLessThan(children.indexOf(rows[0]!));
    expect(children.indexOf(gaps[1]!)).toBeGreaterThan(children.indexOf(rows.at(-1)!));
    for (const gap of gaps) {
      expect(gap).toBeEmptyDOMElement();
      expect(Number.parseFloat((gap as HTMLElement).style.height)).toBeGreaterThan(1000);
    }
  });

  it("skips re-measuring already cached rows when returning to a thread at the same width", () => {
    load("t-revisit", turns(50));
    const first = render(<Transcript threadId="t-revisit" active={false} />);
    first.unmount();

    const rects = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect");
    const second = render(<Transcript threadId="t-revisit" active={false} />);
    const rowReads = rects.mock.instances.filter((el) => el instanceof HTMLElement && el.classList.contains("item")).length;
    expect(rowReads).toBeLessThanOrEqual(1);
    rects.mockRestore();
    second.unmount();
  });

  it("does not attach a scroll listener or locate prompts in Minimap when fewer than two prompts exist", () => {
    const el = document.createElement("div");
    const add = vi.spyOn(el, "addEventListener");
    const locate = vi.fn(() => 0);
    render(<Minimap items={[{ key: "u0", text: "One", kind: "you" }]} scroller={{ current: el }} locate={locate} goTo={vi.fn()} revision={0} />);
    expect(add).not.toHaveBeenCalled();
    expect(locate).not.toHaveBeenCalled();
  });

  it("lets the prompts strip reach a prompt that is not mounted", async () => {
    load("t-mini", turns(400));
    render(<Transcript threadId="t-mini" active={false} />);
    const range = screen.getByRole("slider", { name: "Go to prompt" });
    expect(range).toHaveAttribute("max", "399");
    expect(screen.queryByText("Question 3")).not.toBeInTheDocument();
    fireEvent.change(range, { target: { value: "3" } });
    await waitFor(() => expect(document.querySelector('[data-entry="msg:u3"]')).not.toBeNull());
    const top = document.querySelector<HTMLElement>('[data-entry="msg:u3"]')!.getBoundingClientRect().top;
    expect(Math.abs(top)).toBeLessThan(HEIGHT);
  });
});

describe("Find in thread", () => {
  const find = async (threadId: string, text: string) => {
    render(
      <>
        <Transcript threadId={threadId} active={false} />
        <ThreadFind threadId={threadId} onClose={() => {}} />
      </>,
    );
    fireEvent.change(screen.getByRole("textbox", { name: "Find in thread" }), { target: { value: text } });
  };

  it("returns focus to the draft when Escape is pressed from a Find control", async () => {
    const onClose = vi.fn();
    const { rerender } = render(<textarea aria-label="Draft" defaultValue="Keep this" />);
    const draft = screen.getByRole("textbox", { name: "Draft" });
    draft.focus();
    rerender(
      <>
        <textarea aria-label="Draft" defaultValue="Keep this" />
        <ThreadFind threadId="t-return" onClose={onClose} />
      </>,
    );
    expect(screen.getByRole("textbox", { name: "Find in thread" })).toHaveFocus();
    screen.getByRole("button", { name: "Close find" }).focus();
    await userEvent.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalledOnce();
    expect(draft).toHaveFocus();
    expect(draft).toHaveValue("Keep this");
  });

  it("find: counts matches in rows that are not mounted and scrolls to each one", async () => {
    const items = turns(500);
    items[2] = message("a1", "assistant", "Answer 1 mentions zebra", "r1");
    items[998] = message("a499", "assistant", "Answer 499 also zebra", "r499");
    load("t-find", items);
    await find("t-find", "zebra");
    // Both matches count although only the end of the thread is mounted.
    expect(await screen.findByText("1/2")).toBeInTheDocument();
    expect(await screen.findByText("Answer 1 mentions zebra")).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Next match" }));
    expect(await screen.findByText("2/2")).toBeInTheDocument();
    expect(await screen.findByText("Answer 499 also zebra")).toBeInTheDocument();
    expect(screen.queryByText("Answer 1 mentions zebra")).not.toBeInTheDocument();
  });

  it("find: opens the capped log containing a match beyond the first twelve lines", async () => {
    const output = Array.from({ length: 30 }, (_, n) => n === 27 ? "needle" : `line ${n + 1}`).join("\n");
    load("t-find-output", foldedTurns(1, () => output));
    await find("t-find-output", "needle");
    expect(await screen.findByText("1/1")).toBeVisible();
    expect(await screen.findByRole("button", { name: /^Show less/ })).toHaveAttribute("aria-expanded", "true");
    expect(screen.getByRole("textbox", { name: "Find in thread" })).toHaveFocus();
  });

  it("find: reports no matches for text that is nowhere in the thread", async () => {
    load("t-none", turns(50));
    await find("t-none", "walrus");
    expect(await screen.findByText("0/0")).toBeInTheDocument();
  });

  it("find: marks your messages, failures and pending decisions on the minimap, and steps or closes find from the keyboard", async () => {
    const onClose = vi.fn();
    const ask: ApprovalItem = {
      kind: "approval",
      key: "approval:ask1",
      seq: 0,
      ts: "2026-01-01T00:00:00Z",
      runId: "r1",
      approval: {
        id: "ask1", thread_id: "t-find-map", run_id: "r1", kind: "tool", summary: "Run deploy?",
        detail: {}, state: "pending", decided_by: null, decided_at: null, created_at: "",
      } as Approval,
    };
    const items: ThreadItem[] = [
      message("u0", "user", "Check redirect", "r0"),
      message("a0", "assistant", "First redirect fix", "r0"),
      { kind: "notice", key: "n-fail", seq: 0, ts: "2026-01-01T00:00:00Z", runId: "r0", tone: "error", text: "Tests failed", code: null },
      message("u1", "user", "Check again", "r1"),
      ask,
      message("a1", "assistant", "Second redirect fix", "r1"),
    ];
    load("t-find-map", items);
    render(
      <>
        <Transcript threadId="t-find-map" active={false} />
        <ThreadFind threadId="t-find-map" onClose={onClose} />
      </>,
    );
    const minimap = screen.getByRole("navigation", { name: "Prompts in this thread" });
    expect(minimap.querySelectorAll("button")).toHaveLength(2);
    expect(minimap.querySelector('.minimap-mark[data-kind="failed"]')).not.toBeNull();
    expect(minimap.querySelector('.minimap-mark[data-kind="ask"]')).not.toBeNull();

    const input = screen.getByRole("textbox", { name: "Find in thread" });
    await userEvent.type(input, "redirect{Enter}");
    expect(await screen.findByText("2/3")).toBeInTheDocument();
    await userEvent.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalledTimes(1);
    // Note: ⌘F (chat.find) opens ThreadFind in ThreadView; "Related threads" (threads touching the same files) from the find frame is not built yet.
  });
});

const tool = (key: string, runId: string, output: string): ToolItem => ({
  kind: "tool", key, seq: 0, ts: "2026-01-01T00:00:00Z", runId, callId: key, name: "shell", args: "ls", output, result: output, done: true, exitCode: 0,
});

/** Turn n with a command in the middle, so it folds: prompt, fold, answer. */
function foldedTurns(count: number, output: (n: number) => string = () => "ok"): ThreadItem[] {
  return Array.from({ length: count }, (_, n) => [
    message(`u${n}`, "user", `Question ${n}`, `r${n}`),
    tool(`tool${n}`, `r${n}`, output(n)),
    message(`a${n}`, "assistant", `Answer ${n}`, `r${n}`),
  ]).flat();
}

describe("Rows keep what you opened", () => {
  it("keeps a fold open after its row scrolls out of the window and back", async () => {
    load("t-open", foldedTurns(200));
    render(<Transcript threadId="t-open" active={false} />);
    scrollTo(0);
    const fold = () => document.querySelector<HTMLElement>('[data-entry="fold:r0"] button.work-summary')!;
    expect(fold()).toHaveAttribute("aria-expanded", "false");
    await userEvent.click(fold());
    expect(fold()).toHaveAttribute("aria-expanded", "true");
    act(() => fold().blur()); // a row with focus stays mounted; this one is simply read and left
    scrollTo(30000);
    expect(document.querySelector('[data-entry="fold:r0"]')).toBeNull();
    scrollTo(0);
    expect(fold()).toHaveAttribute("aria-expanded", "true");
  });

  it("keeps a fold closed when it was never opened", () => {
    load("t-closed", foldedTurns(200));
    render(<Transcript threadId="t-closed" active={false} />);
    scrollTo(0);
    expect(document.querySelector('[data-entry="fold:r0"] button.work-summary')).toHaveAttribute("aria-expanded", "false");
    expect(document.querySelector('[data-entry="fold:r1"] button.work-summary')).toHaveAttribute("aria-expanded", "false");
  });
});

describe("Screen reader announcements", () => {
  it("announces a reply by its arrival, even when it lands below the window", () => {
    load("t-say", turns(300));
    render(<Transcript threadId="t-say" active={false} />);
    scrollTo(0);
    expect(document.querySelector(".sr-only[role=status]")).toHaveTextContent("");
    act(() =>
      load("t-say", [...turns(300), message("late", "assistant", "A new reply while you read up", "r-late", true, later())]),
    );
    expect(document.querySelector(".sr-only[role=status]")).toHaveTextContent("New reply from the agent");
  });

  it("stays quiet when rows only mount because you scrolled", () => {
    load("t-quiet", turns(300));
    render(<Transcript threadId="t-quiet" active={false} />);
    scrollTo(0);
    scrollTo(20000);
    scrollTo(5000);
    expect(document.querySelector(".sr-only[role=status]")).toHaveTextContent("");
  });
});

describe("Scroll targets", () => {
  it("finds a run far outside the window and scrolls to it", async () => {
    const run: ToolItem = {
      kind: "tool",
      key: "tool:far-run",
      seq: 0,
      ts: "2026-01-01T00:00:00Z",
      runId: "r-mid",
      callId: "call:far-run",
      name: "mcp__orbyn_engineering__orbyn_code_run",
      args: JSON.stringify({ code: "return 1" }),
      output: "",
      result: JSON.stringify({ status: "completed", runId: "run_far" }),
      done: true,
      exitCode: 0,
    };
    const items = turns(400);
    items.splice(400, 0, run);
    load("t-run-far", items);
    render(<Transcript threadId="t-run-far" active activeRunId="r-mid" />);
    scrollTo(0);
    expect(document.getElementById("cm-run-run_far")).toBeNull();
    const done = vi.fn();
    const stop = openRun("t-run-far", "run_far", done);
    await waitFor(() => expect(done).toHaveBeenCalledWith(true));
    const block = document.getElementById("cm-run-run_far");
    expect(block).not.toBeNull();
    // The block sits inside the run call's card, which is closed by default; the row around it is what the timeline
    // just brought into view. Focus on an open card is covered by the openRun tests.
    const row = block!.closest<HTMLElement>(".transcript .item");
    expect(row).not.toBeNull();
    expect(row!.getBoundingClientRect().top).toBeGreaterThanOrEqual(0);
    expect(row!.getBoundingClientRect().top).toBeLessThan(VIEW);
    stop();
  });

  it("aligns a far row once and then leaves the view alone while the thread streams", async () => {
    load("t-goal", turns(400));
    render(<Transcript threadId="t-goal" active />);
    const aligned = vi.spyOn(Element.prototype, "scrollIntoView");
    let arrived!: Promise<HTMLElement | null>;
    act(() => {
      arrived = transcriptFor("t-goal")!.reveal(300, "center");
    });
    await act(async () => { await arrived; });
    const calls = aligned.mock.calls.length;
    expect(calls).toBeGreaterThan(0);
    expect(calls).toBeLessThanOrEqual(3);
    // You scroll on; the last row grows as the reply streams. Nothing pulls the view back.
    scrollTo(scroller().scrollTop + 700);
    const place = scroller().scrollTop;
    heights.set("msg:a399", 900);
    resize();
    resize();
    expect(aligned.mock.calls.length).toBe(calls);
    expect(scroller().scrollTop).toBe(place);
    aligned.mockRestore();
  });

  it("gives way at once to wheel input", async () => {
    load("t-wheel", turns(400));
    render(<Transcript threadId="t-wheel" active={false} />);
    const aligned = vi.spyOn(Element.prototype, "scrollIntoView");
    let arrived!: Promise<HTMLElement | null>;
    act(() => {
      arrived = transcriptFor("t-wheel")!.reveal(300, "center");
      scroller().dispatchEvent(new Event("wheel"));
    });
    await act(async () => { await arrived; });
    expect(aligned).not.toHaveBeenCalled();
    aligned.mockRestore();
  });
});

describe("Following the end", () => {
  it("keeps a reader’s position when a streaming commit beats the scroll event", () => {
    load("t-pending", turns(100));
    render(<Transcript threadId="t-pending" active />);
    const top = scroller().scrollHeight - VIEW - 800;
    deferScroll = true;
    scrollTo(top);
    deferScroll = false;
    act(() => load("t-pending", turns(101)));
    expect(screen.getByRole("button", { name: "Jump to latest" })).toBeInTheDocument();
    expect(scroller().scrollTop).toBe(top);
  });

  it("stays on the end when the browser clamps the view after content shrinks", () => {
    load("t-clamp", turns(100));
    render(<Transcript threadId="t-clamp" active />);
    const end = scroller().scrollHeight - VIEW;
    expect(scroller().scrollTop).toBe(end);
    // The last row measures shorter, so the page gets 90px shorter and the browser pulls the view up.
    heights.set("msg:a99", 10);
    scrollTo(end - 90);
    expect(screen.queryByRole("button", { name: "Jump to latest" })).not.toBeInTheDocument();
  });

  it("lets go of the end when you scroll up by more than a shrink explains", () => {
    load("t-away", turns(100));
    render(<Transcript threadId="t-away" active />);
    const end = scroller().scrollHeight - VIEW;
    scrollTo(end - 600);
    expect(screen.getByRole("button", { name: "Jump to latest" })).toBeInTheDocument();
  });
});

describe("Selection across rows", () => {
  const selectFirst = () => {
    const start = screen.getByText("Question 0").firstChild!;
    const selection = document.getSelection()!;
    selection.removeAllRanges();
    selection.setBaseAndExtent(start, 0, start, 3);
    act(() => {
      document.dispatchEvent(new Event("selectionchange"));
    });
  };
  /** Drags the selection's far end to a row that is mounted at the current scroll position. */
  const extendTo = (text: string) => {
    document.getSelection()!.extend(screen.getByText(text).firstChild!, 3);
    act(() => {
      document.dispatchEvent(new Event("selectionchange"));
    });
  };

  it("keeps every row between the ends mounted when they are 200 rows apart or fewer", () => {
    load("t-short", turns(300));
    render(<Transcript threadId="t-short" active={false} />);
    scrollTo(0);
    selectFirst();
    scrollTo(14000); // around row 120
    const far = mountedKeys().find((key) => key?.startsWith("msg:a"))!;
    extendTo(`Answer ${far.slice(5)}`);
    scrollTo(60000);
    const keys = mountedKeys();
    expect(keys).toContain("msg:u0");
    expect(keys).toContain(far);
    expect(keys).toContain("msg:u30"); // a row in the middle that is nowhere near the view
  });

  it("keeps only the two ends of a selection longer than 200 rows", () => {
    load("t-long", turns(300));
    render(<Transcript threadId="t-long" active={false} />);
    scrollTo(0);
    selectFirst();
    scrollTo(40000); // around row 345
    const far = mountedKeys().find((key) => key?.startsWith("msg:a"))!;
    extendTo(`Answer ${far.slice(5)}`);
    scrollTo(0);
    scrollTo(60000);
    const keys = mountedKeys();
    expect(keys).toContain("msg:u0");
    expect(keys).toContain(far);
    expect(keys).not.toContain("msg:u90"); // between the ends, so a copy of this selection has a gap
  });
});

describe("The Ledger pin", () => {
  const pending = (id: string): Approval =>
    ({ id, thread_id: "t-pin", run_id: "r150", kind: "tool", summary: `Run ${id}?`, detail: {}, state: "pending", decided_by: null, decided_at: null, created_at: "" }) as Approval;

  it("brings an approval that is outside the window into view and focuses it", async () => {
    useUi.getState().setPrefs({ workspaceLayout: "ledger" });
    useWorkspace.setState({ approvals: { loading: false, error: null, data: [pending("x1")] } });
    const ask: ApprovalItem = { kind: "approval", key: "approval:x1", seq: 0, ts: "", runId: "r150", approval: pending("x1") };
    const items = turns(300);
    items.splice(300, 0, ask);
    load("t-pin", items);
    render(<Transcript threadId="t-pin" active={false} header={<LedgerPin threadId="t-pin" />} />);
    expect(document.querySelector(".approval[data-pending]")).toBeNull();
    await userEvent.click(screen.getByRole("button", { name: "Show" }));
    await waitFor(() => expect(document.activeElement).toBe(document.querySelector(".approval[data-pending]")));
    useUi.getState().setPrefs({ workspaceLayout: "console" });
  });
});

describe("Announcements, in detail", () => {
  const region = () => document.querySelector<HTMLElement>(".sr-only[role=status]")!;

  it("speaks again for a second reply with the same words", () => {
    load("t-twice", turns(5));
    render(<Transcript threadId="t-twice" active={false} />);
    const first = message("n1", "assistant", "One", "r-n1", true, later());
    act(() => load("t-twice", [...turns(5), first]));
    expect(region()).toHaveTextContent("New reply from the agent");
    const spoken = region().firstElementChild;
    act(() => load("t-twice", [...turns(5), first, message("n2", "assistant", "Two", "r-n2", true, later())]));
    expect(region()).toHaveTextContent("New reply from the agent");
    // A new node, so a screen reader hears it again rather than seeing no change.
    expect(region().firstElementChild).not.toBe(spoken);
  });

  it("does not announce history that loads after the transcript opened, then announces one new reply", () => {
    render(<Transcript threadId="t-late-log" active={false} />);
    act(() => load("t-late-log", turns(50)));
    expect(region()).toHaveTextContent("");
    act(() => load("t-late-log", [...turns(50), message("fresh", "assistant", "Fresh", "r-fresh", true, later())]));
    expect(region().textContent).toBe("New reply from the agent");
  });

  it("empties the region after a few seconds so it is not found stale", () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      load("t-clear", turns(5));
      render(<Transcript threadId="t-clear" active={false} />);
      act(() => load("t-clear", [...turns(5), message("n1", "assistant", "One", "r-n1", true, later())]));
      expect(region()).toHaveTextContent("New reply from the agent");
      act(() => {
        vi.advanceTimersByTime(5000);
      });
      expect(region()).toHaveTextContent("");
    } finally {
      vi.useRealTimers();
    }
  });
});

const details = (summary: string, body: string) => `<details>\n<summary>${summary}</summary>\n\n${body}\n</details>`;
const longPlan = (title: string) => `<proposed_plan>\n# ${title}\n${Array.from({ length: 40 }, (_, n) => `- Step ${n}`).join("\n")}\n</proposed_plan>`;
const diffItem = (runId: string): ThreadItem => ({
  kind: "diff", key: `diff:${runId}`, seq: 0, ts: "2026-01-01T00:00:00Z", runId, files: [{ path: "src/a.ts", additions: 1, deletions: 0 }],
});

describe("Everything a row opens is kept while it is away", () => {
  /** Opens something in a row, lets focus go, scrolls far away and back, and returns the row. */
  const awayAndBack = (key: string) => {
    act(() => (document.activeElement as HTMLElement | null)?.blur());
    scrollTo(30000);
    expect(document.querySelector(`[data-entry="${key}"]`)).toBeNull();
    scrollTo(0);
    return document.querySelector<HTMLElement>(`[data-entry="${key}"]`)!;
  };
  const scrollThread = (items: ThreadItem[], id: string) => {
    load(id, [...items, ...turns(300)]);
    render(<Transcript threadId={id} active={false} />);
    scrollTo(0);
  };

  it("a tool card inside a fold", async () => {
    scrollThread(foldedTurns(1), "t-tool");
    const fold = document.querySelector<HTMLElement>('[data-entry="fold:r0"]')!;
    await userEvent.click(fold.querySelector("button.work-summary")!);
    const rows = () => [...document.querySelectorAll<HTMLElement>('[data-entry="fold:r0"] button.tcr')];
    await userEvent.click(rows()[0]!);
    expect(rows().map((row) => row.getAttribute("aria-expanded"))).toEqual(["true"]);
    awayAndBack("fold:r0");
    expect(rows().map((row) => row.getAttribute("aria-expanded"))).toEqual(["true"]);
  });

  it("a plan card", async () => {
    scrollThread([message("p0", "assistant", longPlan("First"), "rx")], "t-plan");
    await userEvent.click(screen.getByRole("button", { name: "Expand plan" }));
    awayAndBack("msg:p0");
    expect(screen.getByRole("button", { name: "Collapse plan" })).toBeInTheDocument();
  });

  it("a <details> block", async () => {
    scrollThread([message("d0", "assistant", details("More notes", "Hidden detail"), "rx")], "t-details");
    const summary = () => document.querySelector<HTMLElement>('[data-entry="msg:d0"] .md-details button')!;
    await userEvent.click(summary());
    expect(summary()).toHaveAttribute("aria-expanded", "true");
    awayAndBack("msg:d0");
    expect(summary()).toHaveAttribute("aria-expanded", "true");
  });

  it("a diff summary's file list", async () => {
    scrollThread([diffItem("rx")], "t-diff");
    const count = () => document.querySelector<HTMLElement>('[data-entry="diff:rx"] button.diff-count')!;
    await userEvent.click(count());
    expect(count()).toHaveAttribute("aria-expanded", "true");
    awayAndBack("diff:rx");
    expect(count()).toHaveAttribute("aria-expanded", "true");
  });
});

describe("Open state is keyed by the item, not the row that holds it", () => {
  it("two messages in one folded turn do not share a <details> state", async () => {
    load("t-keys", [
      message("u0", "user", "Question", "r0"),
      message("m1", "assistant", details("Notes", "first body"), "r0"),
      message("m2", "assistant", details("Notes", "second body"), "r0"),
      message("a0", "assistant", "Done", "r0"),
    ]);
    render(<Transcript threadId="t-keys" active={false} />);
    await userEvent.click(document.querySelector<HTMLElement>("button.work-summary")!);
    const [first, second] = [...document.querySelectorAll<HTMLElement>(".md-details > button")];
    await userEvent.click(first!);
    expect(first).toHaveAttribute("aria-expanded", "true");
    expect(second).toHaveAttribute("aria-expanded", "false");
  });

  it("a revised plan does not inherit the earlier plan's expanded state", async () => {
    load("t-plans", [
      message("u0", "user", "Plan it", "r0"),
      message("p1", "assistant", longPlan("Plan"), "r0"),
      message("u1", "user", "Revise", "r1"),
      message("p2", "assistant", longPlan("Plan"), "r1"),
    ]);
    render(<Transcript threadId="t-plans" active={false} />);
    const [first] = screen.getAllByRole("button", { name: "Expand plan" });
    await userEvent.click(first!);
    expect(screen.getAllByRole("button", { name: "Expand plan" })).toHaveLength(1);
    expect(screen.getAllByRole("button", { name: "Collapse plan" })).toHaveLength(1);
  });

  it("a tool card stays open when its turn finishes and the row moves into the fold", async () => {
    const running: ThreadItem[] = [message("u0", "user", "Go", "r0"), tool("tool0", "r0", "output")];
    load("t-move", running);
    const view = render(<Transcript threadId="t-move" active activeRunId="r0" />);
    const card = () => document.querySelector<HTMLElement>("button.tcr")!;
    await userEvent.click(card());
    expect(card()).toHaveAttribute("aria-expanded", "true");
    act(() => load("t-move", [...running, message("a0", "assistant", "Done", "r0")]));
    view.rerender(<Transcript threadId="t-move" active={false} activeRunId={null} />);
    await userEvent.click(document.querySelector<HTMLElement>("button.work-summary")!);
    expect(card()).toHaveAttribute("aria-expanded", "true");
  });
});

describe("Find and what is on the page", () => {
  it("counts exactly as many matches as there are highlights once the row is open", async () => {
    const items: ThreadItem[] = [
      message("u0", "user", "needle in the question", "r0"),
      message("m1", "assistant", "see [the needle docs](https://example.com/needle) and **needle**\n\n```ts\nconst needle = 1\n```", "r0"),
      tool("tool0", "r0", "ran needle\n"),
      message("a0", "assistant", "Final needle", "r0"),
    ];
    load("t-count", items);
    render(<Transcript threadId="t-count" active={false} />);
    await userEvent.click(document.querySelector<HTMLElement>("button.work-summary")!);
    const counted = findMatches(arrangeTimeline(items, {}, null), "needle").length;
    const root = document.querySelector<HTMLElement>(".transcript")!;
    const painted = [...root.querySelectorAll<HTMLElement>(".transcript-inner > .item")].flatMap((row) => rangesIn(row, "needle"));
    expect(counted).toBe(6);
    expect(painted).toHaveLength(counted);
  });
});

describe("A new width", () => {
  it("drops the heights kept for rows out of the page and keeps those in it", () => {
    load("t-width", turns(300));
    render(<Transcript threadId="t-width" active={false} />);
    scrollTo(0);
    scrollTo(30000);
    const sizes = sizesFor("t-width");
    expect(sizes.get("msg:u0")).toBe(100); // measured while it was on screen, now unmounted
    width = 600;
    act(() => {
      callbacks.forEach((callback) => callback([], {} as ResizeObserver));
    });
    expect(sizes.get("msg:u0")).toBeUndefined();
    const mounted = mountedKeys()[0]!;
    expect(sizes.get(mounted)).toBe(100);
    expect(sizes.width).toBe(600);
  });
});

describe("A reply you switch into while it streams", () => {
  const region = () => document.querySelector<HTMLElement>(".sr-only[role=status]")!;

  it("is announced once when it finishes, though it began before the thread opened", () => {
    const history = turns(5);
    const streaming = message("live", "assistant", "Partway", "r-live", false); // began long before
    load("t-mid", [...history, streaming]);
    render(<Transcript threadId="t-mid" active activeRunId="r-live" />);
    expect(region()).toHaveTextContent("");
    act(() => load("t-mid", [...history, { ...streaming, text: "Partway through the answer" }]));
    expect(region()).toHaveTextContent("");
    act(() => load("t-mid", [...history, { ...streaming, text: "Partway through the answer, done", done: true }]));
    expect(region().textContent).toBe("New reply from the agent");
  });

  it("leaves history that arrives already finished silent", () => {
    render(<Transcript threadId="t-done-history" active={false} />);
    act(() => load("t-done-history", turns(20)));
    expect(region()).toHaveTextContent("");
  });
});

describe("Find skips what the cards add around their text", () => {
  it("keeps the count equal to the highlights for 'output', 'code' and 'none' in a group of tools", async () => {
    const bare: ToolItem = { ...tool("bare", "r0", ""), name: "mystery", args: "", result: null, output: "", done: true, exitCode: null };
    const items: ThreadItem[] = [
      message("u0", "user", "Go", "r0"),
      tool("t1", "r0", "the output line\n"),
      { ...tool("t2", "r0", ""), args: "", result: null, output: "", exitCode: null, name: "mystery2" },
      bare,
      message("a0", "assistant", "Done", "r0"),
    ];
    load("t-chrome", items);
    render(<Transcript threadId="t-chrome" active={false} />);
    await userEvent.click(document.querySelector<HTMLElement>("button.work-summary")!);
    const entries = arrangeTimeline(items, {}, null);
    const rows = [...document.querySelectorAll<HTMLElement>(".transcript-inner > .item")];
    // The page has "No output", "None" and "exit 0" in it; none of them is counted or painted.
    for (const word of ["output", "code", "none"]) {
      const painted = rows.flatMap((row) => rangesIn(row, word)).length;
      expect(findMatches(entries, word)).toHaveLength(painted);
    }
    expect(document.body.textContent).toContain("No output");
    expect(document.body.textContent).toContain("exit 0");
    expect(findMatches(entries, "output")).toHaveLength(1);
  });
});

describe("Compaction messages and dividers", () => {
  it("suppresses bare /compact user bubbles from transcript and minimap while rendering the compaction divider", () => {
    const items: ThreadItem[] = [
      message("u0", "user", "First prompt", "r0"),
      message("a0", "assistant", "First answer", "r0"),
      message("u1", "user", "/compact", "r1"),
      {
        kind: "notice",
        key: "notice:10",
        seq: 10,
        ts: "2026-01-01T00:01:00Z",
        runId: "r1",
        tone: "neutral",
        text: "Conversation compacted · 180,000 → 40,000 tokens",
        code: "context.compacted",
      },
      message("u2", "user", "/compact focus on auth", "r2"),
      message("a2", "assistant", "Compacted with focus", "r2"),
    ];
    useThreadLogs.setState({
      logs: { "t-cmp": { ...emptyLog, items } },
      prompts: { "t-cmp": [{ runId: "r3", text: "  /compact  " }] },
    });
    render(<Transcript threadId="t-cmp" active={false} />);
    expect(screen.queryByText("/compact")).toBeNull();
    expect(screen.getByText("/compact focus on auth")).toBeVisible();
    expect(screen.getByRole("separator", { name: "Conversation compacted · 180,000 → 40,000 tokens" })).toBeVisible();
    expect(screen.queryByRole("button", { name: /Go to prompt: \/compact$/ })).toBeNull();
    expect(screen.getByRole("button", { name: "Go to prompt: /compact focus on auth" })).toBeInTheDocument();
  });
});
