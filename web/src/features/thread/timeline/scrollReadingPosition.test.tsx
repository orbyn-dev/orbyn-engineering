import { act, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useUi } from "../../../product/state/ui";
import { Transcript } from "../Transcript";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { forgetOpenState } from "../../../ui/openState";
import { emptyLog } from "../../../product/timeline/projection";
import type { MessageItem, ThreadItem } from "../../../product/timeline/types";

const VIEW = 600;
const HEIGHT = 100;
// The layout stand-in replaces prototype accessors; keep the originals so no test file inherits them.
const proto = HTMLElement.prototype;
const original = {
  scrollTop: Object.getOwnPropertyDescriptor(proto, "scrollTop"),
  clientHeight: Object.getOwnPropertyDescriptor(proto, "clientHeight"),
  clientWidth: Object.getOwnPropertyDescriptor(proto, "clientWidth"),
  scrollHeight: Object.getOwnPropertyDescriptor(proto, "scrollHeight"),
  getBoundingClientRect: proto.getBoundingClientRect,
  scrollIntoView: Element.prototype.scrollIntoView,
};
let frameTimers = new Set<ReturnType<typeof setTimeout>>();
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
  // The windowed rows need an animation frame for find; schedule it on a tracked timer so a test
  // that ends early cannot leak a callback into the next test under load.
  frameTimers = new Set();
  vi.stubGlobal("requestAnimationFrame", (run: FrameRequestCallback) => {
    const id = setTimeout(() => { frameTimers.delete(id); run(0); }, 0);
    frameTimers.add(id);
    return id as unknown as number;
  });
  vi.stubGlobal("cancelAnimationFrame", (id: number) => {
    const timer = id as unknown as ReturnType<typeof setTimeout>;
    frameTimers.delete(timer);
    clearTimeout(timer);
  });
});
afterEach(() => {
  for (const timer of frameTimers) clearTimeout(timer);
  frameTimers.clear();
  callbacks = [];
  heights.clear();
  deferScroll = false;
  width = 800;
  // Restore the real DOM measurement prototypes before any other file in this worker runs.
  for (const key of ["scrollTop", "clientHeight", "clientWidth", "scrollHeight"] as const) {
    if (original[key]) Object.defineProperty(proto, key, original[key]!);
    else delete (proto as unknown as Record<string, unknown>)[key];
  }
  proto.getBoundingClientRect = original.getBoundingClientRect;
  Element.prototype.scrollIntoView = original.scrollIntoView;
  forgetOpenState();
  vi.unstubAllGlobals();
  useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} });
  useUi.setState({ messageReveal: null });
});

describe("Reading position across layout reflow", () => {
  it("keeps the reading row and offset when a disclosure or panel reflow moves the transcript", () => {
    load("t-reflow", turns(300));
    render(<Transcript threadId="t-reflow" active={false} />);
    scrollTo(6000);
    expect(scroller()).toHaveAttribute("data-following", "false");
    const reading = mountedKeys().find((key) => document.querySelector<HTMLElement>(`[data-entry="${key}"]`)!.getBoundingClientRect().top >= 0)!;
    const before = document.querySelector<HTMLElement>(`[data-entry="${reading}"]`)!.getBoundingClientRect().top;
    // The bot row / composer disclosure is a layout control: its click marks layout intent.
    // The reflow then moves scrollTop on its own (no wheel, touch or scroll key).
    const control = document.createElement("button");
    control.className = "crew-delrow";
    document.body.append(control);
    act(() => { control.dispatchEvent(new Event("pointerdown", { bubbles: true })); });
    resize();
    scrollTo(9000);
    expect(scroller()).toHaveAttribute("data-following", "false");
    const after = document.querySelector<HTMLElement>(`[data-entry="${reading}"]`)!.getBoundingClientRect().top;
    expect(after).toBeCloseTo(before, 0);
    expect(scroller().scrollTop).toBeLessThan(7000);
    expect(screen.getByRole("button", { name: "Jump to latest" })).toBeInTheDocument();
    control.remove();
  });

  it("still follows the end through a reflow when the reader is pinned at the bottom", () => {
    load("t-reflow-pin", turns(300));
    render(<Transcript threadId="t-reflow-pin" active={false} />);
    const end = () => scroller().scrollHeight - VIEW;
    expect(scroller()).toHaveAttribute("data-following", "true");
    expect(scroller().scrollTop).toBe(end());
    const control = document.createElement("button");
    control.className = "crew-disclosure";
    document.body.append(control);
    act(() => { control.dispatchEvent(new Event("pointerdown", { bubbles: true })); });
    resize();
    scrollTo(end());
    expect(scroller()).toHaveAttribute("data-following", "true");
    expect(scroller().scrollTop).toBe(end());
    expect(screen.queryByRole("button", { name: "Jump to latest" })).not.toBeInTheDocument();
    control.remove();
  });

  it("lets a real wheel scroll after a layout change move the reading place and unpin", () => {
    load("t-reflow-wheel", turns(300));
    render(<Transcript threadId="t-reflow-wheel" active={false} />);
    scrollTo(6000);
    const control = document.createElement("button");
    control.className = "crew-delrow";
    document.body.append(control);
    act(() => { control.dispatchEvent(new Event("pointerdown", { bubbles: true })); });
    resize();
    act(() => { scroller().dispatchEvent(new WheelEvent("wheel", { bubbles: true })); });
    scrollTo(9000);
    expect(scroller().scrollTop).toBeGreaterThan(8000);
    expect(scroller()).toHaveAttribute("data-following", "false");
    control.remove();
  });
});
