import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { App } from "../../../app/App";
import "../../../app/routeScreens.test-support";
import { runShellCommand } from "../../../app/shell/commands";
import { applyTheme, useUi } from "../../../product/state/ui";
import { installMockFetch, setViewportWidth } from "../../../test-support";
import { SettingsPage } from "../SettingsPage";

const readCss = (p: string) => readFileSync(join(process.cwd(), "src", p), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
const liveObservers = new Set<{ cb: ResizeObserverCallback; target: Element }>();
const emitObservers = (w: number) => liveObservers.forEach((e) => e.cb([{ target: e.target, contentRect: { width: w } } as ResizeObserverEntry], {} as ResizeObserver));

function installScaledResizeObserver() {
  class ScaledResizeObserver {
    private target: Element | null = null;
    constructor(private readonly cb: ResizeObserverCallback) {}
    observe(target: Element) {
      this.target = target;
      if (!target.classList.contains("settings-page")) return;
      liveObservers.add({ cb: this.cb, target });
      const raw = document.documentElement.style.getPropertyValue("zoom").trim();
      const s = raw ? Number.parseFloat(raw) : 1;
      this.cb([{ target, contentRect: { width: window.innerWidth / (Number.isFinite(s) && s > 0 ? s : 1) } } as ResizeObserverEntry], this as unknown as ResizeObserver);
    }
    unobserve() {}
    disconnect() { for (const e of liveObservers) if (e.cb === this.cb && e.target === this.target) liveObservers.delete(e); }
  }
  vi.stubGlobal("ResizeObserver", ScaledResizeObserver);
}

function setViewportAndUiSize(width: number, uiSize: 14 | 16 | 18 | 20) {
  setViewportWidth(width);
  useUi.setState({ typography: { ...useUi.getState().typography, uiSize } });
  applyTheme(useUi.getState().theme);
  fireEvent(window, new Event("resize"));
  emitObservers(width / (uiSize / 16));
}

function expectUnifiedLayout(container: HTMLElement, mode: "wide" | "narrow", opts?: { shell?: HTMLElement | null; searchOpen?: boolean }) {
  const page = container.querySelector(".settings-page");
  const nav = screen.getByRole("navigation", { name: "Settings sections" });
  expect(nav).toBeVisible();
  if (mode === "wide") {
    expect(page).not.toHaveAttribute("data-narrow");
    expect(nav).toHaveClass("settings-nav");
    expect(container.querySelector(".settings-side")).not.toHaveAttribute("hidden");
    expect(container.querySelector(".settings-narrow-header")).toBeNull();
    expect(screen.getByRole("combobox", { name: "Search settings" })).toBeVisible();
    if (opts?.shell) { expect(opts.shell).toHaveAttribute("data-nav", "shown"); expect(screen.getByRole("button", { name: "Hide sidebar" })).toBeVisible(); }
    return;
  }
  expect(page).toHaveAttribute("data-narrow", "true");
  expect(nav).toHaveClass("settings-nav-strip");
  expect(container.querySelector(".settings-side")).toHaveAttribute("hidden");
  expect(screen.getByRole("button", { name: opts?.searchOpen ? "Close settings search" : "Search settings" })).toBeVisible();
  if (opts?.shell) { expect(opts.shell).toHaveAttribute("data-nav", "hidden"); expect(screen.queryByRole("button", { name: /sidebar/i })).toBeNull(); }
}

beforeEach(() => {
  liveObservers.clear(); installMockFetch(); installScaledResizeObserver();
  useUi.getState().setPrefs({ welcomeDone: true });
  useUi.setState({ sidebarCollapsed: false, sidebarWidth: 260, sidebarWidthCustom: false, theme: "dark", typography: { uiFont: "", uiSize: 16, chatSize: 16, codeFont: "", codeSize: 13, terminalSize: 12 } });
  applyTheme("dark");
  window.location.hash = "#/settings/general";
  Element.prototype.scrollIntoView = vi.fn();
});

afterEach(() => {
  liveObservers.clear();
  document.documentElement.removeAttribute("style");
  document.documentElement.removeAttribute("data-theme");
  vi.unstubAllGlobals(); vi.restoreAllMocks();
});

describe("UX-680 & UX-695: unified Settings layout and navigation across zoom and resize", () => {
  it("UX-695: keeps desktop sidebar and Settings search intact across 672–768 px at UI size 14 and swaps cleanly at 671 px", async () => {
    setViewportAndUiSize(768, 14);
    const { container } = render(<App />);
    await screen.findByRole("region", { name: "Settings" }, { timeout: 8000 });
    const shell = container.querySelector<HTMLElement>(".shell")!;
    for (const w of [768, 767, 700, 673, 672] as const) { act(() => setViewportAndUiSize(w, 14)); expectUnifiedLayout(container, "wide", { shell }); }
    act(() => setViewportAndUiSize(671, 14));
    expectUnifiedLayout(container, "narrow", { shell });
    for (const w of [672, 673, 767, 768] as const) { act(() => setViewportAndUiSize(w, 14)); expectUnifiedLayout(container, "wide", { shell }); }
  });

  it("UX-680: keeps narrow strip synchronized across 767–959 px at UI 20 (960 wide) and 863/864 px at UI 18", async () => {
    setViewportAndUiSize(767, 20);
    const { container } = render(<App />);
    await screen.findByRole("region", { name: "Settings" }, { timeout: 8000 });
    const shell = container.querySelector<HTMLElement>(".shell")!;
    for (const w of [767, 768, 899, 900, 959] as const) { act(() => setViewportAndUiSize(w, 20)); expectUnifiedLayout(container, "narrow", { shell }); expect(runShellCommand("sidebar.toggle", { name: "settings", section: "general" })).toBe(false); }
    act(() => setViewportAndUiSize(960, 20));
    expectUnifiedLayout(container, "wide", { shell });
    for (const w of [959, 900, 899, 768, 767] as const) { act(() => setViewportAndUiSize(w, 20)); expectUnifiedLayout(container, "narrow", { shell }); }
    act(() => setViewportAndUiSize(863, 18)); expectUnifiedLayout(container, "narrow", { shell });
    act(() => setViewportAndUiSize(864, 18)); expectUnifiedLayout(container, "wide", { shell });
  });

  it("UX-680: updates layout and preserves focus when changing UI size live while Appearance scale or Search is focused", async () => {
    const user = userEvent.setup();
    setViewportAndUiSize(900, 16);
    const { container } = render(<App />);
    await screen.findByRole("region", { name: "Settings" }, { timeout: 8000 });
    expectUnifiedLayout(container, "wide");
    const scaleGroup = await screen.findByRole("radiogroup", { name: "Interface scale" });
    const scale125 = within(scaleGroup).getByRole("radio", { name: "125%" });
    await user.click(scale125); act(() => emitObservers(900 / 1.25));
    await waitFor(() => expectUnifiedLayout(container, "narrow")); expect(scale125).toHaveFocus();
    const scale100 = within(scaleGroup).getByRole("radio", { name: "100%" });
    await user.click(scale100); act(() => emitObservers(900));
    await waitFor(() => expectUnifiedLayout(container, "wide")); expect(scale100).toHaveFocus();
    const wideSearch = screen.getByRole("combobox", { name: "Search settings" });
    await user.click(wideSearch); expect(wideSearch).toHaveFocus();
    act(() => setViewportAndUiSize(900, 20));
    await waitFor(() => { expectUnifiedLayout(container, "narrow", { searchOpen: true }); expect(screen.getByRole("combobox", { name: "Search settings" })).toHaveFocus(); });
  });

  it("UX-695: keeps section navigation and local search working via pointer and keyboard at 672 px (UI 14) and 900 px (UI 20)", async () => {
    const user = userEvent.setup();
    setViewportAndUiSize(672, 14);
    const { container } = render(<App />);
    await screen.findByRole("heading", { level: 1, name: "General" }, { timeout: 8000 });
    expectUnifiedLayout(container, "wide");
    await user.type(screen.getByRole("combobox", { name: "Search settings" }), "shortcut");
    const listbox = screen.getByRole("listbox", { name: "Search results" });
    const targetOption = within(listbox).getByRole("option", { name: "Keybindings" });
    for (let i = 0; i < within(listbox).getAllByRole("option").indexOf(targetOption); i += 1) await user.keyboard("{ArrowDown}");
    expect(targetOption).toHaveAttribute("data-active", "true");
    await user.keyboard("{Enter}");
    await screen.findByRole("heading", { level: 1, name: "Keybindings" });
    expect(window.location.hash).toBe("#/settings/keybindings");
    act(() => setViewportAndUiSize(900, 20));
    expectUnifiedLayout(container, "narrow");
    await user.click(screen.getByRole("button", { name: "Search settings" }));
    const narrowSearch = await screen.findByRole("combobox", { name: "Search settings" });
    expect(narrowSearch).toHaveFocus(); await user.type(narrowSearch, "providers");
    await user.click(await screen.findByRole("option", { name: "Providers & Models" }));
    await screen.findByRole("heading", { level: 1, name: "Providers & Models" });
    expect(window.location.hash).toBe("#/settings/providers");
    await user.click(within(screen.getByRole("navigation", { name: "Settings sections" })).getByRole("link", { name: "General" }));
    await screen.findByRole("heading", { level: 1, name: "General" });
  });

  it("stays synchronized without ResizeObserver, preserves nav focus across transitions, and never steals focus when collapsed", async () => {
    vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
    setViewportAndUiSize(672, 14);
    const { container, unmount } = render(<SettingsPage section="general" onClose={() => undefined} />);
    await screen.findByRole("heading", { level: 1, name: "General" });
    expectUnifiedLayout(container, "wide");
    act(() => setViewportAndUiSize(671, 14)); await waitFor(() => expectUnifiedLayout(container, "narrow"));
    act(() => setViewportAndUiSize(900, 20)); expectUnifiedLayout(container, "narrow");
    act(() => setViewportAndUiSize(960, 20)); await waitFor(() => expectUnifiedLayout(container, "wide"));
    unmount();

    installScaledResizeObserver();
    setViewportAndUiSize(672, 14);
    const r = render(<SettingsPage section="general" onClose={() => undefined} />);
    within(await screen.findByRole("navigation", { name: "Settings sections" })).getByRole("link", { name: "Providers & Models" }).focus();
    act(() => setViewportAndUiSize(671, 14));
    expectUnifiedLayout(r.container, "narrow");
    expect(within(screen.getByRole("navigation", { name: "Settings sections" })).getByRole("link", { name: "Providers & Models" })).toHaveFocus();
    act(() => setViewportAndUiSize(767, 14));
    expectUnifiedLayout(r.container, "wide");
    expect(within(screen.getByRole("navigation", { name: "Settings sections" })).getByRole("link", { name: "Providers & Models" })).toHaveFocus();
    act(() => { expect(runShellCommand("sidebar.toggle", { name: "settings", section: "general" })).toBe(true); });
    expect(useUi.getState().sidebarCollapsed).toBe(true);
    expect(r.container.querySelector(".settings-page")).toHaveAttribute("data-sidebar-collapsed", "true");
    // Narrow + collapsed -> wide -> narrow must clear stale nav tab and never steal focus back from main content.
    act(() => { useUi.setState({ sidebarCollapsed: false }); setViewportAndUiSize(671, 14); });
    within(screen.getByRole("navigation", { name: "Settings sections" })).getByRole("link", { name: "Providers & Models" }).focus();
    act(() => { useUi.setState({ sidebarCollapsed: true }); setViewportAndUiSize(768, 14); });
    const title = screen.getByRole("heading", { level: 1, name: "General" });
    title.focus();
    act(() => setViewportAndUiSize(671, 14));
    expect(title).toHaveFocus();
  });

  it("keeps main pane shrinking, floating titlebar clearance, and Cursor account picker constrained in CSS", () => {
    expect(readCss("features/settings/styles/settings-page.css")).toMatch(/\.settings-main\s*\{[^}]*min-width:\s*0;/s);
    expect(readCss("features/settings/styles/settings-extras.css")).toMatch(/\.shell:has\(>\s*\.titlebar\[data-bar="float"\]\)\s+\.settings-page\[data-narrow="true"\]\s+\.settings-main\s*\{\s*padding-top:\s*var\(--titlebar-h\);/);
    expect(readCss("features/settings/styles/design-layout.css")).toMatch(/\.settings-page \.setting-line:not\(\.setting-line-stacked\) > \.setting-line-control\s*\{[^}]*min-width:\s*0;\s*max-width:\s*100%;/s);
    expect(readCss("features/settings/providers/cursor/cursorCard.css")).toMatch(/\.cursor-auth-select\s*\{[^}]*min-width:\s*min\(196px,\s*100%\);\s*max-width:\s*100%;/s);
  });
});
