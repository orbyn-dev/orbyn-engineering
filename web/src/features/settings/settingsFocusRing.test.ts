import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

/**
 * jsdom has no layout and Vitest does not load stylesheets, so the rules the on-screen check needs are read here; the
 * browser case that measures them is web/e2e/settings-anchor.spec.ts. The ring and halo are CSS only, so a rule that loses
 * the cascade or a scroller without room for the ring is invisible to every component test.
 */
const read = (path: string) => readFileSync(join(process.cwd(), "src", path), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
const settings = [
  "features/settings/styles/design-layout.css",
  "features/settings/styles/design-controls.css",
  "features/settings/styles/design-sections.css",
  "features/settings/styles/design-pages.css",
].map(read).join("\n");
const pages = [
  "features/settings/styles/settings-page.css",
  "features/settings/styles/settings-extras.css",
].map(read).join("\n");

/** The declaration body of the first rule whose selector list names `selector` exactly. */
const rule = (css: string, selector: string) => {
  for (const [, selectors = "", body = ""] of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (selectors.split(",").some((part) => part.trim() === selector)) return body;
  }
  return "";
};

/** The body of the first `@media (max-width: <width>px)` block, with nested braces matched. */
function media(css: string, width: number): string {
  const open = new RegExp(`@media\\s*\\(max-width:\\s*${width}px\\)\\s*\\{`).exec(css);
  if (!open) return "";
  const start = open.index + open[0].length;
  let depth = 1;
  for (let index = start; index < css.length; index += 1) {
    if (css[index] === "{") depth += 1;
    if (css[index] === "}") depth -= 1;
    if (depth === 0) return css.slice(start, index);
  }
  return "";
}

/** A property's px value from a declaration body. */
function px(body: string, property: string): number {
  const match = new RegExp(`(?:^|;)\\s*${property}:\\s*(?:(-?\\d+(?:\\.\\d+)?)px|(0)(?=\\s*(?:;|$)))`).exec(body);
  const found = match?.[1] ?? match?.[2];
  if (found === undefined) throw new Error(`the rule has no ${property} in px`);
  return Number(found);
}

/** The horizontal padding (left/right) from a CSS `padding` shorthand declaration in px. */
function horizontalPadding(body: string): number {
  const match = /(?:^|;)\s*padding:\s*([^;]+)/.exec(body)?.[1]?.trim();
  if (!match) throw new Error("the rule has no padding");
  const parts = match.split(/\s+/).map((part) => {
    const pxMatch = /^(-?\d+(?:\.\d+)?)px$/.exec(part);
    if (!pxMatch) throw new Error(`unexpected padding token: ${part}`);
    return Number(pxMatch[1]);
  });
  if (parts.length === 1) return parts[0]!;
  if (parts.length === 2 || parts.length === 3) return parts[1]!;
  throw new Error(`unexpected padding shorthand length: ${match}`);
}

describe("the row an address names (pb-k55-row-anchor)", () => {
  it("draws the designed ring in the pointer blue, inset, with the halo as a half-second animation", () => {
    const anchored = rule(settings, '.settings-page [data-anchored="true"]');
    expect(anchored).toMatch(/box-shadow:\s*inset 0 0 0 2px var\(--color-blueSolid\)/);
    expect(anchored).toMatch(/background:\s*var\(--color-selected\)/);
    expect(anchored).toMatch(/animation:\s*set-anchor-halo var\(--m-hover\) var\(--m-out\)/);
    expect(settings).toMatch(
      /@keyframes set-anchor-halo\s*\{\s*from\s*\{\s*box-shadow:\s*inset 0 0 0 2px var\(--color-blueSolid\),\s*0 0 0 3px color-mix\(in srgb, var\(--color-blueSolid\) 30%, transparent\);\s*\}\s*to\s*\{\s*box-shadow:\s*inset 0 0 0 2px var\(--color-blueSolid\),\s*0 0 0 3px transparent;\s*\}\s*\}/,
    );
  });

  it("fits the 2 px inset ring and transient halo inside the narrow 375 px gutter without clipping", () => {
    const body = rule(pages, '.settings-page[data-narrow="true"] .settings-body');
    const bodyPadX = horizontalPadding(body);
    const anchored = rule(settings, '.settings-page [data-anchored="true"]');
    const marginInline = px(anchored, "margin-inline");
    expect(marginInline).toBeLessThan(0);
    const keyframe = /@keyframes set-anchor-halo\s*\{([\s\S]*?)\n\}/.exec(settings)?.[1] ?? "";
    const spreads = [...keyframe.matchAll(/,\s*0 0 0 (\d+(?:\.\d+)?)px/g)].map((m) => Number(m[1]));
    expect(spreads).toEqual([3, 3]);
    // At <= 640 px (including 375 px), `.settings-body` keeps 16 px padding and `[data-anchored="true"]` pulls out 12 px,
    // leaving 4 px of gutter inside `.settings-scroll` so the 3 px halo never clips 1 px L/R while the 2 px ring stays inset.
    const gutter = bodyPadX + marginInline;
    expect(gutter).toBeGreaterThanOrEqual(Math.max(...spreads));
    expect(anchored).toMatch(/box-shadow:\s*inset 0 0 0 2px/);
  });

  it("suppresses the native [tabindex] focus ring that ties the anchored row's specificity", () => {
    // The anchored row declares outline: none, and base.css draws a 2px ring for [tabindex]:focus-visible with the same
    // specificity; that ring comes later in the cascade, so it applied anyway. The :focus-visible rule wins the tie and
    // keeps the designed inset ring as the only indicator.
    expect(rule(settings, '.settings-page [data-anchored="true"]')).toMatch(/outline:\s*none/);
    expect(rule(settings, '.settings-page [data-anchored="true"]:focus-visible')).toMatch(/outline:\s*none/);
  });

  it("draws a real focus outline in forced colors, where the inset shadow is dropped", () => {
    const forced = /@media\s*\(forced-colors:\s*active\)\s*\{([^}]*)\}/.exec(settings)?.[1] ?? "";
    expect(forced).toMatch(/\.settings-page \[data-anchored="true"\]:focus-visible \{\s*outline: 2px solid CanvasText;\s*outline-offset: -2px;/);
  });

  it("leaves the halo out with reduced motion and keeps the ring", () => {
    const reduced = /@media\s*\(prefers-reduced-motion:\s*reduce\)\s*\{([^}]*)\}/.exec(settings)?.[1] ?? "";
    expect(reduced).toMatch(/\.settings-page \[data-anchored="true"\] \{\s*animation: none;/);
  });

  it("UX-718: keeps zero net inline/block offset when [data-anchored='true'] toggles inside Model defaults and Harness cards", () => {
    const anchored = rule(settings, '.settings-page [data-anchored="true"]');
    expect(px(anchored, "margin-inline") + px(anchored, "padding-inline")).toBe(0);
    expect(anchored).not.toMatch(/(?:margin-block|padding-block|margin-top|margin-bottom|padding-top|padding-bottom)\s*:/);

    const providerAreas = read("features/settings/providers/workspace/providerAreas.css");
    const defaultsAnchored = rule(providerAreas, '.pw-defaults-card .setting-line[data-anchored="true"]');
    expect(defaultsAnchored).not.toBe("");
    expect(px(defaultsAnchored, "margin-inline")).toBe(-12);
    expect(px(defaultsAnchored, "padding-inline")).toBe(12);
    expect(px(defaultsAnchored, "margin-inline") + px(defaultsAnchored, "padding-inline")).toBe(0);
    expect(defaultsAnchored).not.toMatch(/(?:margin-block|padding-block|margin-top|margin-bottom|padding-top|padding-bottom)\s*:/);
    expect(providerAreas).not.toMatch(/\[data-anchored="true"\][^{]*\{[^}]*(?:padding-block|margin-block)/);

    const harnessCss = read("features/settings/harness/orbynHarness.css");
    const harnessAnchored = rule(harnessCss, '.settings-page .oh-card[data-anchored="true"]');
    expect(px(harnessAnchored, "margin-inline")).toBe(0);
    expect(px(harnessAnchored, "padding-inline")).toBe(18);
    const harnessNarrow = media(harnessCss, 640);
    const harnessNarrowAnchored = rule(harnessNarrow, '.settings-page .oh-card[data-anchored="true"]');
    expect(px(harnessNarrowAnchored, "padding-inline")).toBe(14);
  });
});

describe("the narrow settings horizontal category strip (UX-060, UX-680, UX-695)", () => {
  it("drives the single-column grid and sidebar hiding from [data-narrow=\"true\"] without viewport @media split-brain", () => {
    const extras = read("features/settings/styles/settings-extras.css");
    expect(pages).not.toMatch(/@media\s*\(max-width:\s*767px\)/);
    expect(pages).not.toMatch(/@media\s*\(min-width:\s*768px\)\s*\{/);
    expect(rule(pages, '.settings-page[data-narrow="true"]')).toMatch(/grid-template-columns:\s*minmax\(0,\s*1fr\)/);
    expect(rule(pages, '.settings-page[data-narrow="true"] > .settings-side')).toMatch(/display:\s*none/);
    expect(rule(pages, '.settings-page[data-narrow="true"] > .sidebar-rail-wrap')).toMatch(/display:\s*none/);
    expect(rule(pages, ".settings-nav-strip")).toMatch(/overflow-x:\s*auto/);
    expect(rule(pages, ".settings-nav-strip")).toMatch(/scrollbar-width:\s*none/);
    expect(rule(pages, ".settings-nav-strip a")).toMatch(/min-height:\s*44px/);
    expect(rule(pages, ".settings-nav-strip a:focus-visible")).toMatch(/outline-offset:\s*-2px/);
    expect(extras).not.toMatch(/#[0-9a-fA-F]{3,8}\b/);
  });
});
