import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

/**
 * Target size (WCAG 2.2 AA 2.5.8): the crew screens' inline links and buttons are at least 24 x 24 px, so a click lands
 * without changing the type size or taking the control out of its line. jsdom applies no stylesheet, so the shared design
 * rule is read from its source, the way the Settings target-size test reads its own.
 */
const WCAG_MINIMUM_PX = 24;

const design = readFileSync(join(process.cwd(), "src", "features", "crew", "shared", "design.css"), "utf8");

/** The declaration bodies of every rule whose selector list names `selector` exactly, comments removed. */
function bodies(css: string, selector: string): string[] {
  return Array.from(css.replace(/\/\*[\s\S]*?\*\//g, "").matchAll(/([^{}]+)\{([^{}]*)\}/g))
    .filter(([, group = ""]) => group.split(",").some((part) => part.trim() === selector))
    .map(([, , body = ""]) => body);
}

/** The design classes the crew screens use for a link drawn as text: the headers' links and the escape pages' names. */
const INLINE_LINK_CLASSES = [".cx-t10r", ".cx-linkname"] as const;

describe("the crew inline links' target size", () => {
  for (const selector of INLINE_LINK_CLASSES) {
    it(`gives ${selector} a 24 px box and keeps it inline`, () => {
      const rules = bodies(design, selector);
      expect(rules.length).toBeGreaterThan(0);
      const body = rules.join(";");
      // Inline, so the link stays in the heading or the sentence it belongs to, with its label centred in the taller box.
      expect(body).toMatch(/(?:^|;)\s*display:\s*inline-flex/);
      expect(body).toMatch(/(?:^|;)\s*align-items:\s*center/);
      const minHeight = /(?:^|;)\s*min-height:\s*(\d+(?:\.\d+)?)px/.exec(body)?.[1];
      expect(Number(minHeight), "min-height must clear the WCAG minimum").toBeGreaterThanOrEqual(WCAG_MINIMUM_PX);
      // The audit is about the hit area only: the design's type size stays as drawn.
      expect(body).not.toMatch(/(?:^|;)\s*font-size:/);
    });
  }
});

describe("narrow layout contracts for crew banners and stacked tables", () => {
  const dashboardCss = readFileSync(join(process.cwd(), "src", "features", "crew", "dashboard", "dashboard.css"), "utf8");

  it("UX-470: allows .cx-cwbn and its .cx-acts group to wrap cleanly without clipping at 320 px", () => {
    const bannerBody = bodies(design, ".cx-cwbn").join(";");
    expect(bannerBody).toMatch(/(?:^|;)\s*flex-wrap:\s*wrap/);
    expect(bannerBody).toMatch(/(?:^|;)\s*min-width:\s*0/);

    const actsBody = bodies(design, ".cx-cwbn .cx-acts").join(";");
    expect(actsBody).toMatch(/(?:^|;)\s*flex-wrap:\s*wrap/);

    expect(design).toMatch(/\.cx-cwbn\s*>\s*span:not\(\.cx-acts\)\s*\{[^}]*min-width:\s*0/);
    expect(design).toMatch(/@media\s*\(max-width:\s*480px\)\s*\{[^\n]*\.cx-cwbn\s+\.cx-acts\s*\{[^}]*margin-left:\s*0/);
  });

  it("UX-277: displays stacked .cx-aptb cell data-labels in dashboard and shared narrow rules", () => {
    expect(dashboardCss).toMatch(/\.cx-dash\s+\.cx-aptb\s*>\s*div\[data-label\]::before\s*\{[^}]*content:\s*attr\(data-label\)/);
    expect(design).toMatch(/\.cx-t14pg\s+\.cx-aptb\s*>\s*div\[data-label\]::before\s*\{[^}]*content:\s*attr\(data-label\)/);
    expect(design).toMatch(/\.cx-cwsheet\s+\.cx-aptb\s*>\s*div\[data-label\]::before\s*\{[^}]*content:\s*attr\(data-label\)/);
  });
});
