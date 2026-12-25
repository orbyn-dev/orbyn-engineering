import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { installMockFetch, setViewportWidth } from "../../test-support";
import { useUi } from "../../product/state/ui";
import "../routeScreens.test-support";
import { App } from "../App";

const readCss = (path: string) => readFileSync(join(process.cwd(), "src", path), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

/** The declaration body of the first rule whose selector list names `selector` exactly. */
const rule = (css: string, selector: string) => {
  for (const [, selectors = "", body = ""] of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (selectors.split(",").some((part) => part.trim() === selector)) return body;
  }
  return "";
};

beforeEach(() => {
  installMockFetch();
  useUi.getState().setPrefs({ welcomeDone: true });
  useUi.setState({ sidebarCollapsed: false, sidebarWidth: 260, sidebarWidthCustom: false });
  window.location.hash = "#/settings/general";
});

describe("Settings sidebar sync", () => {
  it("keeps one history Back, labels the Settings return, and shares the sidebar width with a live resize rail", async () => {
    setViewportWidth(1024);
    const { container } = render(<App />);
    const settings = await screen.findByRole("region", { name: "Settings" }, { timeout: 8000 });
    expect(within(settings).getByRole("button", { name: "Return to workspace" })).toBeVisible();
    expect(within(settings).queryByRole("button", { name: "Back" })).toBeNull();
    const historyBack = screen.getAllByRole("button", { name: "Back" });
    expect(historyBack).toHaveLength(1);
    expect(historyBack[0]?.closest(".titlebar")).not.toBeNull();

    const shell = container.querySelector<HTMLElement>(".shell")!;
    expect(shell).toHaveAttribute("data-settings", "true");
    expect(shell).toHaveAttribute("data-nav", "shown");
    expect(container.querySelector(".titlebar")).toHaveAttribute("data-nav", "shown");
    expect(shell.style.getPropertyValue("--sidebar-w")).toBe("260px");
    expect(container.querySelector(".sidebar")).toBeNull();

    const rail = within(settings).getByRole("separator", { name: "Resize sidebar" });
    expect(rail).toHaveAttribute("aria-valuenow", "260");
    rail.setPointerCapture = vi.fn();
    fireEvent.pointerDown(rail, { pointerId: 1, clientX: 260 });
    fireEvent.pointerMove(rail, { pointerId: 1, clientX: 296 });
    expect(shell.style.getPropertyValue("--sidebar-w")).toBe("296px");
    fireEvent.pointerMove(rail, { pointerId: 1, clientX: 600 });
    expect(shell.style.getPropertyValue("--sidebar-w")).toBe("420px");
    fireEvent.pointerMove(rail, { pointerId: 1, clientX: 296 });
    fireEvent.lostPointerCapture(rail, { pointerId: 1 });
    expect(useUi.getState().sidebarWidth).toBe(296);
    expect(useUi.getState().sidebarWidthCustom).toBe(true);
    expect(localStorage.getItem("orbyn.prefs.v1")).toContain('"sidebarWidth":296');
    expect(rail).toHaveAttribute("aria-valuenow", "296");
    expect(screen.getByRole("button", { name: "Hide sidebar" })).toBeVisible();
  });

  it("collapses and restores the Settings sidebar from the title bar and from the shared state", async () => {
    setViewportWidth(1024);
    const user = userEvent.setup();
    const { container } = render(<App />);
    await screen.findByRole("region", { name: "Settings" }, { timeout: 8000 });
    const shell = container.querySelector<HTMLElement>(".shell")!;
    const page = container.querySelector<HTMLElement>(".settings-page")!;
    const toggle = screen.getByRole("button", { name: "Hide sidebar" });
    expect(toggle).toHaveAttribute("data-sidebar-toggle");
    await user.click(toggle);
    await waitFor(() => expect(useUi.getState().sidebarCollapsed).toBe(true));
    expect(page).toHaveAttribute("data-sidebar-collapsed", "true");
    expect(shell).toHaveAttribute("data-nav", "hidden");
    const show = screen.getByRole("button", { name: "Show sidebar" });
    expect(show).toHaveAttribute("aria-expanded", "false");
    await user.click(show);
    await waitFor(() => expect(useUi.getState().sidebarCollapsed).toBe(false));
    expect(page).not.toHaveAttribute("data-sidebar-collapsed");
    expect(shell).toHaveAttribute("data-nav", "shown");
    expect(screen.getByRole("button", { name: "Hide sidebar" })).toHaveAttribute("aria-expanded", "true");
    expect(container.querySelector(".sidebar")).toBeNull();
  });

  it("uses the narrow Settings horizontal category strip at 390 px and hides the title bar sidebar toggle", async () => {
    setViewportWidth(390);
    const original = globalThis.ResizeObserver;
    class Measured {
      constructor(private readonly cb: ResizeObserverCallback) {}
      observe() { this.cb([{ contentRect: { width: 390 } } as ResizeObserverEntry], this as unknown as ResizeObserver); }
      disconnect() {}
      unobserve() {}
    }
    vi.stubGlobal("ResizeObserver", Measured);
    try {
      const user = userEvent.setup();
      const { container } = render(<App />);
      const settings = await screen.findByRole("region", { name: "Settings" }, { timeout: 8000 });
      const nav = within(settings).getByRole("navigation", { name: "Settings sections" });
      expect(nav).toHaveClass("settings-nav-strip");
      expect(nav).toBeVisible();
      expect(within(settings).getByRole("button", { name: "Return to workspace" })).toBeVisible();
      expect(screen.queryByRole("button", { name: /sidebar/ })).toBeNull();
      expect(container.querySelector(".shell")).toHaveAttribute("data-nav", "hidden");
      await user.click(within(settings).getByRole("button", { name: "Search settings" }));
      expect(within(settings).getByRole("combobox", { name: "Search settings" })).toBeVisible();
    } finally {
      if (original) vi.stubGlobal("ResizeObserver", original);
      else Reflect.deleteProperty(globalThis, "ResizeObserver");
    }
  });
});

describe("Settings sidebar styles", () => {
  const pages = readCss("features/settings/styles/settings-page.css");
  const extras = readCss("features/settings/styles/settings-extras.css");
  const controls = readCss("features/settings/styles/design-controls.css");
  const toasts = readCss("product/ui/styles/popovers-toasts.css");
  const windowFrame = readCss("styles/windowFrame.css");
  const shellCss = readCss("styles/shell.css");
  const windowsSize = readCss("styles/windowsSize.css");

  it("takes the shared sidebar width, top padding, divider, row size, radius, type and hover token", () => {
    expect(pages).not.toContain("--settings-side-w");
    expect(pages).toContain("grid-template-columns: var(--sidebar-w, 260px) minmax(0, 1fr);");
    expect(rule(pages, ".settings-side")).toMatch(/width:\s*var\(--sidebar-w, 260px\);/);
    expect(rule(pages, ".settings-side")).toMatch(/padding:\s*46px 10px 10px;/);
    expect(rule(pages, ".settings-side")).toMatch(/border-right:\s*1px solid var\(--color-border\);/);
    expect(rule(pages, ".settings-side")).toMatch(/background:\s*var\(--color-sidebar\);/);
    expect(rule(pages, ".settings-side")).toMatch(/overflow:\s*visible;/);
    // The search menu anchors inside .settings-search-wrap so the sidebar never clips its drop shadow.
    expect(rule(pages, ".settings-side")).toMatch(/position:\s*relative;/);
    expect(rule(pages, ".settings-page")).toMatch(/position:\s*relative;/);
    expect(rule(pages, ".settings-page .settings-side .preferences-back")).toMatch(/gap:\s*6px;/);
    expect(rule(pages, ".settings-page .settings-side .preferences-back")).toMatch(/padding:\s*0 6px;/);
    expect(rule(pages, ".settings-page .settings-side .preferences-back")).toMatch(/border:\s*0;/);
    expect(rule(pages, ".settings-page .settings-side .preferences-back")).toMatch(/font-size:\s*var\(--text-meta\);/);
    expect(rule(pages, ".settings-nav a")).toMatch(/height:\s*32px;/);
    expect(rule(pages, ".settings-nav a")).toMatch(/min-height:\s*32px;/);
    expect(rule(pages, ".settings-nav a")).toMatch(/border-radius:\s*var\(--radius-7\);/);
    expect(rule(pages, ".settings-nav a")).toMatch(/font-size:\s*var\(--text-nav\);/);
    expect(rule(pages, ".settings-nav a:hover")).toMatch(/background:\s*var\(--color-rowHover\);/);
    expect(pages).not.toMatch(/\.settings-nav a:hover\s*\{[^}]*--color-hover/);
    expect(rule(controls, ".settings-search-wrap")).toMatch(/position:\s*relative;/);
    expect(rule(controls, ".settings-search-menu")).toMatch(/left:\s*0;/);
    expect(rule(controls, ".settings-search-menu")).toMatch(/right:\s*0;/);
    expect(rule(controls, ".settings-search-menu")).toMatch(/width:\s*100%;/);
  });

  it("scrolls only the nav and hides its desktop scrollbar", () => {
    const nav = rule(pages, ".settings-nav");
    expect(nav).toMatch(/flex:\s*1 1 auto;/);
    expect(nav).toMatch(/overflow-y:\s*auto;/);
    expect(nav).toMatch(/min-height:\s*0;/);
    expect(nav).toMatch(/scrollbar-width:\s*none;/);
    expect(pages).toMatch(/\.settings-nav::-webkit-scrollbar\s*\{\s*display:\s*none;\s*\}/);
  });

  it("draws the <= 640 px Settings drawer with the synced width, shadow, scrim and Open Settings navigation bar", () => {
    const drawer = rule(extras, ".settings-page > .settings-side");
    expect(drawer).toMatch(/position:\s*absolute;/);
    expect(drawer).toMatch(/inset:\s*0 auto 0 0;/);
    expect(drawer).toMatch(/z-index:\s*3;/);
    expect(drawer).toMatch(/width:\s*var\(--sidebar-w, 260px\);/);
    expect(drawer).toMatch(/max-width:\s*82%;/);
    expect(drawer).toMatch(/box-shadow:\s*16px 0 44px var\(--color-shadow\);/);
    expect(drawer).toMatch(/visibility:\s*hidden;/);
    expect(rule(extras, '.settings-page[data-nav-open="true"] > .settings-side')).toMatch(/visibility:\s*visible;/);
    expect(rule(pages, ".settings-scrim")).toMatch(/background:\s*var\(--color-backdrop\);/);
    expect(rule(pages, ".settings-scrim")).toMatch(/z-index:\s*2;/);
    expect(rule(pages, ".settings-narrow-bar")).toMatch(/padding:\s*8px 16px;/);
    expect(rule(pages, ".settings-narrow-bar")).toMatch(/border-bottom:\s*1px solid var\(--color-border\);/);
    expect(rule(pages, ".settings-nav a")).toMatch(/height:\s*32px;/);
    expect(rule(pages, ".settings-nav a:focus-visible")).toMatch(/outline-offset:\s*-2px;/);
    expect(extras).not.toMatch(/\.settings-nav\s*\{[^}]*flex-direction:\s*row/);
    expect(extras).not.toMatch(/#[0-9a-fA-F]{3,8}\b/);
  });

  it("reserves toast clearance, lifts toasts with --toast-lift, and hides the narrow rail", () => {
    expect(rule(pages, ".settings-body")).toMatch(/padding:\s*6px 32px 76px;/);
    expect(extras).toMatch(/\.settings-body\s*\{\s*padding:\s*6px 16px 76px;/);
    expect(rule(toasts, ".toasts")).toContain("var(--toast-lift, 0px)");
    expect(extras).toMatch(/\.settings-page > \.sidebar-rail-wrap\s*\{\s*display:\s*none;/);
  });

  it("splits the Windows wide title bar and scales the Settings sidebar rows like Chat", () => {
    expect(windowFrame).toContain(".sidebar,\n:root[data-window-frame=\"windows\"]");
    expect(windowFrame).toMatch(/:is\(\[data-layout="wide"\], \[data-layout="xwide"\]\) \.sidebar,\s*\n:root\[data-window-frame="windows"\][^}]*\.settings-side \{\s*padding-top: 4px;/);
    expect(windowFrame).toMatch(/\.shell\[data-settings="true"\]\[data-nav="shown"\][^{]*> \.titlebar \{[^}]*calc\(var\(--sidebar-w\) - 1px\)/);
    expect(shellCss).toMatch(/\.shell\[data-settings\]:not\(\[data-layout="phone"\]\) \.main \{[^}]*grid-column: 1 \/ -1;/);
    expect(windowsSize).toMatch(/:is\(\.sidebar, \.settings-side, \.iss-toolbar, \.iss-table\)/);
    expect(windowsSize).toMatch(/\.settings-side \.settings-nav a \{\s*height: 36px;/);
  });
});
