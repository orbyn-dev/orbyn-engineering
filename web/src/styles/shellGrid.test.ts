import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const stripped = (text: string) => text.replace(/\/\*[\s\S]*?\*\//g, "");
const walk = (dir: string): string[] =>
  readdirSync(dir, { withFileTypes: true }).flatMap((entry) => (entry.isDirectory() ? walk(join(dir, entry.name)) : [join(dir, entry.name)]));
const rules = walk(join(process.cwd(), "src"))
  .filter((file) => file.endsWith(".css"))
  .flatMap((file) => [...stripped(readFileSync(file, "utf8")).matchAll(/([^{}]+)\{([^}]*)\}/g)].map((match) => ({ file, selector: (match[1] ?? "").trim().replace(/\s+/g, " "), body: match[2] ?? "" })));

// A selector's specificity, as the cascade compares it: ids, then classes and attributes and
// pseudo-classes, then elements and pseudo-elements.
const specificity = (selector: string) => ({
  ids: (selector.match(/#[\w-]+/g) ?? []).length,
  classes: (selector.match(/\.[\w-]+|\[[^\]]+\]|:(?!:)[\w-]+/g) ?? []).length,
  elements: (selector.match(/::[\w-]+/g) ?? []).length,
});
const outranks = (one: ReturnType<typeof specificity>, other: ReturnType<typeof specificity>) => {
  if (one.ids !== other.ids) return one.ids > other.ids;
  if (one.classes !== other.classes) return one.classes > other.classes;
  return one.elements > other.elements;
};

describe("where the main area sits in the shell grid", () => {
  it("never puts .main in a second row except on the phone, where the title bar has a row of its own", () => {
    const second = rules.filter(({ selector, body }) => /(^|[ >])\.main$/.test(selector) && /grid-area:\s*2 \/ 1/.test(body));
    // The unified bar floats over the page in every other layout, so the grid has one row: a .main in row 2 sinks
    // below an empty row and the page renders blank (the reading layout did).
    for (const rule of second) expect(rule.selector, `${rule.file}: ${rule.selector}`).toMatch(/data-layout="phone"/);
  });

  it("places the reading layout's folded-sidebar main area in the first row", () => {
    const reading = rules.find(({ selector }) => selector.startsWith(':root[data-workspace="reading"] .shell:not([data-reading-nav="open"])') && selector.endsWith("> .main"));
    expect(reading?.body).toMatch(/grid-area:\s*1 \/ 1/);
  });

  it("slides the reading sidebar over .main via transform and contain without resizing grid columns", () => {
    const layouts = stripped(readFileSync(join(process.cwd(), "src/styles/layouts.css"), "utf8"));
    const grid = rules.find(({ selector }) => selector === ':root[data-workspace="reading"] .shell:is([data-layout="medium"], [data-layout="wide"], [data-layout="xwide"])');
    expect(grid?.body).toMatch(/grid-template-columns:\s*minmax\(0,\s*1fr\);/);
    const openMain = rules.find(({ selector }) => selector.startsWith(':root[data-workspace="reading"] .shell[data-reading-nav="open"]') && selector.endsWith("> .main"));
    expect(openMain?.body).toMatch(/grid-area:\s*1 \/ 1/);
    expect(openMain?.body).toMatch(/margin-left:\s*var\(--sidebar-w\);/);
    const baseSidebar = rules.find(({ selector }) => selector === ':root[data-workspace="reading"] .shell:is([data-layout="medium"], [data-layout="wide"], [data-layout="xwide"]) > .sidebar');
    expect(baseSidebar?.body).toMatch(/contain:\s*layout style paint;/);
    expect(baseSidebar?.body).toMatch(/will-change:\s*transform;/);
    const closedSidebar = rules.find(({ selector }) => selector.startsWith(':root[data-workspace="reading"] .shell:not([data-reading-nav="open"])') && selector.endsWith("> .sidebar"));
    expect(closedSidebar?.body).toMatch(/transform:\s*translate3d\(-100%,\s*0,\s*0\);/);
    expect(closedSidebar?.body).not.toMatch(/display:\s*none;/);
    const openSidebar = rules.find(({ selector }) => selector.startsWith(':root[data-workspace="reading"] .shell[data-reading-nav="open"]') && selector.endsWith("> .sidebar"));
    expect(openSidebar?.body).toMatch(/transform:\s*translate3d\(0,\s*0,\s*0\);/);
    expect(openSidebar?.body).toMatch(/box-shadow:\s*none;/);
    expect(layouts).toMatch(/:root\[data-workspace="reading"\] \.shell\[data-reading-nav="open"\]:is\(\[data-layout="medium"\], \[data-layout="wide"\], \[data-layout="xwide"\]\):has\(> \.titlebar\[data-nav="hidden"\]\[data-bar="float"\]\) :is\(\.topbar, \.skills-heading\)\s*\{[^}]*padding-left:\s*28px;/);
    expect(layouts).toMatch(/@media \(prefers-reduced-motion: reduce\)\s*\{[\s\S]*:root\[data-workspace="reading"\] \.shell:is\(\[data-layout="medium"\], \[data-layout="wide"\], \[data-layout="xwide"\]\) > \.sidebar\s*\{[^}]*transition:\s*none;/);
  });
});

describe("what sits under the floating title bar", () => {
  it("starts the settings search 12px below the 44px bar", () => {
    const side = rules.find(({ selector }) => selector === ".settings-side");
    expect(side?.body).toMatch(/padding:\s*calc\(var\(--titlebar-h\) \+ 12px\) 10px 12px/);
    expect(readFileSync(join(process.cwd(), "src/styles/tokens.css"), "utf8")).toContain("--titlebar-h: 44px;");
  });
});

describe("the Windows bar", () => {
  it("is a 44px row of its own on wide windows, with the page and the sidebar below it", () => {
    const css = readFileSync(join(process.cwd(), "src/styles/windowFrame.css"), "utf8");
    expect(css).toMatch(/:root\[data-window-frame="windows"\]\s*\{[^}]*--titlebar-h:\s*var\(--topbar-h\);[^}]*--topbar-h:\s*56px;/);
    expect(css).toMatch(/\.shell\[data-nav\]:is\(\[data-layout="wide"\], \[data-layout="xwide"\]\)\s*\{[^}]*--titlebar-h:\s*44px;[^}]*padding-top:\s*var\(--titlebar-h\);/);
    // The page starts below the bar, so it makes no room for it a second time.
    expect(css).toMatch(/> \.main\s*\{[^}]*--titlebar-h:\s*0px;[^}]*--bar-end-w:\s*0px;[^}]*--bar-lead:\s*0px;/);
    expect(css).toMatch(/\.window-control:focus-visible[^}]*outline-offset:\s*-2px/);
  });

  it("draws the Maximize states the shell reports while its hit-test window holds the pointer", () => {
    // Windows offers the snap layouts only to the window that answers the hit test, and the shell's
    // window over the button holds the pointer, so the page never sees :hover or :active there. The
    // shell reports the state on the root element (desktop/src-tauri/src/snap_overlay.rs) and these
    // rules draw the design's two states unchanged.
    const body = (selector: string) => rules.find((rule) => rule.selector === selector)?.body;
    const hover = body(".window-control:hover");
    const press = body(".window-control:active");
    expect(hover).toBeTruthy();
    expect(press).toBeTruthy();
    expect(body('[data-window-control="hover"] .window-control-maximize')).toBe(hover);
    expect(body('[data-window-control="press"] .window-control-maximize')).toBe(press);
  });

  it("keeps the forced-colors Maximize states legible on an inactive window", () => {
    // `.window-controls[data-inactive] .window-control` sets the muted foreground at (0,3,0), which
    // outranks the (0,2,0) shell-state rules: in forced colors the button came out ButtonText on
    // Highlight, and ButtonText on ButtonText while pressed. The state's own system pair has to be
    // restated with the inactive scope, as the close button's already is.
    const css = readFileSync(join(process.cwd(), "src/styles/windowFrame.css"), "utf8");
    const forced = css.slice(css.indexOf("@media (forced-colors: active)"));
    const forcedBody = (selector: string) =>
      new RegExp(`${selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}\\s*\\{([^}]*)\\}`).exec(forced)?.[1] ?? "";
    const inactive = specificity(".window-controls[data-inactive] .window-control");
    for (const [state, color] of [
      ["hover", "HighlightText"],
      ["press", "ButtonFace"],
    ] as const) {
      const stateRule = `[data-window-control="${state}"] .window-control-maximize`;
      // The plain state rule loses the foreground to the inactive one, which is the bug.
      expect(outranks(specificity(stateRule), inactive)).toBe(false);
      expect(forcedBody(stateRule)).toContain(`color: ${color};`);
      const scoped = `[data-window-control="${state}"] .window-controls[data-inactive] .window-control-maximize`;
      expect(outranks(specificity(scoped), inactive)).toBe(true);
      expect(forcedBody(scoped)).toContain(`color: ${color};`);
    }
  });
});

describe("the pull request list's optional columns", () => {
  it("empties a hidden column's track so the grid keeps no gap for it", () => {
    const table = rules.filter(({ selector }) => selector === ".pulls-table[data-no-reviewers]" || selector === ".pulls-table[data-no-review]");
    expect(table.map(({ body }) => body.trim().replace(/\s+/g, " "))).toEqual(["--c-rev: ; --c-rev-n: ;", "--c-yours: ; --c-yours-n: ;"]);
    const templates = rules.flatMap(({ body }) => [...body.matchAll(/--pulls-cols:\s*([^;]+);/g)].map((match) => match[1] ?? ""));
    // Every table template that has the two tracks takes them from the variables, wherever the breakpoint.
    for (const template of templates.filter((one) => /132px|28px/.test(one))) expect(template, template).toMatch(/var\(--c-yours\)/);
    // The icon steps take the narrow tracks, emptied the same way.
    for (const template of templates.filter((one) => /36px/.test(one))) expect(template, template).toMatch(/var\(--c-yours-n\)/);
  });
});

describe("the right panel overlay, bounds, and reading drawer", () => {
  it("aligns the overlay panel top with --topbar-h and styles .context-scrim with @starting-style", () => {
    const tokens = readFileSync(join(process.cwd(), "src/styles/tokens.css"), "utf8");
    const panels = stripped(readFileSync(join(process.cwd(), "src/styles/thread-panels.css"), "utf8"));
    expect(tokens).toContain("--panel-overlay-top: var(--topbar-h);");
    expect(panels).toMatch(/\.context-scrim\s*\{[^}]*position:\s*absolute;[^}]*inset:\s*var\(--panel-overlay-top\)\s+0\s+0\s+0;[^}]*background:\s*var\(--color-backdrop\);/);
    expect(panels).toMatch(/@starting-style\s*\{\s*\.context-scrim\s*\{\s*opacity:\s*0;/);
  });

  it("pads phone sheets for safe areas and clamps overlay and docked widths", () => {
    const panels = stripped(readFileSync(join(process.cwd(), "src/styles/thread-panels.css"), "utf8"));
    expect(panels).toMatch(/\.context\[data-mode="sheet"\]\s*\{[^}]*padding-bottom:\s*env\(safe-area-inset-bottom,\s*0px\)/);
    expect(panels).toMatch(/\.context\[data-mode="overlay"\]:not\(\[data-maximized\]\)\s*\{[^}]*min-width:\s*min\(var\(--panel-min-w\),\s*60vw,\s*100%\);[^}]*max-width:\s*min\(60vw,\s*100%\);/);
    expect(panels).toMatch(/\.context\[data-mode="docked"\]:not\(\[data-maximized\]\)\s*\{[^}]*max-width:\s*min\(60vw,\s*calc\(100%\s*-\s*360px\)\);/);
  });

  it("keeps the reading-mode drawer at --drawer-w (380px) and below the title bar, and clips overlay corners", () => {
    const tokens = readFileSync(join(process.cwd(), "src/styles/tokens.css"), "utf8");
    const layouts = stripped(readFileSync(join(process.cwd(), "src/styles/layouts.css"), "utf8"));
    const panels = stripped(readFileSync(join(process.cwd(), "src/styles/thread-panels.css"), "utf8"));
    expect(tokens).toContain("--drawer-w: 380px;");
    const drawer = layouts.match(/:root\[data-workspace="reading"\] \.shell:is\(\[data-layout="wide"\], \[data-layout="xwide"\]\) \.context:not\(\[data-maximized\]\)\s*\{([^}]*)\}/)?.[1] ?? "";
    expect(drawer).toMatch(/top:\s*calc\(var\(--titlebar-h\)\s*\+\s*8px\);/);
    expect(drawer).toMatch(/width:\s*var\(--drawer-w\)\s*!important;/);
    expect(panels).toMatch(/border-top-left-radius:\s*var\(--radius-lg\);[^}]*overflow:\s*clip;/);
  });

  it("aligns the panel strip at 44px, adds the end divider, and scopes titlebar clearances", () => {
    const stripCss = stripped(readFileSync(join(process.cwd(), "src/styles/panelStrip.css"), "utf8"));
    const panels = stripped(readFileSync(join(process.cwd(), "src/styles/thread-panels.css"), "utf8"));
    const strip = stripCss.match(/\.ctx-strip\s*\{([^}]*)\}/)?.[1] ?? "";
    expect(strip).toMatch(/align-items:\s*center;/);
    expect(strip).toMatch(/padding:\s*0 8px;/);
    expect(strip).toMatch(/overflow:\s*clip;/);

    const tabs = stripCss.match(/\.ctx-tabs\s*\{([^}]*)\}/)?.[1] ?? "";
    expect(tabs).toMatch(/align-self:\s*flex-end;/);
    expect(tabs).toMatch(/height:\s*100%;/);
    expect(tabs).toMatch(/padding-top:\s*6px;/);

    const tab = stripCss.match(/\.ctx-tab\s*\{([^}]*)\}/)?.[1] ?? "";
    expect(tab).toMatch(/height:\s*clamp\(26px,\s*calc\(var\(--topbar-h\)\s*-\s*8px\),\s*36px\);/);
    const selectedTab = stripCss.match(/\.ctx-tab\[data-selected\]\s*\{([^}]*)\}/)?.[1] ?? "";
    expect(selectedTab).toMatch(/height:\s*clamp\(27px,\s*calc\(var\(--topbar-h\)\s*-\s*7px\),\s*37px\);/);

    const controls = stripCss.match(/\.ctx-add,\s*\.ctx-more,\s*\.ctx-end \.icon-btn\s*\{([^}]*)\}/)?.[1] ?? "";
    expect(controls).toMatch(/flex-shrink:\s*0;/);
    expect(controls).not.toMatch(/margin-bottom/);

    expect(stripCss).toMatch(/\.ctx-strip:has\(\.ctx-tabs > \*,\s*\.ctx-more,\s*\.ctx-add\) > \.ctx-end:not\(:empty\)::before\s*\{[^}]*width:\s*1px;[^}]*height:\s*14px;/);
    expect(stripCss).toMatch(/:is\(:root:not\(\[data-workspace="reading"\]\)\s*\.shell:has\(> \.titlebar\[data-bar="float"\] \.titlebar-end:not\(:empty\)\)\s*\.context\[data-mode="docked"\],\s*\.shell:has\(> \.titlebar\[data-bar="float"\] \.titlebar-end:not\(:empty\)\)\s*\.context\[data-maximized\]\):not\(:has\(> \.drawer-head\)\) > \.ctx-strip/);
    expect(stripCss).toMatch(/\.shell:has\(> \.titlebar\[data-nav="hidden"\]\[data-bar="float"\]\)\s*\.context\[data-maximized\]:not\(:has\(> \.drawer-head\)\) > \.ctx-strip\s*\{[^}]*padding-left:\s*max\(8px,\s*var\(--bar-lead,\s*0px\)\);/);
    expect(panels).toMatch(/\.drawer-head \.end \.icon-btn\s*\{[^}]*position:\s*relative;/);
    expect(panels).toMatch(/\.drawer-head \.end \.icon-btn::after\s*\{[^}]*width:\s*var\(--button-h-sm\);[^}]*height:\s*var\(--button-h-sm\);/);
  });
});
