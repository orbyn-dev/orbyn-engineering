import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import type { Thread } from "../../../api/types";
import { useConnection } from "../../../product/state/connection";
import { applyTheme, RIGHT_TAB_IDS, useUi, type BuiltinTab } from "../../../product/state/ui";
import { installMockFetch, setViewportWidth } from "../../../test-support";
import { PanelHost } from "../PanelHost";
import { revealPanelTab } from "../strip/PanelTabBar";

const thread = { id: "thread-1", engine: "claude" } as Thread;

function closedExcept(open: readonly BuiltinTab[]): BuiltinTab[] {
  return RIGHT_TAB_IDS.filter((id) => !open.includes(id));
}

function setMetrics(
  el: HTMLElement,
  metrics: Partial<Record<"clientWidth" | "scrollWidth" | "offsetLeft" | "offsetWidth" | "scrollLeft", number>>,
  writableScrollLeft = false,
) {
  for (const [key, value] of Object.entries(metrics)) {
    if (key === "scrollLeft" && writableScrollLeft) {
      let current = value ?? 0;
      Object.defineProperty(el, "scrollLeft", {
        configurable: true,
        get: () => current,
        set: (next: number) => {
          current = next;
        },
      });
    } else {
      Object.defineProperty(el, key, { configurable: true, value });
    }
  }
}

function mockStripGeometry(stripWidth: number, tabCount: number, tabWidth = 110) {
  const endWidth = 103;
  const addWidth = 44;
  const tabsWidth = stripWidth - 12 - endWidth - addWidth - 8;
  const tabsScrollWidth = tabCount * tabWidth + Math.max(0, tabCount - 1) * 2 + 4;
  const scrollMap = new WeakMap<HTMLElement, number>();
  vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(function (this: HTMLElement) {
    if (this.classList.contains("ctx-strip")) return stripWidth;
    if (this.classList.contains("ctx-tabs")) return tabsWidth;
    return 0;
  });
  vi.spyOn(HTMLElement.prototype, "offsetWidth", "get").mockImplementation(function (this: HTMLElement) {
    if (this.classList.contains("ctx-end")) return endWidth;
    if (this.classList.contains("ctx-add")) return addWidth;
    if (this.classList.contains("ctx-tab")) return tabWidth;
    return 0;
  });
  vi.spyOn(HTMLElement.prototype, "scrollWidth", "get").mockImplementation(function (this: HTMLElement) {
    return this.classList.contains("ctx-tabs") ? tabsScrollWidth : 0;
  });
  vi.spyOn(HTMLElement.prototype, "offsetLeft", "get").mockImplementation(function (this: HTMLElement) {
    if (!this.classList.contains("ctx-tab")) return 0;
    const siblings = [...(this.parentElement?.querySelectorAll<HTMLElement>(".ctx-tab") ?? [])];
    const index = Math.max(0, siblings.indexOf(this));
    return 2 + index * (tabWidth + 2);
  });
  vi.spyOn(HTMLElement.prototype, "scrollLeft", "get").mockImplementation(function (this: HTMLElement) {
    return scrollMap.get(this) ?? 0;
  });
  vi.spyOn(HTMLElement.prototype, "scrollLeft", "set").mockImplementation(function (this: HTMLElement, next: number) {
    scrollMap.set(this, next);
  });
  return { tabsWidth, tabsScrollWidth };
}

describe("UX-602 maximized panel tab visibility and focus reveal", () => {
  const root = document.documentElement;
  let initialState: ReturnType<typeof useUi.getState>;

  beforeEach(() => {
    initialState = useUi.getState();
    installMockFetch();
    vi.spyOn(api, "diff").mockResolvedValue([]);
    vi.spyOn(api, "keybindings").mockResolvedValue({ rules: [], issues: [] } as never);
    useConnection.setState({ offline: false, serviceDown: false, crewPreview: false });
  });

  afterEach(() => {
    useUi.setState(initialState);
    root.removeAttribute("style");
    for (const key of Object.keys(root.dataset)) delete root.dataset[key];
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("drops narrow maximized strip below floating titlebar with inset dividers across UI 14-20 and Windows", () => {
    const css = readFileSync(join(process.cwd(), "src/styles/panelStrip.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
    expect(css).toMatch(/\.ctx-tabs\s*\{[^}]*scroll-padding-inline:\s*4px;/s);
    expect(css).toMatch(/\.context\[data-maximized\]\s*\{[^}]*container:\s*panel-context\s*\/\s*inline-size;/s);

    // UI 14 at 640px has 640 / 0.875 = 731.4px container width, covered by max-width: 740px.
    expect(640 / 0.875).toBeLessThanOrEqual(740);

    const blocks: [RegExp, RegExp[]][] = [
      [
        /@container panel-context \(max-width:\s*740px\)\s*\{([\s\S]*?)\n\}/,
        [
          /\.shell:has\(>\s*\.titlebar\[data-nav="hidden"\]\[data-bar="float"\]\)\s+\.context\[data-maximized\]:not\(:has\(>\s*\.drawer-head\)\)\s*>\s*\.ctx-strip/,
          /\.shell:has\(>\s*\.titlebar\[data-nav="hidden"\]\[data-bar="float"\]\s+\.titlebar-end:not\(:empty\)\)\s+\.context\[data-maximized\]:not\(:has\(>\s*\.drawer-head\)\)\s*>\s*\.ctx-strip/,
        ],
      ],
      [
        /@container panel-context \(max-width:\s*600px\)\s*\{([\s\S]*?)\n\}/,
        [
          /:root\[data-window-frame="windows"\]\s+\.shell:has\(>\s*\.titlebar\[data-bar="float"\]\s+\.titlebar-end:not\(:empty\)\)\s+\.context\[data-maximized\]:not\(:has\(>\s*\.drawer-head\)\)\s*>\s*\.ctx-strip/,
        ],
      ],
      [
        /@container panel-context \(max-width:\s*520px\)\s*\{([\s\S]*?)\n\}/,
        [
          /\.shell:has\(>\s*\.titlebar\[data-bar="float"\]\s+\.titlebar-end:not\(:empty\)\)\s+\.context\[data-maximized\]:not\(:has\(>\s*\.drawer-head\)\)\s*>\s*\.ctx-strip/,
        ],
      ],
    ];
    for (const [blockRe, selectors] of blocks) {
      const body = blockRe.exec(css)?.[1] ?? "";
      for (const sel of selectors) expect(body).toMatch(sel);
      expect(body).toMatch(/margin-top:\s*var\(--titlebar-h\);/);
      expect(body).toMatch(/padding-left:\s*6px;/);
      expect(body).toMatch(/padding-right:\s*6px;/);
      expect(body).toMatch(/border-bottom:\s*0;/);
      expect(body).toMatch(/box-shadow:\s*inset 0 1px var\(--color-divider\),\s*inset 0 -1px var\(--color-divider\);/);
      expect(body).not.toMatch(/border-top:/);
    }

    expect(css).toMatch(
      /\.shell:has\(>\s*\.titlebar\[data-bar="float"\]\s+\.titlebar-end:not\(:empty\)\)\s+\.context\[data-maximized\]:not\(:has\(>\s*\.drawer-head\)\)\s*>\s*\.ctx-strip[^}]*padding-right:\s*max\(6px,\s*calc\(var\(--bar-end-w,\s*0px\)\s*\+\s*14px\s*\+\s*6px\)\);/s,
    );
    expect(css).toMatch(
      /\.shell:has\(>\s*\.titlebar\[data-nav="hidden"\]\[data-bar="float"\]\)\s+\.context\[data-maximized\]:not\(:has\(>\s*\.drawer-head\)\)\s*>\s*\.ctx-strip\s*\{[^}]*padding-left:\s*max\(8px,\s*var\(--bar-lead,\s*0px\)\);/s,
    );
  });

  it.each(
    [600, 640].flatMap((viewportWidth) =>
      [1, 3].flatMap((tabCount) =>
        (["light", "dark", "dim"] as const).map((themeName) => ({ viewportWidth, tabCount, themeName })),
      ),
    ),
  )(
    "fits or scrolls Activity tab completely into .ctx-tabs at $viewportWidth px UI 20 ($tabCount tabs, $themeName)",
    ({ viewportWidth, tabCount, themeName }) => {
      setViewportWidth(viewportWidth);
      const openTabs: BuiltinTab[] = tabCount === 1 ? ["activity"] : ["diff", "browser", "activity"];
      useUi.setState({
        panelOpen: true,
        panelTab: "activity",
        panelMaximized: true,
        panelTabOrder: [...RIGHT_TAB_IDS],
        panelTabsClosed: closedExcept(openTabs),
        darkPreset: themeName === "dim" ? "dim" : null,
        typography: { ...initialState.typography, uiSize: 20 },
      });
      applyTheme(themeName === "light" ? "light" : "dark");
      expect(root.style.getPropertyValue("zoom")).toBe("1.25");

      const { tabsWidth, tabsScrollWidth } = mockStripGeometry(viewportWidth / 1.25, tabCount);
      render(<PanelHost thread={thread} mode="overlay" closing={false} moves={false} maximized onToggleMaximize={() => {}} onReturn={() => {}} />);

      const tabList = screen.getByRole("tablist", { name: "Panel tabs" });
      const activityItem = within(tabList).getByRole("tab", { name: "Activity" }).closest<HTMLElement>(".ctx-tab")!;
      const plusBtn = screen.getByRole("button", { name: "Open a tab" });

      if (tabCount === 1 || viewportWidth === 640) {
        expect(tabsScrollWidth).toBeLessThanOrEqual(tabsWidth);
        expect(tabList.scrollLeft).toBe(0);
      } else {
        expect(tabsScrollWidth).toBeGreaterThan(tabsWidth);
        expect(tabList.scrollLeft).toBe(tabsScrollWidth - tabsWidth);
      }
      expect(activityItem.offsetLeft).toBeGreaterThanOrEqual(tabList.scrollLeft);
      expect(activityItem.offsetLeft + activityItem.offsetWidth).toBeLessThanOrEqual(tabList.scrollLeft + tabList.clientWidth);
      expect(plusBtn).not.toHaveAttribute("data-attention");
    },
  );

  it("reveals the whole focused tab on Tab, Shift+Tab, Open a tab menu return/selection, and Arrow keys", async () => {
    const user = userEvent.setup();
    const scrollIntoView = vi.spyOn(HTMLElement.prototype, "scrollIntoView").mockImplementation(() => undefined);
    setViewportWidth(640);
    useUi.setState({
      panelOpen: true,
      panelTab: "activity",
      panelMaximized: true,
      panelTabOrder: [...RIGHT_TAB_IDS],
      panelTabsClosed: closedExcept(["diff", "browser", "activity"]),
      typography: { ...initialState.typography, uiSize: 20 },
    });

    const { container } = render(
      <>
        <button type="button">Before strip</button>
        <PanelHost thread={thread} mode="overlay" closing={false} moves={false} maximized onToggleMaximize={() => {}} onReturn={() => {}} />
      </>,
    );

    const beforeBtn = container.querySelector<HTMLButtonElement>("button")!;
    const tabList = screen.getByRole("tablist", { name: "Panel tabs" });
    const diffTab = within(tabList).getByRole("tab", { name: "Changes" });
    const browserTab = within(tabList).getByRole("tab", { name: "Browser" });
    const activityTab = within(tabList).getByRole("tab", { name: "Activity" });
    const diffItem = diffTab.closest<HTMLElement>(".ctx-tab")!;
    const browserItem = browserTab.closest<HTMLElement>(".ctx-tab")!;
    const activityItem = activityTab.closest<HTMLElement>(".ctx-tab")!;
    const plusBtn = screen.getByRole("button", { name: "Open a tab" });

    setMetrics(tabList, { clientWidth: 240, scrollWidth: 320, scrollLeft: 0 }, true);
    setMetrics(diffItem, { offsetLeft: 2, offsetWidth: 104 });
    setMetrics(browserItem, { offsetLeft: 108, offsetWidth: 104 });
    setMetrics(activityItem, { offsetLeft: 214, offsetWidth: 104 });

    // 1. Shift+Tab from Open a tab reveals offscreen Activity tab without calling scrollIntoView.
    plusBtn.focus();
    tabList.scrollLeft = 0;
    scrollIntoView.mockClear();
    await user.tab({ shift: true });
    expect(activityTab).toHaveFocus();
    expect(tabList.scrollLeft).toBe(80);
    expect(scrollIntoView).not.toHaveBeenCalled();

    // 2. Opening Open a tab menu and pressing Shift+Tab returns focus to Activity and reveals it.
    await user.click(plusBtn);
    expect(await screen.findByRole("menu", { name: "Open a tab" })).toBeVisible();
    tabList.scrollLeft = 0;
    await user.tab({ shift: true });
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Open a tab" })).toBeNull());
    expect(activityTab).toHaveFocus();
    expect(tabList.scrollLeft).toBe(80);

    // 3. ArrowLeft walks Browser -> Changes (revealing Changes at left) and ArrowRight walks back to Activity.
    await user.keyboard("{ArrowLeft}");
    await waitFor(() => expect(browserTab).toHaveFocus());
    await user.keyboard("{ArrowLeft}");
    await waitFor(() => expect(diffTab).toHaveFocus());
    expect(tabList.scrollLeft).toBe(0);

    await user.keyboard("{ArrowRight}");
    await waitFor(() => expect(browserTab).toHaveFocus());
    await user.keyboard("{ArrowRight}");
    await waitFor(() => expect(activityTab).toHaveFocus());
    expect(tabList.scrollLeft).toBe(80);

    // 4. Tab from before the strip into active Changes tab reveals it from the left.
    await user.keyboard("{Home}");
    await waitFor(() => expect(diffTab).toHaveFocus());
    beforeBtn.focus();
    tabList.scrollLeft = 80;
    await user.tab();
    expect(diffTab).toHaveFocus();
    expect(tabList.scrollLeft).toBe(0);

    // 5. Selecting offscreen Activity from Open a tab launcher menu reveals and focuses it.
    await user.click(plusBtn);
    await user.click(within(await screen.findByRole("menu", { name: "Open a tab" })).getByRole("menuitem", { name: "Activity" }));
    await waitFor(() => expect(activityTab).toHaveFocus());
    expect(tabList.scrollLeft).toBe(80);
    expect(scrollIntoView).not.toHaveBeenCalled();
  });

  it("handles tight-slack, oversized focusTarget under zoom, fallback, and already-visible tabs in revealPanelTab", () => {
    const listEl = document.createElement("div");
    const tabItem = document.createElement("div");
    const focusBtn = document.createElement("button");
    tabItem.appendChild(focusBtn);
    listEl.appendChild(tabItem);
    const scrollIntoView = vi.spyOn(HTMLElement.prototype, "scrollIntoView").mockImplementation(() => undefined);

    // Tight slack (clientWidth - offsetWidth = 2 < 8): clamps pad to 1 so neither edge clips.
    setMetrics(listEl, { clientWidth: 98, scrollWidth: 300, scrollLeft: 100 }, true);
    setMetrics(tabItem, { offsetLeft: 100, offsetWidth: 96 });
    revealPanelTab(listEl, tabItem, focusBtn);
    expect(listEl.scrollLeft).toBe(99);
    expect(scrollIntoView).not.toHaveBeenCalled();

    // Already visible with full pad: no scrollLeft mutation and no scrollIntoView call.
    setMetrics(listEl, { clientWidth: 240, scrollWidth: 320, scrollLeft: 20 }, true);
    setMetrics(tabItem, { offsetLeft: 40, offsetWidth: 96 });
    const scrollSetter = vi.spyOn(listEl, "scrollLeft", "set");
    revealPanelTab(listEl, tabItem, focusBtn);
    expect(scrollSetter).not.toHaveBeenCalled();
    expect(scrollIntoView).not.toHaveBeenCalled();
    scrollSetter.mockRestore();

    // Oversized tab with measurable focusTarget under zoom 1.25: single scrollLeft adjustment, no scrollIntoView.
    root.style.setProperty("zoom", "1.25");
    setMetrics(listEl, { clientWidth: 120, scrollWidth: 260, scrollLeft: 0 }, true);
    setMetrics(tabItem, { offsetLeft: 2, offsetWidth: 160 });
    vi.spyOn(listEl, "getBoundingClientRect").mockReturnValue(new DOMRect(12.5, 55, 150, 55));
    vi.spyOn(focusBtn, "getBoundingClientRect").mockReturnValue(new DOMRect(112.5, 55, 55, 55));
    revealPanelTab(listEl, tabItem, focusBtn);
    expect(listEl.scrollLeft).toBe(8);
    expect(scrollIntoView).not.toHaveBeenCalled();

    // Oversized tab fallback when focusTarget rects cannot be measured: calls scrollIntoView on focusBtn.
    vi.spyOn(focusBtn, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 0, 0, 0));
    revealPanelTab(listEl, tabItem, focusBtn);
    expect(scrollIntoView).toHaveBeenCalledExactlyOnceWith({ block: "nearest", inline: "nearest" });
    expect(scrollIntoView.mock.instances[0]).toBe(focusBtn);
  });
});
