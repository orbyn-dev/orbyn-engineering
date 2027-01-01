import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useRef, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import { emptyLog } from "../../../../product/timeline/projection";
import type { TimelineEntry } from "../../../../product/timeline/timeline";
import type { MessageItem, ThreadItem, ToolItem } from "../../../../product/timeline/types";
import { setViewportWidth } from "../../../../test-support";
import { forgetOpenState } from "../../../../ui/openState";
import { Transcript } from "../../Transcript";
import { revealToolRow, scrollerScale, TRANSCRIPT_REVEAL_SCROLL_EVENT } from "../../trail/toolRowScroll";
import { useRowWindow } from "../useRowWindow";
import { ROW_GAP } from "../windowing";

const BASE = Date.parse("2026-11-08T10:00:00.000Z");
const at = (ms: number) => new Date(BASE + ms).toISOString();
const makeRect = (top: number, height: number, width = 319): DOMRect =>
  ({ top, bottom: top + height, height, left: 0, right: width, width, x: 0, y: top, toJSON: () => ({}) }) as DOMRect;

const tool = (key: string, seq: number, isBash: boolean): ToolItem => ({
  kind: "tool", key, callId: key, seq, runId: null, ts: at(0), endedAt: at(4000),
  name: isBash ? "Bash" : "Read",
  args: JSON.stringify(isBash ? { command: `echo ${key}` } : { file_path: `src/${key}.ts` }),
  output: "", result: "ok", done: true, exitCode: 0, outcome: "success",
});

function buildTranscriptItems(tailPairs = 0): ThreadItem[] {
  const msg = (key: string, role: "user" | "assistant", text: string, runId: string): MessageItem =>
    ({ kind: "message", key: `msg:${key}`, seq: 0, ts: at(0), runId, role, text, done: true });
  const head = Array.from({ length: 4 }, (_, i) => [msg(`u${i}`, "user", `Q${i}`, `rh${i}`), msg(`a${i}`, "assistant", `A${i}`, `rh${i}`)]).flat();
  const tools = Array.from({ length: 13 }, (_, i) => tool(`t${i}`, i + 1, i % 2 === 0));
  const tail = Array.from({ length: tailPairs }, (_, i) => [msg(`ut${i}`, "user", `F${i}`, `rt${i}`), msg(`at${i}`, "assistant", `R${i}`, `rt${i}`)]).flat();
  return [...head, ...tools, ...tail];
}

function mountZoomedTranscript(threadId: string, options: { scale: number; tailPairs?: number }) {
  const { scale, tailPairs = 0 } = options;
  const [width, topbarH, transcriptH, composerH, jumpH, jumpOff, rowH] = [319, 44, 360, 140, 36, 12, 44];
  setViewportWidth(width);
  document.documentElement.style.setProperty("zoom", scale === 1 ? "" : String(scale));
  const scrollTops = new WeakMap<Element, number>();
  const roCallbacks: ResizeObserverCallback[] = [];
  let focusVisible = true;
  const blockH = (el: Element) => {
    const html = el as HTMLElement;
    if (html.classList.contains("item-work")) return Math.max(80, html.querySelectorAll("button.tcr").length * rowH + (html.querySelector(".tchint") ? 28 : 0));
    return html.dataset?.entry ? 80 : (Number.parseFloat(html.style?.height || "0") || 0);
  };
  const stackH = (children: Element[]) => children.reduce((sum, child) => sum + blockH(child) + ROW_GAP, 0);
  const origMatches = Element.prototype.matches;
  const spies = [
    vi.spyOn(Element.prototype, "clientHeight", "get").mockImplementation(function (this: Element) { return this.classList.contains("transcript") ? transcriptH : 0; }),
    vi.spyOn(Element.prototype, "clientWidth", "get").mockImplementation(function (this: Element) { return this.classList.contains("transcript") ? width : 0; }),
    vi.spyOn(Element.prototype, "scrollHeight", "get").mockImplementation(function (this: Element) {
      return this.classList.contains("transcript") ? 24 + stackH([...(this.querySelector(".transcript-inner")?.children ?? [])]) - ROW_GAP + 24 : 0;
    }),
    vi.spyOn(Element.prototype, "scrollTop", "get").mockImplementation(function (this: Element) { return scrollTops.get(this) ?? 0; }),
    vi.spyOn(Element.prototype, "scrollTop", "set").mockImplementation(function (this: Element, v: number) {
      scrollTops.set(this, this.classList.contains("transcript") ? Math.min(Math.max(0, this.scrollHeight - transcriptH), Math.max(0, v)) : v);
    }),
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element): DOMRect {
      if (this.classList.contains("topbar")) return makeRect(0, topbarH * scale, width * scale);
      if (this.classList.contains("transcript")) return makeRect(topbarH * scale, transcriptH * scale, width * scale);
      if (this.classList.contains("composer-lane")) return makeRect((topbarH + transcriptH) * scale, composerH * scale, width * scale);
      if (this.classList.contains("jump")) return makeRect((topbarH + transcriptH - jumpOff - jumpH) * scale, jumpH * scale, width * scale);
      if (this.classList.contains("item")) {
        const scrollerEl = this.closest(".transcript");
        const parent = this.parentElement;
        if (!scrollerEl || !parent) return makeRect(0, 0, width * scale);
        const before = [...parent.children].slice(0, [...parent.children].indexOf(this));
        return makeRect((topbarH + 24 + stackH(before) - scrollerEl.scrollTop) * scale, blockH(this) * scale, width * scale);
      }
      if (this.classList.contains("tcr")) {
        const work = this.closest(".item-work");
        if (!work || this.closest("[hidden]")) return makeRect(0, 0, width * scale);
        const index = [...work.querySelectorAll("button.tcr")].filter((b) => !b.closest("[hidden]")).indexOf(this);
        return makeRect(work.getBoundingClientRect().top + index * rowH * scale, rowH * scale, width * scale);
      }
      const inside = this.closest(".item");
      return inside && inside !== this ? makeRect(inside.getBoundingClientRect().top, 20 * scale, width * scale) : makeRect(0, 0, width * scale);
    }),
    vi.spyOn(Element.prototype, "matches").mockImplementation(function (this: Element, s: string) { return s === ":focus-visible" ? focusVisible : origMatches.call(this, s); }),
  ];
  vi.stubGlobal("ResizeObserver", class { constructor(cb: ResizeObserverCallback) { roCallbacks.push(cb); } observe() {} unobserve() {} disconnect() {} });
  Object.defineProperty(window, "innerHeight", { configurable: true, value: 844 });
  useThreadLogs.setState({ logs: { [threadId]: { ...emptyLog, items: buildTranscriptItems(tailPairs) } } });
  const view = render(
    <section className="thread-main">
      <header className="topbar">Top</header>
      <div className="thread-stage">
        <Transcript threadId={threadId} active={false} />
        <div className="composer-lane"><button type="button" className="composer">Composer</button></div>
      </div>
    </section>,
  );
  const scroller = view.container.querySelector<HTMLElement>(".transcript")!;
  const composer = view.container.querySelector<HTMLElement>(".composer-lane")!;
  act(() => { fireEvent.scroll(scroller); });
  return {
    view, scroller, composer,
    setFocusVisible: (v: boolean) => { focusVisible = v; },
    rows: () => [...scroller.querySelectorAll<HTMLButtonElement>("button.tcr")],
    scrollToUpthread: (top: number) => act(() => { fireEvent.wheel(scroller); scroller.scrollTop = top; fireEvent.scroll(scroller); }),
    fireResize: () => act(() => {
      const entries = [...scroller.querySelectorAll<HTMLElement>(".item")].map((target) => ({ target }) as unknown as ResizeObserverEntry);
      roCallbacks.forEach((cb) => cb(entries, {} as ResizeObserver));
    }),
    restore: () => { cleanup(); for (let i = spies.length - 1; i >= 0; i -= 1) spies[i]!.mockRestore(); },
  };
}

const originalInnerHeight = Object.getOwnPropertyDescriptor(window, "innerHeight");
beforeEach(() => { setViewportWidth(319); });
afterEach(() => {
  cleanup();
  forgetOpenState();
  useThreadLogs.setState({ logs: {}, streams: {}, prompts: {} });
  setViewportWidth(1400);
  document.documentElement.style.removeProperty("zoom");
  if (originalInnerHeight) Object.defineProperty(window, "innerHeight", originalInnerHeight);
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("useRowWindow + Transcript zoom scroll clearance (UX-599)", () => {
  it.each([0.875, 1, 1.125, 1.25])("keeps contentTop, offsets, and scrollTop invariant across scroll changes at zoom %s", (scale) => {
    document.documentElement.style.setProperty("zoom", scale === 1 ? "" : String(scale));
    const entries: TimelineEntry[] = Array.from({ length: 6 }, (_, i) => ({
      kind: "message", key: `m${i}`, seq: i, ts: at(0), runId: "r1", role: "user", text: `Msg ${i}`, done: true,
    }));
    const indexByKey = new Map(entries.map((e, i) => [e.key, i]));
    const rowLocalH = 80;
    let offset0: number | null = null;
    let offset1: number | null = null;
    function Harness() {
      const scroller = useRef<HTMLDivElement>(null);
      const pinned = useRef(false);
      const [held, setHeld] = useState<string[]>([]);
      const win = useRowWindow({
        threadId: `zoom-unit-${scale}`, active: false, entries, scroller, pinned, following: false,
        indexByKey, held, restore: { key: "m0", offset: 0 }, onUnpin: () => {},
      });
      offset0 = win.offsetOfRow(0);
      offset1 = win.offsetOfRow(1);
      return (
        <>
          <button type="button" onClick={() => setHeld((p) => (p.length ? [] : ["m1"]))}>rerender</button>
          <div ref={scroller} className="transcript" onScroll={win.onScroll}>
            <div className="transcript-inner">
              {win.segments.map((s) => s.kind === "gap" ? <div key={s.from} style={{ height: s.height }} /> : (
                <div key={entries[s.index]!.key} ref={win.rowRef} className="item" data-entry={entries[s.index]!.key} />
              ))}
            </div>
          </div>
        </>
      );
    }
    let scrollTop = 128;
    const spies = [
      vi.spyOn(Element.prototype, "clientHeight", "get").mockImplementation(function (this: Element) { return this.classList.contains("transcript") ? 360 : 0; }),
      vi.spyOn(Element.prototype, "clientWidth", "get").mockImplementation(function (this: Element) { return this.classList.contains("transcript") ? 319 : 0; }),
      vi.spyOn(Element.prototype, "scrollHeight", "get").mockImplementation(function (this: Element) { return this.classList.contains("transcript") ? 700 : 0; }),
      vi.spyOn(Element.prototype, "scrollTop", "get").mockImplementation(() => scrollTop),
      vi.spyOn(Element.prototype, "scrollTop", "set").mockImplementation((v: number) => { scrollTop = v; }),
      vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element): DOMRect {
        if (this.classList.contains("transcript")) return makeRect(44 * scale, 360 * scale, 319 * scale);
        if (this.classList.contains("item")) {
          const i = Number(this.getAttribute("data-entry")?.slice(1) ?? 0);
          return makeRect((44 + 24 + i * (rowLocalH + ROW_GAP) - scrollTop) * scale, rowLocalH * scale, 319 * scale);
        }
        return makeRect(0, 0);
      }),
    ];
    try {
      const view = render(<Harness />);
      expect(offset0).toBe(24);
      expect(offset1).toBe(24 + rowLocalH + ROW_GAP);
      act(() => { scrollTop = 321.6; fireEvent.scroll(view.container.querySelector(".transcript")!); });
      fireEvent.click(screen.getByRole("button", { name: "rerender" }));
      expect(scrollTop).toBe(321.6);
      expect(offset0).toBe(24);
      expect(offset1).toBe(24 + rowLocalH + ROW_GAP);
    } finally {
      cleanup();
      for (let i = spies.length - 1; i >= 0; i -= 1) spies[i]!.mockRestore();
    }
  });

  it.each([1.125, 1.25])("keeps ArrowUp/ArrowDown from i:12 -> i:0 -> i:12 clear of Jump to latest, composer, and .transcript edges at zoom %s", async (scale) => {
    const user = userEvent.setup();
    const harness = mountZoomedTranscript(`t-ux599-zoom-${scale}`, { scale });
    try {
      const rows = harness.rows();
      expect(rows).toHaveLength(13);
      harness.scrollToUpthread(380);
      const jump = await screen.findByRole("button", { name: "Jump to latest" });
      harness.setFocusVisible(false);
      rows[12]!.focus();
      harness.setFocusVisible(true);
      expect(rows[11]!.getBoundingClientRect().bottom).toBeGreaterThan(jump.getBoundingClientRect().top);

      await user.keyboard("{ArrowUp}");
      expect(rows[11]).toHaveFocus();
      const afterArrowUpTop = harness.scroller.scrollTop;
      harness.fireResize();
      act(() => { fireEvent.scroll(harness.scroller); });
      expect(harness.scroller.scrollTop).toBe(afterArrowUpTop);

      const assertClear = (row: HTMLElement) => {
        const rect = row.getBoundingClientRect();
        expect(rect.top).toBeGreaterThanOrEqual(harness.scroller.getBoundingClientRect().top);
        expect(rect.bottom).toBeLessThanOrEqual(jump.getBoundingClientRect().top);
        expect(rect.bottom).toBeLessThanOrEqual(harness.composer.getBoundingClientRect().top);
        expect(rect.bottom).toBeLessThanOrEqual(window.innerHeight);
      };
      assertClear(rows[11]!);
      for (let i = 10; i >= 0; i -= 1) { await user.keyboard("{ArrowUp}"); expect(rows[i]).toHaveFocus(); assertClear(rows[i]!); }
      for (let i = 1; i <= 12; i += 1) { await user.keyboard("{ArrowDown}"); expect(rows[i]).toHaveFocus(); assertClear(rows[i]!); }
    } finally {
      harness.restore();
    }
  });

  it("does not hijack manual wheel or PageUp scrolling when Jump to latest mounts over a focused button.tcr", () => {
    const harness = mountZoomedTranscript("t-ux599-manual-unpin", { scale: 1.25, tailPairs: 0 });
    try {
      const target = harness.rows()[12]!;
      target.focus();
      const scrollUpTop = harness.scroller.scrollHeight - harness.scroller.clientHeight - 100;
      harness.scrollToUpthread(scrollUpTop);
      const jump = harness.view.container.querySelector<HTMLElement>(".jump")!;
      expect(jump).not.toBeNull();
      expect(harness.scroller.scrollTop).toBe(scrollUpTop);
      expect(target).toHaveFocus();

      act(() => { fireEvent.click(jump); fireEvent.scroll(harness.scroller); });
      target.focus();
      act(() => {
        fireEvent.keyDown(harness.scroller, { key: "PageUp" });
        harness.scroller.scrollTop = scrollUpTop;
        fireEvent.scroll(harness.scroller);
      });
      expect(harness.view.container.querySelector(".jump")).not.toBeNull();
      expect(harness.scroller.scrollTop).toBe(scrollUpTop);
    } finally {
      harness.restore();
    }
  });

  it("re-reveals a focused button.tcr above newly mounted Jump to latest on reveal-scroll unpin, staying stationary when clear or unfocused", () => {
    const harness = mountZoomedTranscript("t-ux599-reveal-unpin", { scale: 1.25, tailPairs: 1 });
    try {
      const rows = harness.rows();
      const target = rows[12]!;
      target.focus();
      const scrollUpTop = harness.scroller.scrollHeight - harness.scroller.clientHeight - 210;
      act(() => {
        harness.scroller.scrollTop = scrollUpTop;
        fireEvent(harness.scroller, new CustomEvent(TRANSCRIPT_REVEAL_SCROLL_EVENT));
      });
      const jump = harness.view.container.querySelector<HTMLElement>(".jump")!;
      expect(jump).not.toBeNull();
      expect(target).toHaveFocus();
      expect(target.getBoundingClientRect().bottom).toBeLessThanOrEqual(jump.getBoundingClientRect().top);
      expect(harness.scroller.scrollTop).toBeGreaterThan(scrollUpTop);

      act(() => { fireEvent.click(jump); fireEvent.scroll(harness.scroller); });
      rows[9]!.focus();
      act(() => {
        harness.scroller.scrollTop = scrollUpTop;
        fireEvent(harness.scroller, new CustomEvent(TRANSCRIPT_REVEAL_SCROLL_EVENT));
      });
      expect(harness.scroller.scrollTop).toBe(scrollUpTop);

      act(() => { fireEvent.click(harness.view.container.querySelector<HTMLElement>(".jump")!); fireEvent.scroll(harness.scroller); });
      const composerBtn = harness.composer.querySelector<HTMLButtonElement>(".composer")!;
      composerBtn.focus();
      act(() => {
        harness.scroller.scrollTop = scrollUpTop;
        fireEvent(harness.scroller, new CustomEvent(TRANSCRIPT_REVEAL_SCROLL_EVENT));
      });
      expect(harness.scroller.scrollTop).toBe(scrollUpTop);
      expect(composerBtn).toHaveFocus();
    } finally {
      harness.restore();
    }
  });

  it("handles fractional/border scrollerScale, subpixel floor/ceil clips, and tight-viewport double-call convergence at zoom 1.25", () => {
    document.documentElement.style.setProperty("zoom", "1.25");
    const box = document.createElement("div");
    Object.defineProperty(box, "clientHeight", { configurable: true, value: 240 });
    Object.defineProperty(box, "offsetHeight", { configurable: true, value: 240 });
    box.getBoundingClientRect = () => makeRect(0, 240.48 * 1.25);
    expect(scrollerScale(box)).toBe(1.25);
    Object.defineProperty(box, "offsetHeight", { configurable: true, value: 255 });
    box.getBoundingClientRect = () => makeRect(0, 255 * 1.25);
    expect(scrollerScale(box)).toBe(1.25);

    const view = render(
      <div className="transcript-wrap">
        <div className="transcript" style={{ overflowY: "auto" }}>
          <div className="ledger-pin">Pinned</div>
          <button type="button" className="tcr">Row</button>
        </div>
        <button type="button" className="jump">Jump to latest</button>
      </div>,
    );
    const scroller = view.container.querySelector<HTMLElement>(".transcript")!;
    const pin = view.container.querySelector<HTMLElement>(".ledger-pin")!;
    const row = view.container.querySelector<HTMLElement>("button.tcr")!;
    const jump = view.container.querySelector<HTMLElement>(".jump")!;
    let scrollTop = 100;
    Object.defineProperty(window, "innerHeight", { configurable: true, value: 844 });
    Object.defineProperty(scroller, "clientHeight", { configurable: true, get: () => 360 });
    Object.defineProperty(scroller, "scrollHeight", { configurable: true, get: () => 900 });
    Object.defineProperty(scroller, "scrollTop", { configurable: true, get: () => scrollTop, set: (v: number) => { scrollTop = v; } });
    scroller.getBoundingClientRect = () => makeRect(44 * 1.25, 360 * 1.25);
    jump.getBoundingClientRect = () => makeRect((44 + 360 - 48) * 1.25, 36 * 1.25);
    row.getBoundingClientRect = () => makeRect(64.4 + (100 - scrollTop) * 1.25, 44 * 1.25);
    expect(revealToolRow(row)).toBe(true);
    expect(scrollTop).toBe(99);
    expect(revealToolRow(row)).toBe(false);

    row.getBoundingClientRect = () => makeRect(430.6 - 44 * 1.25 + (99 - scrollTop) * 1.25, 44 * 1.25);
    expect(revealToolRow(row)).toBe(true);
    expect(scrollTop).toBe(100);
    expect(revealToolRow(row)).toBe(false);

    // Tight viewport (bounds.bottom <= bounds.top): delta = +0.7 > 0.625 rounds to +1px, second call converges cleanly.
    Object.defineProperty(scroller, "clientHeight", { configurable: true, get: () => 120 });
    scroller.getBoundingClientRect = () => makeRect(20 * 1.25, 120 * 1.25);
    pin.getBoundingClientRect = () => makeRect(20 * 1.25, 56 * 1.25);
    jump.getBoundingClientRect = () => makeRect(92 * 1.25, 36 * 1.25);
    row.getBoundingClientRect = () => makeRect(76 * 1.25 + 10 + 0.7 + (100 - scrollTop) * 1.25, 36 * 1.25);
    expect(revealToolRow(row)).toBe(true);
    expect(scrollTop).toBe(101);
    expect(revealToolRow(row)).toBe(false);
    expect(scrollTop).toBe(101);
  });
});
