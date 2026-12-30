import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import { applyTheme, useUi } from "../../product/state/ui";

const read = (path: string) =>
  readFileSync(join(process.cwd(), "src", path), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

function rule(css: string, selector: string): string {
  const parts: string[] = [];
  for (const [, selectors = "", body = ""] of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    const normalized = selectors.replace(/\s+/g, " ").trim();
    const list = normalized.split(",").map((part) => part.trim());
    if (normalized === selector || list.includes(selector)) parts.push(body);
  }
  return parts.join(" ");
}

function unscaledViewportHeights(css: string): string[] {
  return [...css.matchAll(/(?:^|[;{])\s*(?:min-|max-)?height:\s*([^;{}]+);/gm)]
    .map((match) => (match[1] ?? "").trim())
    .filter((value) => /\b\d*\.?\d+d?vh\b/.test(value) && !value.includes("var(--ui-scale"));
}

describe("Shell and sidebar zoom-aware viewport height (UX-677, UX-654)", () => {
  it("sizes .shell, .standalone, .preview-window, and .sidebar-nav relative to --ui-scale", () => {
    const shellCss = read("styles/shell.css");
    const chromeCss = read("app/shell/styles/shell-chrome.css");
    const sidebarRedesignCss = read("features/workspace/sidebar/sidebarRedesign.css");
    const browserCss = read("styles/browser.css");

    const shellRule = rule(shellCss, ".shell");
    expect(shellRule).toContain("height: calc(100dvh / var(--ui-scale, 1));");
    expect(shellRule).toMatch(/grid-template-rows:\s*minmax\(0,\s*1fr\);/);

    const standaloneRule = rule(chromeCss, ".standalone");
    expect(standaloneRule).toContain("height: calc(100dvh / var(--ui-scale, 1));");

    const sidebarNavRule = rule(sidebarRedesignCss, ".sidebar-nav");
    expect(sidebarNavRule).toContain("max-height: calc(39dvh / var(--ui-scale, 1));");
    expect(sidebarNavRule).toMatch(/overflow-y:\s*auto;/);

    const previewWindowRule = rule(browserCss, ".preview-window");
    expect(previewWindowRule).toContain("height: calc(100dvh / var(--ui-scale, 1));");

    expect(unscaledViewportHeights(shellCss)).toEqual([]);
    expect(unscaledViewportHeights(chromeCss)).toEqual([]);
    expect(unscaledViewportHeights(sidebarRedesignCss)).toEqual([]);
    expect(unscaledViewportHeights(browserCss)).toEqual([]);
  });

  it("preserves root overflow clamping, inner pane scrolling, and drawer height constraints", () => {
    const baseCss = read("styles/base.css");
    const shellCss = read("styles/shell.css");
    const chromeCss = read("app/shell/styles/shell-chrome.css");
    const sidebarLayoutCss = read("features/workspace/sidebar/styles/sidebar-layout.css");
    const sidebarGroupsCss = read("features/workspace/sidebar/styles/sidebar-groups.css");

    expect(rule(baseCss, "html, body, #root")).toMatch(/height:\s*100%;/);
    expect(rule(baseCss, "body")).toMatch(/overflow:\s*hidden;/);

    expect(rule(shellCss, ".main")).toMatch(/min-height:\s*0;[\s\S]*overflow:\s*auto;/);
    expect(rule(sidebarLayoutCss, ".sidebar")).toMatch(/min-height:\s*0;/);
    expect(rule(sidebarLayoutCss, ".sidebar-scroll")).toMatch(/flex:\s*1;[\s\S]*min-height:\s*0;[\s\S]*overflow-y:\s*auto;/);
    expect(rule(sidebarGroupsCss, ".sidebar-foot")).toMatch(/flex:\s*none;[\s\S]*margin-top:\s*auto;/);

    const drawerSidebarRule = rule(sidebarLayoutCss, '.shell:is([data-layout="small"], [data-nav-mode="drawer"]) .sidebar');
    expect(drawerSidebarRule).toMatch(/position:\s*absolute;/);
    expect(drawerSidebarRule).toMatch(/top:\s*0;/);
    expect(drawerSidebarRule).toMatch(/bottom:\s*0;/);

    const phoneCss = /@media \(max-width: 599px\)\s*\{([\s\S]*?)\n\}/.exec(chromeCss)?.[1] ?? "";
    expect(phoneCss).toMatch(/\.sidebar\s*\{[^}]*height:\s*100%;[^}]*min-height:\s*0;/s);
  });
});

describe("applyTheme --ui-scale integration for shell viewport sizing", () => {
  const root = document.documentElement;
  let initialTypography = useUi.getState().typography;

  beforeEach(() => {
    initialTypography = useUi.getState().typography;
    root.removeAttribute("style");
  });

  afterEach(() => {
    useUi.setState({ typography: initialTypography });
    root.removeAttribute("style");
    for (const key of Object.keys(root.dataset)) delete root.dataset[key];
  });

  it.each([
    { uiSize: 14, zoom: "0.875", scale: 0.875 },
    { uiSize: 16, zoom: "", scale: 1 },
    { uiSize: 18, zoom: "1.125", scale: 1.125 },
    { uiSize: 20, zoom: "1.25", scale: 1.25 },
  ])("keeps scaled shell height matched to the viewport at uiSize=$uiSize", ({ uiSize, zoom, scale }) => {
    const base = useUi.getState().typography;
    useUi.setState({ typography: { ...base, uiSize } });
    applyTheme("light");

    expect(root.style.getPropertyValue("zoom")).toBe(zoom);
    expect(root.style.getPropertyValue("--ui-scale")).toBe(String(scale));

    const appliedScale = Number(root.style.getPropertyValue("--ui-scale"));
    const appliedZoom = Number(root.style.getPropertyValue("zoom") || "1");
    for (const viewportHeight of [760, 844]) {
      const localShellHeight = viewportHeight / appliedScale;
      const renderedShellHeight = localShellHeight * appliedZoom;
      expect(renderedShellHeight).toBeCloseTo(viewportHeight, 6);
      const renderedSidebarNavCap = ((viewportHeight * 0.39) / appliedScale) * appliedZoom;
      expect(renderedSidebarNavCap).toBeCloseTo(viewportHeight * 0.39, 6);
    }
  });

  it("updates --ui-scale and zoom cleanly across Settings UI size transitions", () => {
    const base = useUi.getState().typography;
    for (const uiSize of [16, 18, 20, 14, 16]) {
      useUi.setState({ typography: { ...base, uiSize } });
      applyTheme("dark");
      const expectedScale = uiSize / 16;
      expect(root.style.getPropertyValue("--ui-scale")).toBe(String(expectedScale));
      expect(root.style.getPropertyValue("zoom")).toBe(uiSize === 16 ? "" : String(expectedScale));
    }
  });
});
