import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { emptyLog } from "../../../product/timeline/projection";
import { groupWork } from "../../../product/timeline/timeline";
import type { MessageItem, ThreadItem, ToolItem } from "../../../product/timeline/types";
import { setViewportWidth } from "../../../test-support";
import { forgetOpenState, OpenStateScope } from "../../../ui/openState";
import { Transcript } from "../Transcript";
import { TimelineRow } from "../timeline/items";
import { TimelineThread } from "../timeline/timelineThread";
import { revealToolRow } from "./toolRowScroll";

const BASE = Date.parse("2026-11-08T10:00:00.000Z");
const at = (ms: number) => new Date(BASE + ms).toISOString();
const makeRect = (top: number, height: number, width = 320): DOMRect =>
  ({ top, bottom: top + height, height, left: 0, right: width, width, x: 0, y: top, toJSON: () => ({}) }) as DOMRect;

const bash = (key: string, command: string, seq: number, extra: Partial<ToolItem> = {}): ToolItem => ({
  kind: "tool", key, callId: key, seq, runId: "r1", ts: at(0), endedAt: at(4000),
  name: "Bash", args: JSON.stringify({ command }), output: "", result: "ok", done: true, exitCode: 0, outcome: "success", ...extra,
});

const readItem = (key: string, file_path: string, seq: number, extra: Partial<ToolItem> = {}): ToolItem => ({
  kind: "tool", key, callId: key, seq, runId: "r1", ts: at(0), endedAt: at(4000),
  name: "Read", args: JSON.stringify({ file_path }), output: "", result: "ok", done: true, exitCode: 0, outcome: "success", ...extra,
});

const sample13Items = (): ToolItem[] => [
  bash("c1", "git status --short", 1),
  bash("c2", "rg -n next auth/redirect.ts", 2),
  bash("c3", "npm test -- --reporter=dot", 3, { exitCode: 1, outcome: "failure", result: "1 failed" }),
  readItem("c4", "auth/redirect.ts", 4),
  readItem("c5", "auth/session.ts", 5),
  readItem("c6", "auth/next.ts", 6, { name: "Write" }),
  readItem("c7", "auth/old.ts", 7, { name: "Edit" }),
  readItem("c8", "AGENTS.md", 8, { name: "Grep" }),
  readItem("c9", "auth", 9, { name: "Glob" }),
  readItem("c10", "https://cheatsheetseries.owasp.org", 10, { name: "WebFetch" }),
  readItem("c11", "login redirect", 11, { name: "WebSearch" }),
  bash("c12", "python3 -m unittest discover -s tests -v", 12),
  bash("c13", "git diff --exit-code auth/", 13),
];

interface LayoutGeometry {
  scale: number; viewportHeight: number; topbarHeight: number; transcriptHeight: number;
  composerHeight: number; jumpHeight: number; jumpBottomOffset: number; rowHeight: number;
  mainScrollable?: boolean; mainViewportHeight?: number;
}

function mountTranscriptTrail(geom: LayoutGeometry, options: { initialScrollTop?: number; initialMainScrollTop?: number } = {}) {
  const { initialScrollTop = 0, initialMainScrollTop = 0 } = options;
  const view = render(
    <section className="thread-main" style={geom.mainScrollable ? { overflowY: "auto" } : undefined}>
      <header className="topbar">Top</header>
      <div className="thread-stage">
        <div className="transcript-wrap">
          <div className="transcript" style={{ overflowY: "auto" }}>
            <div className="transcript-inner">
              <TimelineThread value="t1">
                <OpenStateScope value="t1">
                  {groupWork(sample13Items()).map((entry) => (
                    <TimelineRow key={entry.key} entry={entry} live={false} tools={[]} />
                  ))}
                </OpenStateScope>
              </TimelineThread>
            </div>
          </div>
          <button type="button" className="jump">Jump to latest</button>
        </div>
        <div className="composer-lane"><div className="composer">Composer</div></div>
      </div>
    </section>,
  );

  const main = view.container.querySelector<HTMLElement>(".thread-main")!;
  const topbar = view.container.querySelector<HTMLElement>(".topbar")!;
  const scroller = view.container.querySelector<HTMLElement>(".transcript")!;
  const jump = view.container.querySelector<HTMLElement>(".jump")!;
  const composer = view.container.querySelector<HTMLElement>(".composer-lane")!;
  const scale = geom.scale;
  const visibleButtons = () => [...scroller.querySelectorAll<HTMLButtonElement>("button.tcr")].filter((row) => !row.closest("[hidden]"));

  let transcriptScrollTop = initialScrollTop;
  let mainScrollTop = initialMainScrollTop;
  const transcriptContentHeight = () => visibleButtons().length * geom.rowHeight + 180;
  const mainContentHeight = () => (geom.mainScrollable ? geom.topbarHeight + geom.transcriptHeight + geom.composerHeight : geom.viewportHeight / scale);

  Object.defineProperty(window, "innerHeight", { configurable: true, value: geom.viewportHeight });
  Object.defineProperty(scroller, "clientHeight", { configurable: true, get: () => geom.transcriptHeight });
  Object.defineProperty(scroller, "scrollHeight", { configurable: true, get: transcriptContentHeight });
  Object.defineProperty(scroller, "scrollTop", {
    configurable: true,
    get: () => transcriptScrollTop,
    set: (value: number) => { transcriptScrollTop = Math.min(Math.max(0, transcriptContentHeight() - geom.transcriptHeight), Math.max(0, value)); },
  });
  if (geom.mainScrollable) {
    const mainClientH = (geom.mainViewportHeight ?? geom.viewportHeight) / scale;
    Object.defineProperty(main, "clientHeight", { configurable: true, get: () => mainClientH });
    Object.defineProperty(main, "scrollHeight", { configurable: true, get: mainContentHeight });
    Object.defineProperty(main, "scrollTop", {
      configurable: true,
      get: () => mainScrollTop,
      set: (value: number) => { mainScrollTop = Math.min(Math.max(0, mainContentHeight() - mainClientH), Math.max(0, value)); },
    });
  }

  const transcriptTopVisual = () => (-mainScrollTop + geom.topbarHeight) * scale;
  const transcriptBottomVisual = () => transcriptTopVisual() + geom.transcriptHeight * scale;
  main.getBoundingClientRect = () => makeRect(0, geom.mainViewportHeight ?? geom.viewportHeight);
  topbar.getBoundingClientRect = () => makeRect(-mainScrollTop * scale, geom.topbarHeight * scale);
  scroller.getBoundingClientRect = () => makeRect(transcriptTopVisual(), geom.transcriptHeight * scale);
  composer.getBoundingClientRect = () => makeRect(transcriptBottomVisual(), geom.composerHeight * scale);
  jump.getBoundingClientRect = () => makeRect(transcriptBottomVisual() - (geom.jumpBottomOffset + geom.jumpHeight) * scale, geom.jumpHeight * scale);

  const installRowRects = () => {
    for (const btn of scroller.querySelectorAll<HTMLButtonElement>("button.tcr")) {
      btn.getBoundingClientRect = () => {
        if (btn.closest("[hidden]")) return makeRect(0, 0);
        const index = visibleButtons().indexOf(btn);
        return makeRect(transcriptTopVisual() + (12 + index * geom.rowHeight - transcriptScrollTop) * scale, geom.rowHeight * scale);
      };
    }
  };
  installRowRects();

  return { scroller, jump, composer, visibleButtons, installRowRects, getScrollTop: () => transcriptScrollTop, getMainScrollTop: () => mainScrollTop };
}

const originalInnerHeight = Object.getOwnPropertyDescriptor(window, "innerHeight");

beforeEach(() => {
  forgetOpenState();
  setViewportWidth(390);
  vi.spyOn(window.history, "back").mockImplementation(() => undefined);
});

afterEach(() => {
  cleanup();
  setViewportWidth(1400);
  document.documentElement.style.removeProperty("zoom");
  if (originalInnerHeight) Object.defineProperty(window, "innerHeight", originalInnerHeight);
  vi.restoreAllMocks();
});

describe("UX-599: tool-row arrow navigation and sheet return scroll clearance", () => {
  it("reserves scroll-padding-bottom for Jump to latest on .transcript and scroll-margin-block on .tcr", () => {
    const coreCss = readFileSync(resolve(process.cwd(), "src/features/thread/styles/thread-core.css"), "utf8");
    const toolcallsCss = readFileSync(resolve(process.cwd(), "src/styles/toolcalls.css"), "utf8");
    expect(coreCss).toMatch(/\.transcript\s*\{[^}]*scroll-padding-top:\s*8px;[^}]*scroll-padding-bottom:\s*12px;/s);
    expect(coreCss).toMatch(/\.transcript-wrap:has\(>\s*\.jump\)\s*>\s*\.transcript\s*\{[^}]*scroll-padding-bottom:\s*64px;/s);
    expect(toolcallsCss).toMatch(/\.tcr\s*\{[^}]*scroll-margin-block:\s*8px 12px;/s);
  });

  it.each([
    { label: "320px @ 14px (zoom 0.875)", width: 320, uiSize: 14, transcriptHeight: 570, composerHeight: 100 },
    { label: "390px @ 16px (zoom 1.0)", width: 390, uiSize: 16, transcriptHeight: 580, composerHeight: 112 },
    { label: "599px @ 18px (zoom 1.125)", width: 599, uiSize: 18, transcriptHeight: 560, composerHeight: 120 },
    { label: "320px @ 20px with expanded composer", width: 320, uiSize: 20, transcriptHeight: 420, composerHeight: 220 },
    { label: "900px inline @ 20px (zoom 1.25)", width: 900, uiSize: 20, transcriptHeight: 540, composerHeight: 120 },
  ])("keeps every focused row clear of Jump to latest and the composer on ArrowDown and ArrowUp ($label)", async ({ width, uiSize, transcriptHeight, composerHeight }) => {
    const scale = uiSize / 16;
    setViewportWidth(width);
    document.documentElement.style.setProperty("zoom", uiSize === 16 ? "" : String(scale));
    const user = userEvent.setup();
    const harness = mountTranscriptTrail({
      scale, viewportHeight: 844, topbarHeight: 44, transcriptHeight, composerHeight,
      jumpHeight: 36, jumpBottomOffset: 12, rowHeight: width < 600 ? 44 : 26,
    });

    for (const group of harness.visibleButtons().filter((btn) => btn.getAttribute("aria-expanded") === "false")) {
      await user.click(group);
    }
    harness.installRowRects();
    const rows = harness.visibleButtons();
    expect(rows.length).toBeGreaterThanOrEqual(15);

    const assertClear = (row: HTMLElement) => {
      const rect = row.getBoundingClientRect();
      expect(rect.top).toBeGreaterThanOrEqual(harness.scroller.getBoundingClientRect().top);
      expect(rect.bottom).toBeLessThanOrEqual(harness.jump.getBoundingClientRect().top);
      expect(rect.bottom).toBeLessThanOrEqual(harness.composer.getBoundingClientRect().top);
      expect(rect.bottom).toBeLessThanOrEqual(window.innerHeight);
    };

    rows[0]!.focus();
    for (let i = 1; i < rows.length; i += 1) {
      await user.keyboard("{ArrowDown}");
      expect(rows[i]).toHaveFocus();
      assertClear(rows[i]!);
    }
    for (let i = rows.length - 2; i >= 0; i -= 1) {
      await user.keyboard("{ArrowUp}");
      expect(rows[i]).toHaveFocus();
      assertClear(rows[i]!);
    }
  });

  it("keeps scroll position stable when the next ArrowDown or ArrowUp target is already unobstructed", async () => {
    setViewportWidth(390);
    const user = userEvent.setup();
    const harness = mountTranscriptTrail({
      scale: 1, viewportHeight: 844, topbarHeight: 44, transcriptHeight: 620, composerHeight: 112,
      jumpHeight: 32, jumpBottomOffset: 12, rowHeight: 44,
    });
    for (const group of harness.visibleButtons().filter((btn) => btn.getAttribute("aria-expanded") === "false")) {
      await user.click(group);
    }
    harness.installRowRects();
    const rows = harness.visibleButtons();
    rows[1]!.focus();
    const beforeDown = harness.getScrollTop();
    await user.keyboard("{ArrowDown}");
    expect(rows[2]).toHaveFocus();
    expect(harness.getScrollTop()).toBe(beforeDown);
    await user.keyboard("{ArrowUp}");
    expect(rows[1]).toHaveFocus();
    expect(harness.getScrollTop()).toBe(beforeDown);
  });

  it("scrolls outer .thread-main when @media (max-width: 319px) leaves the transcript scrolled past viewport top", async () => {
    setViewportWidth(320);
    document.documentElement.style.setProperty("zoom", "1.25");
    const user = userEvent.setup();
    const harness = mountTranscriptTrail(
      { scale: 1.25, viewportHeight: 844, topbarHeight: 44, transcriptHeight: 652, composerHeight: 160, jumpHeight: 40, jumpBottomOffset: 12, rowHeight: 44, mainScrollable: true, mainViewportHeight: 844 },
      { initialScrollTop: 0, initialMainScrollTop: 120 },
    );
    const rows = harness.visibleButtons();
    rows[1]!.focus();
    await user.keyboard("{ArrowUp}");
    expect(rows[0]).toHaveFocus();
    expect(rows[0]!.getBoundingClientRect().top).toBeGreaterThanOrEqual(0);
    expect(harness.getMainScrollTop()).toBeLessThan(120);
  });

  it("calls focus({ preventScroll: true }) on ArrowDown/ArrowUp so Chromium zoom focus-scroll cannot misalign rows", () => {
    const harness = mountTranscriptTrail({
      scale: 0.875, viewportHeight: 844, topbarHeight: 44, transcriptHeight: 570, composerHeight: 100,
      jumpHeight: 36, jumpBottomOffset: 12, rowHeight: 44,
    });
    const rows = harness.visibleButtons();
    const spy = vi.spyOn(rows[1]!, "focus");
    rows[0]!.focus();
    fireEvent.keyDown(rows[0]!, { key: "ArrowDown" });
    expect(spy).toHaveBeenCalledWith({ preventScroll: true });
  });

  it("aligns rect.top to bounds.top when ultra-tight viewport leaves bounds.bottom <= bounds.top", () => {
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
    let scrollTop = 200;
    Object.defineProperty(window, "innerHeight", { configurable: true, value: 180 });
    Object.defineProperty(scroller, "clientHeight", { configurable: true, get: () => 120 });
    Object.defineProperty(scroller, "scrollHeight", { configurable: true, get: () => 600 });
    Object.defineProperty(scroller, "scrollTop", {
      configurable: true,
      get: () => scrollTop,
      set: (value: number) => { scrollTop = Math.min(480, Math.max(0, value)); },
    });
    scroller.getBoundingClientRect = () => makeRect(20, 120);
    pin.getBoundingClientRect = () => makeRect(20, 56);
    jump.getBoundingClientRect = () => makeRect(92, 36);
    row.getBoundingClientRect = () => makeRect(20 + 250 - scrollTop, 36);

    expect(revealToolRow(row)).toBe(true);
    expect(scrollTop).toBe(186);
    expect(row.getBoundingClientRect().top).toBe(84);
  });
});

function transcriptItemsWithTools(): ThreadItem[] {
  const msg = (key: string, role: "user" | "assistant", text: string, runId: string): MessageItem =>
    ({ kind: "message", key: `msg:${key}`, seq: 0, ts: at(0), runId, role, text, done: true });
  const head = Array.from({ length: 4 }, (_, i) => [msg(`u${i}`, "user", `Q${i}`, `rh${i}`), msg(`a${i}`, "assistant", `A${i}`, `rh${i}`)]).flat();
  const tools: ToolItem[] = [
    bash("tc1", "git status --short", 1, { runId: null }),
    readItem("tc2", "auth/redirect.ts", 2, { runId: null }),
    bash("tc3", "npm test -- --reporter=dot", 3, { runId: null }),
    readItem("tc4", "auth/session.ts", 4, { runId: null }),
    bash("tc5", "git diff --stat", 5, { runId: null }),
    readItem("tc6", "auth/next.ts", 6, { runId: null }),
  ];
  const tail = Array.from({ length: 4 }, (_, i) => [msg(`ut${i}`, "user", `F${i}`, `rt${i}`), msg(`at${i}`, "assistant", `R${i}`, `rt${i}`)]).flat();
  return [...head, ...tools, ...tail];
}

function mountRealTranscript(threadId: string, options: { width: number; rowHeight: number }) {
  const { width, rowHeight } = options;
  setViewportWidth(width);
  const topbarHeight = 44;
  const transcriptHeight = 500;
  const composerHeight = 100;
  const jumpHeight = 36;
  const jumpBottomOffset = 12;
  const scrollTops = new WeakMap<Element, number>();
  const roCallbacks: ResizeObserverCallback[] = [];
  let focusVisible = false;

  const blockHeight = (el: Element): number => {
    const html = el as HTMLElement;
    if (html.classList.contains("item-work")) {
      return Math.max(80, html.querySelectorAll("button.tcr").length * rowHeight + (html.querySelector(".tchint") ? 28 : 0));
    }
    return html.dataset?.entry ? 80 : (Number.parseFloat(html.style?.height || "0") || 0);
  };
  const stackHeight = (children: Element[]): number => children.reduce((sum, child) => sum + blockHeight(child) + 16, 0);

  const origMatches = Element.prototype.matches;
  const spies: Array<{ mockRestore(): void }> = [
    vi.spyOn(Element.prototype, "clientHeight", "get").mockImplementation(function (this: Element) {
      return this.classList.contains("transcript") ? transcriptHeight : 0;
    }),
    vi.spyOn(Element.prototype, "clientWidth", "get").mockImplementation(function (this: Element) {
      return this.classList.contains("transcript") ? width : 0;
    }),
    vi.spyOn(Element.prototype, "scrollHeight", "get").mockImplementation(function (this: Element) {
      if (!this.classList.contains("transcript")) return 0;
      const inner = this.querySelector(".transcript-inner");
      return 24 + stackHeight([...(inner?.children ?? [])]) - 16 + 24;
    }),
    vi.spyOn(Element.prototype, "scrollTop", "get").mockImplementation(function (this: Element) {
      return scrollTops.get(this) ?? 0;
    }),
    vi.spyOn(Element.prototype, "scrollTop", "set").mockImplementation(function (this: Element, value: number) {
      scrollTops.set(this, this.classList.contains("transcript") ? Math.min(Math.max(0, this.scrollHeight - transcriptHeight), Math.max(0, value)) : value);
    }),
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element): DOMRect {
      if (this.classList.contains("topbar")) return makeRect(0, topbarHeight, width);
      if (this.classList.contains("transcript")) return makeRect(topbarHeight, transcriptHeight, width);
      if (this.classList.contains("composer-lane")) return makeRect(topbarHeight + transcriptHeight, composerHeight, width);
      if (this.classList.contains("jump")) return makeRect(topbarHeight + transcriptHeight - jumpBottomOffset - jumpHeight, jumpHeight, width);
      if (this.classList.contains("item")) {
        const scrollerEl = this.closest(".transcript");
        const parent = this.parentElement;
        if (!scrollerEl || !parent) return makeRect(0, 0, width);
        const before = [...parent.children].slice(0, [...parent.children].indexOf(this));
        return makeRect(topbarHeight + 24 + stackHeight(before) - scrollerEl.scrollTop, blockHeight(this), width);
      }
      if (this.classList.contains("tcr")) {
        const work = this.closest(".item-work");
        if (!work || this.closest("[hidden]")) return makeRect(0, 0, width);
        const index = [...work.querySelectorAll("button.tcr")].filter((btn) => !btn.closest("[hidden]")).indexOf(this);
        return makeRect(work.getBoundingClientRect().top + index * rowHeight, rowHeight, width);
      }
      const inside = this.closest(".item");
      return inside && inside !== this ? makeRect(inside.getBoundingClientRect().top, 20, width) : makeRect(0, 0, width);
    }),
    vi.spyOn(Element.prototype, "matches").mockImplementation(function (this: Element, selector: string) {
      return selector === ":focus-visible" ? focusVisible : origMatches.call(this, selector);
    }),
  ];

  vi.stubGlobal("ResizeObserver", class {
    constructor(callback: ResizeObserverCallback) { roCallbacks.push(callback); }
    observe() {}
    unobserve() {}
    disconnect() {}
  });
  Object.defineProperty(window, "innerHeight", { configurable: true, value: 844 });
  useThreadLogs.setState({ logs: { [threadId]: { ...emptyLog, items: transcriptItemsWithTools() } } });

  const view = render(
    <section className="thread-main">
      <header className="topbar">Top</header>
      <div className="thread-stage">
        <Transcript threadId={threadId} active={false} />
        <div className="composer-lane"><div className="composer">Composer</div></div>
      </div>
    </section>,
  );

  const scroller = view.container.querySelector<HTMLElement>(".transcript")!;
  const composer = view.container.querySelector<HTMLElement>(".composer-lane")!;
  // Deliver the browser's initial scroll event from stickToEnd() so Transcript records lastTop at the bottom.
  act(() => {
    fireEvent.scroll(scroller);
  });
  const scrollToUpthread = (top: number) => {
    act(() => {
      fireEvent.wheel(scroller);
      scroller.scrollTop = top;
      fireEvent.scroll(scroller);
    });
  };
  const fireResize = () => {
    act(() => {
      const entries = [...scroller.querySelectorAll<HTMLElement>(".item")].map((target) => ({ target }) as unknown as ResizeObserverEntry);
      roCallbacks.forEach((cb) => cb(entries, {} as ResizeObserver));
    });
  };
  const obscureRowUnderJump = (row: HTMLElement) => {
    const jump = view.container.querySelector<HTMLElement>(".jump")!;
    scrollToUpthread(scroller.scrollTop + row.getBoundingClientRect().bottom - (jump.getBoundingClientRect().top + 14));
    expect(row.getBoundingClientRect().bottom).toBeGreaterThan(jump.getBoundingClientRect().top);
  };
  const restore = () => {
    cleanup();
    for (let i = spies.length - 1; i >= 0; i -= 1) spies[i]!.mockRestore();
  };

  return {
    view, scroller, composer, scrollToUpthread, fireResize, obscureRowUnderJump,
    setFocusVisible: (value: boolean) => { focusVisible = value; },
    rows: () => [...scroller.querySelectorAll<HTMLButtonElement>("button.tcr")],
    restore,
  };
}

describe("UX-599: real Transcript coordination (300ms guard, Tab/Shift+Tab .tchint, pointer vs wheel)", () => {
  it("does not revert revealToolRow via Transcript's 300ms restoreAnchor() guard on Escape or Close", async () => {
    const user = userEvent.setup();
    const harness = mountRealTranscript("t-ux599-sheet", { width: 390, rowHeight: 44 });
    try {
      harness.scrollToUpthread(520);
      const jump = await screen.findByRole("button", { name: "Jump to latest" });
      const target = harness.rows()[3]!;
      harness.obscureRowUnderJump(target);

      target.focus();
      await user.keyboard("{Enter}");
      await screen.findByRole("dialog");
      await user.keyboard("{Escape}");
      const afterRevealTop = harness.scroller.scrollTop;
      act(() => { fireEvent.scroll(harness.scroller); });
      expect(harness.scroller.scrollTop).toBe(afterRevealTop);
      expect(target).toHaveFocus();
      expect(target.getBoundingClientRect().bottom).toBeLessThanOrEqual(jump.getBoundingClientRect().top);
      expect(target.getBoundingClientRect().bottom).toBeLessThanOrEqual(harness.composer.getBoundingClientRect().top);
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

      harness.obscureRowUnderJump(target);
      await user.click(target);
      const reopened = await screen.findByRole("dialog");
      await user.click(within(reopened).getByRole("button", { name: "Close" }));
      const afterCloseTop = harness.scroller.scrollTop;
      act(() => { fireEvent.scroll(harness.scroller); });
      expect(harness.scroller.scrollTop).toBe(afterCloseTop);
      expect(target).toHaveFocus();
      expect(target.getBoundingClientRect().bottom).toBeLessThanOrEqual(jump.getBoundingClientRect().top);
      expect(target.getBoundingClientRect().bottom).toBeLessThanOrEqual(harness.composer.getBoundingClientRect().top);
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    } finally {
      harness.restore();
    }
  });

  it("keeps Tab and Shift+Tab tool rows clear when upthread even as .tchint mounts and resizes", async () => {
    const user = userEvent.setup();
    const harness = mountRealTranscript("t-ux599-tab", { width: 900, rowHeight: 26 });
    try {
      harness.scrollToUpthread(420);
      const jump = await screen.findByRole("button", { name: "Jump to latest" });
      const topbar = harness.view.container.querySelector<HTMLElement>(".topbar")!;
      const rows = harness.rows();
      const target = rows[3]!;
      harness.obscureRowUnderJump(target);

      harness.setFocusVisible(true);
      rows[2]!.focus();
      await user.tab();
      expect(target).toHaveFocus();
      expect(harness.view.container.querySelector(".tchint")).not.toBeNull();
      const afterTabTop = harness.scroller.scrollTop;
      harness.fireResize();
      act(() => { fireEvent.scroll(harness.scroller); });
      expect(harness.scroller.scrollTop).toBe(afterTabTop);
      expect(target.getBoundingClientRect().bottom).toBeLessThanOrEqual(jump.getBoundingClientRect().top);
      expect(target.getBoundingClientRect().bottom).toBeLessThanOrEqual(harness.composer.getBoundingClientRect().top);

      // Obscure target under .topbar while keeping rows[4] clear, then Shift+Tab back into target.
      harness.scrollToUpthread(harness.scroller.scrollTop + target.getBoundingClientRect().top - (topbar.getBoundingClientRect().bottom - 10));
      expect(target.getBoundingClientRect().top).toBeLessThan(topbar.getBoundingClientRect().bottom);
      rows[4]!.focus();
      await user.tab({ shift: true });
      expect(target).toHaveFocus();
      const afterShiftTabTop = harness.scroller.scrollTop;
      harness.fireResize();
      act(() => { fireEvent.scroll(harness.scroller); });
      expect(harness.scroller.scrollTop).toBe(afterShiftTabTop);
      expect(target.getBoundingClientRect().top).toBeGreaterThanOrEqual(topbar.getBoundingClientRect().bottom);
      expect(target.getBoundingClientRect().bottom).toBeLessThanOrEqual(jump.getBoundingClientRect().top);
      expect(target.getBoundingClientRect().bottom).toBeLessThanOrEqual(harness.composer.getBoundingClientRect().top);
    } finally {
      harness.restore();
    }
  });

  it("does not force-scroll on pointer click (:focus-visible false) and respects manual wheel/touchstart scrolling", async () => {
    const user = userEvent.setup();
    const harness = mountRealTranscript("t-ux599-pointer", { width: 900, rowHeight: 26 });
    try {
      harness.scrollToUpthread(420);
      await screen.findByRole("button", { name: "Jump to latest" });
      const target = harness.rows()[3]!;
      harness.obscureRowUnderJump(target);

      const beforeClickTop = harness.scroller.scrollTop;
      harness.setFocusVisible(false);
      await user.click(target);
      expect(harness.scroller.scrollTop).toBe(beforeClickTop);
      expect(harness.view.container.querySelector(".tchint")).toBeNull();

      harness.fireResize();
      const wheelTop = beforeClickTop - 48;
      act(() => {
        fireEvent.wheel(harness.scroller);
        harness.scroller.scrollTop = wheelTop;
        fireEvent.scroll(harness.scroller);
      });
      expect(harness.scroller.scrollTop).toBe(wheelTop);

      harness.fireResize();
      const touchTop = wheelTop - 36;
      act(() => {
        fireEvent.touchStart(harness.scroller);
        harness.scroller.scrollTop = touchTop;
        fireEvent.scroll(harness.scroller);
      });
      expect(harness.scroller.scrollTop).toBe(touchTop);
    } finally {
      harness.restore();
    }
  });
});
