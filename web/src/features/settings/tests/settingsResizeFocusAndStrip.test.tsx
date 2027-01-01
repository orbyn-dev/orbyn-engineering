import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { applyTheme, useUi } from "../../../product/state/ui";
import { installMockFetch, setViewportWidth } from "../../../test-support";
import { SettingsPage } from "../SettingsPage";
import { revealFocusedInScroller, revealStripItem } from "../nav/useSettingsFocusReveal";

const readCss = (p: string) => readFileSync(join(process.cwd(), "src", p), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
const rect = (top: number, left: number, width: number, height: number): DOMRect =>
  ({ x: left, y: top, top, left, width, height, right: left + width, bottom: top + height, toJSON: () => ({}) });

function makeObserverHub() {
  const entries = new Set<{ cb: ResizeObserverCallback; target: Element }>();
  class HubResizeObserver {
    private readonly targets = new Set<Element>();
    constructor(private readonly cb: ResizeObserverCallback) {}
    observe(target: Element) {
      this.targets.add(target);
      entries.add({ cb: this.cb, target });
      if (target.classList.contains("settings-page")) {
        const scale = Number.parseFloat(document.documentElement.style.getPropertyValue("zoom").trim()) || 1;
        this.cb([{ target, contentRect: { width: window.innerWidth / scale } } as ResizeObserverEntry], this as unknown as ResizeObserver);
      }
    }
    unobserve(target: Element) { this.targets.delete(target); }
    disconnect() {
      for (const e of entries) if (e.cb === this.cb && this.targets.has(e.target)) entries.delete(e);
      this.targets.clear();
    }
  }
  vi.stubGlobal("ResizeObserver", HubResizeObserver);
  return {
    emit(matcher: (el: Element) => boolean, width: number) {
      for (const e of entries) if (matcher(e.target)) e.cb([{ target: e.target, contentRect: { width } } as ResizeObserverEntry], {} as ResizeObserver);
    },
  };
}

function setViewportAndUiSize(width: number, uiSize: 14 | 16 | 18 | 20, hub: ReturnType<typeof makeObserverHub>) {
  setViewportWidth(width);
  useUi.setState({ typography: { ...useUi.getState().typography, uiSize } });
  applyTheme(useUi.getState().theme);
  fireEvent(window, new Event("resize"));
  hub.emit((el) => el.classList.contains("settings-page"), width / (uiSize / 16));
}

function installStripSpies(offsets: Map<string, [number, number]>, stripW: number, totalW: number) {
  const scrollLeftMap = new WeakMap<Element, number>();
  const origCW = Object.getOwnPropertyDescriptor(Element.prototype, "clientWidth")?.get;
  const origSW = Object.getOwnPropertyDescriptor(Element.prototype, "scrollWidth")?.get;
  const origSL = Object.getOwnPropertyDescriptor(Element.prototype, "scrollLeft");
  const origOL = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetLeft")?.get;
  const origOW = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "offsetWidth")?.get;
  const isStrip = (el: Element) => el.classList.contains("settings-nav-strip");
  const linkMeasure = (el: HTMLElement, idx: 0 | 1) =>
    el.tagName === "A" && el.closest(".settings-nav-strip") ? (offsets.get(el.textContent ?? "")?.[idx] ?? 0) : undefined;
  vi.spyOn(Element.prototype, "clientWidth", "get").mockImplementation(function (this: Element) { return isStrip(this) ? stripW : (origCW?.call(this) ?? 0); });
  vi.spyOn(Element.prototype, "scrollWidth", "get").mockImplementation(function (this: Element) { return isStrip(this) ? totalW : (origSW?.call(this) ?? 0); });
  vi.spyOn(Element.prototype, "scrollLeft", "get").mockImplementation(function (this: Element) { return isStrip(this) ? (scrollLeftMap.get(this) ?? 0) : (origSL?.get?.call(this) ?? 0); });
  vi.spyOn(Element.prototype, "scrollLeft", "set").mockImplementation(function (this: Element, v: number) { if (isStrip(this)) scrollLeftMap.set(this, v); else origSL?.set?.call(this, v); });
  vi.spyOn(HTMLElement.prototype, "offsetLeft", "get").mockImplementation(function (this: HTMLElement) { return linkMeasure(this, 0) ?? (origOL?.call(this) ?? 0); });
  vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockImplementation(function (this: HTMLElement) { return linkMeasure(this, 1) ?? (origOW?.call(this) ?? 0); });
}

beforeEach(() => {
  installMockFetch();
  useUi.getState().setPrefs({ welcomeDone: true });
  useUi.setState({
    sidebarCollapsed: false, sidebarWidth: 260, sidebarWidthCustom: false, theme: "dark",
    typography: { uiFont: "", uiSize: 16, chatSize: 16, codeFont: "", codeSize: 13, terminalSize: 12 },
  });
  applyTheme("dark");
  window.location.hash = "#/settings/general";
});

afterEach(() => {
  document.documentElement.removeAttribute("style");
  document.documentElement.removeAttribute("data-theme");
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("UX-696: revealFocusedInScroller and Settings relayout focus visibility", () => {
  it("scrolls out-of-view controls with padding, handles zoom, ignores already-visible/popup controls, and guards oversized items", () => {
    const scroller = document.createElement("div");
    const active = document.createElement("button");
    const dialog = document.createElement("dialog");
    dialog.setAttribute("open", "");
    const dialogBtn = document.createElement("button");
    dialog.appendChild(dialogBtn);
    const menu = document.createElement("div");
    menu.setAttribute("role", "menu");
    const menuItem = document.createElement("button");
    menu.appendChild(menuItem);
    scroller.append(active, dialog, menu);

    let scrollTop = 100;
    Object.defineProperty(scroller, "clientHeight", { configurable: true, value: 400 });
    Object.defineProperty(scroller, "scrollHeight", { configurable: true, value: 1200 });
    Object.defineProperty(scroller, "scrollTop", { configurable: true, get: () => scrollTop, set: (v: number) => { scrollTop = v; } });

    document.documentElement.style.zoom = "1.25";
    scroller.getBoundingClientRect = () => rect(100, 0, 500, 500);
    active.getBoundingClientRect = () => rect(650, 10, 100, 50);
    expect(revealFocusedInScroller(scroller, active)).toBe(true);
    expect(scrollTop).toBe(196);

    document.documentElement.style.zoom = "1";
    scroller.getBoundingClientRect = () => rect(100, 0, 500, 400);
    active.getBoundingClientRect = () => rect(60, 10, 100, 32);
    expect(revealFocusedInScroller(scroller, active)).toBe(true);
    expect(scrollTop).toBe(140);

    active.getBoundingClientRect = () => rect(140, 10, 100, 32);
    expect(revealFocusedInScroller(scroller, active)).toBe(false);
    expect(scrollTop).toBe(140);

    active.getBoundingClientRect = () => rect(120, 10, 100, 480);
    expect(revealFocusedInScroller(scroller, active)).toBe(false);
    active.getBoundingClientRect = () => rect(470, 10, 100, 480);
    expect(revealFocusedInScroller(scroller, active)).toBe(true);
    expect(scrollTop).toBe(510);

    dialogBtn.getBoundingClientRect = () => rect(700, 10, 100, 40);
    menuItem.getBoundingClientRect = () => rect(700, 10, 100, 40);
    expect(revealFocusedInScroller(scroller, dialogBtn)).toBe(false);
    expect(revealFocusedInScroller(scroller, menuItem)).toBe(false);
    expect(revealFocusedInScroller(scroller, scroller)).toBe(false);
  });

  it("keeps focused control revealed across 1400 -> 640 -> 1400 resize cycles at UI 20 and pauses on user wheel until focusin/keydown", async () => {
    const hub = makeObserverHub();
    setViewportAndUiSize(1400, 20, hub);
    const { container } = render(<SettingsPage section="general" onClose={() => undefined} />);
    const scale125 = within(await screen.findByRole("radiogroup", { name: "Interface scale" })).getByRole("radio", { name: "125%" });
    const scroller = container.querySelector<HTMLElement>(".settings-scroll")!;

    let scrollTop = 0;
    let docTop = 120;
    Object.defineProperty(scroller, "clientHeight", { configurable: true, value: 608 });
    Object.defineProperty(scroller, "scrollHeight", { configurable: true, value: 1400 });
    Object.defineProperty(scroller, "scrollTop", { configurable: true, get: () => scrollTop, set: (v: number) => { scrollTop = v; } });
    scroller.getBoundingClientRect = () => rect(0, 0, 800, 608 * 1.25);
    scale125.getBoundingClientRect = () => rect((docTop - scrollTop) * 1.25, 20, 120, 40 * 1.25);
    scale125.focus();

    docTop = 783;
    act(() => setViewportAndUiSize(640, 20, hub));
    expect(document.activeElement).toBe(scale125);
    expect(scrollTop).toBeGreaterThanOrEqual(783 + 40 + 16 - 608);

    fireEvent.scroll(scroller);
    docTop = 900;
    act(() => setViewportAndUiSize(1400, 20, hub));
    expect(document.activeElement).toBe(scale125);
    expect(scrollTop).toBeGreaterThanOrEqual(900 + 40 + 16 - 608);

    const pausedScroll = scrollTop;
    fireEvent.wheel(scroller);
    docTop = 100;
    act(() => setViewportAndUiSize(640, 20, hub));
    expect(scrollTop).toBe(pausedScroll);

    fireEvent.keyDown(scale125, { key: "ArrowRight" });
    act(() => setViewportAndUiSize(1400, 20, hub));
    expect(scrollTop).toBeLessThan(pausedScroll);
    expect(document.activeElement).toBe(scale125);
  });
});

describe("UX-723: revealStripItem, Settings narrow strip reveal, and responsive container CSS", () => {
  it("scrolls active strip items clear of edge fades, clamps tight slack, handles zoom, and falls back when clientWidth is 0", () => {
    const strip = document.createElement("nav");
    const item = document.createElement("a");
    strip.appendChild(item);

    let scrollLeft = 0;
    Object.defineProperty(strip, "clientWidth", { configurable: true, writable: true, value: 220 });
    Object.defineProperty(strip, "scrollWidth", { configurable: true, value: 900 });
    Object.defineProperty(strip, "scrollLeft", { configurable: true, get: () => scrollLeft, set: (v: number) => { scrollLeft = v; } });
    Object.defineProperty(item, "offsetParent", { configurable: true, value: strip });
    Object.defineProperty(item, "offsetLeft", { configurable: true, writable: true, value: 180 });
    Object.defineProperty(item, "offsetWidth", { configurable: true, writable: true, value: 166 });

    expect(revealStripItem(strip, item, 24)).toBe(true);
    expect(scrollLeft).toBe(150);
    expect(revealStripItem(strip, item, 24)).toBe(false);

    Object.assign(strip, { clientWidth: 176 });
    scrollLeft = 0;
    expect(revealStripItem(strip, item, 24)).toBe(true);
    expect(scrollLeft).toBe(180 + 166 + 5 - 176);

    Object.assign(strip, { clientWidth: 240 });
    scrollLeft = 175;
    expect(revealStripItem(strip, item, 16)).toBe(true);
    expect(scrollLeft).toBe(180 - 16);

    document.documentElement.style.zoom = "1.25";
    Object.defineProperty(item, "offsetParent", { configurable: true, value: null });
    scrollLeft = 0;
    strip.getBoundingClientRect = () => rect(0, 0, 240 * 1.25, 44 * 1.25);
    item.getBoundingClientRect = () => rect(0, 200 * 1.25, 160 * 1.25, 44 * 1.25);
    expect(revealStripItem(strip, item, 16)).toBe(true);
    expect(scrollLeft).toBe(200 + 160 + 16 - 240);

    Object.assign(strip, { clientWidth: 0 });
    item.scrollIntoView = vi.fn();
    expect(revealStripItem(strip, item)).toBe(false);
    expect(item.scrollIntoView).toHaveBeenCalledWith({ inline: "nearest", block: "nearest" });
  });

  it("reveals Providers & Models on narrow landing, keeps non-active focused tab revealed on resize/transfer, and keeps Back/Search labels", async () => {
    const hub = makeObserverHub();
    setViewportAndUiSize(320, 16, hub);
    const offsets = new Map<string, [number, number]>([
      ["General", [8, 92]], ["Keybindings", [104, 110]], ["Crew & Bots", [218, 116]], ["Providers & Models", [338, 166]],
      ["Projects", [508, 96]], ["Permissions & Safety", [608, 160]], ["Vault", [772, 76]], ["System", [852, 86]],
    ]);
    installStripSpies(offsets, 210, 960);

    const { rerender } = render(<SettingsPage section="providers" onClose={() => undefined} />);
    const nav = await screen.findByRole("navigation", { name: "Settings sections" });
    expect(nav).toHaveClass("settings-nav-strip");
    expect(screen.getByRole("button", { name: "Return to workspace" })).toBeVisible();
    const searchBtn = screen.getByRole("button", { name: "Search settings" });
    expect(searchBtn).toBeVisible();
    expect(nav.scrollLeft).toBe(338 + 166 + 22 - 210);
    expect(nav).toHaveAttribute("data-scroll-left", "true");
    expect(nav).toHaveAttribute("data-scroll-right", "true");

    fireEvent.click(searchBtn);
    expect(screen.getByRole("button", { name: "Close settings search" })).toBeVisible();
    fireEvent.click(screen.getByRole("button", { name: "Close settings search" }));

    // Un-wheeled ResizeObserver while non-active System holds focus stays revealed on System (not Providers & Models).
    const systemLink = within(nav).getByRole("link", { name: "System" });
    systemLink.focus();
    expect(nav.scrollLeft).toBe(960 - 210);
    act(() => hub.emit((el) => el === nav, 210));
    expect(document.activeElement).toBe(systemLink);
    expect(nav.scrollLeft).toBe(960 - 210);

    // User wheel pauses ResizeObserver re-reveal until section switches.
    const beforeWheel = nav.scrollLeft = 40;
    fireEvent.wheel(nav);
    act(() => hub.emit((el) => el === nav, 210));
    expect(nav.scrollLeft).toBe(beforeWheel);

    systemLink.blur();
    rerender(<SettingsPage section="projects" onClose={() => undefined} />);
    expect(nav.scrollLeft).toBe(508 + 96 + 24 - 210);

    // Wide -> narrow transition with non-active System focused keeps System revealed in the narrow strip.
    act(() => setViewportAndUiSize(1024, 16, hub));
    within(screen.getByRole("navigation", { name: "Settings sections" })).getByRole("link", { name: "System" }).focus();
    act(() => setViewportAndUiSize(320, 16, hub));
    const narrowNav = screen.getByRole("navigation", { name: "Settings sections" });
    expect(document.activeElement).toBe(within(narrowNav).getByRole("link", { name: "System" }));
    expect(narrowNav.scrollLeft).toBe(960 - 210);
  });

  it("defines stacking context and container query rules in settings-extras.css for <= 520px compact narrow strip", () => {
    const extras = readCss("features/settings/styles/settings-extras.css");
    expect(extras).toMatch(/\.settings-narrow-header\s*\{[^}]*position:\s*relative;\s*z-index:\s*5;\s*container:\s*settings-narrow\s*\/\s*inline-size;/);
    expect(extras).toMatch(/\.settings-nav-strip\s*\{[^}]*--settings-strip-fade:\s*24px;/);
    expect(extras).toMatch(/scroll-padding-inline:\s*calc\(var\(--settings-strip-fade\)\s*\+\s*4px\);/);
    const mq = /@container settings-narrow \(max-width:\s*520px\)\s*\{([\s\S]*?\n\})/.exec(extras)?.[1] ?? "";
    expect(mq).toMatch(/\.settings-narrow-strip-bar\s*\{\s*padding:\s*4px 8px;\s*gap:\s*4px;/);
    expect(mq).toMatch(/\.settings-narrow-search-btn\s*\{\s*width:\s*var\(--hit\);\s*padding:\s*0;/);
    expect(mq).toMatch(/\.settings-narrow-search-btn\s*>\s*span\s*\{\s*display:\s*none;/);
    expect(mq).toMatch(/\.settings-nav-strip\s*\{\s*--settings-strip-fade:\s*16px;/);
    expect(mq).toMatch(/\.settings-nav-strip a\s*\{\s*padding:\s*0 10px;\s*gap:\s*5px;/);
  });
});
