import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

/** jsdom has no container queries, so the stylesheet is read: each step must keep header, rows and tracks the same. */
const css = readFileSync(join(process.cwd(), "src/features/pulls/pulls.css"), "utf8");
const FULL = ["lead", "title", "checks", "reviewers", "yours", "comments", "age"];
const HIDES: Record<string, string> = { age: "h-age", comments: "h-comments", reviewers: "h-reviewers" };
const CELL: Record<string, string> = { comments: "pull-comments-cell", reviewers: "pull-reviewers-cell" };

describe("the narrow list", () => {
  const steps = [...css.matchAll(/@container pulls \(max-width: (\d+)px\) \{([\s\S]*?)\n\}\n/g)].map((one) => ({ width: Number(one[1]), body: one[2]! }));
  // The drawn steps are at list widths 820, 760, 710 and 590 px (queries at 819, 759, 709 and 589): the list reads
  // its own width, the window minus 56 px and, from 900 up, the docked sidebar's 224 px.
  it("has the four drawn steps", () => expect(steps.map((step) => step.width)).toEqual([819, 759, 709, 589]));

  it("draws the tracks in the width table: Checks 132, Reviewers 118, Your review 130, Comments and Updated 44", () => {
    expect(css).toMatch(/--c-rev: 118px;\s*--c-yours: 130px;/);
    expect(css).toMatch(/--pulls-cols: 24px minmax\(0, 1fr\) 132px var\(--c-rev\) var\(--c-yours\) 44px 44px;/);
  });

  it("drops Updated at 820, Comments at 760, and at 710 keeps the Checks icon 36 px with Reviewers 96 px", () => {
    const at = (width: number) => /--pulls-cols: ([^;]+);/.exec(steps.find((one) => one.width === width)!.body)![1];
    expect(at(819)).toBe("24px minmax(0, 1fr) 132px var(--c-rev) var(--c-yours) 44px");
    expect(at(759)).toBe("24px minmax(0, 1fr) 132px var(--c-rev) var(--c-yours)");
    expect(at(709)).toBe("24px minmax(0, 1fr) 36px var(--c-rev-n) var(--c-yours-n)");
    expect(at(589)).toBe("24px minmax(0, 1fr) 36px var(--c-yours-n)");
    expect(css).toMatch(/--c-rev-n: 96px;\s*--c-yours-n: 130px;/);
    expect(steps.find((one) => one.width === 819)!.body).toContain(".h-age");
    expect(steps.find((one) => one.width === 759)!.body).toContain(".h-comments");
    expect(steps.find((one) => one.width === 709)!.body).toContain(".h-checks-icon");
    expect(steps.find((one) => one.width === 589)!.body).toContain(".h-reviewers");
  });

  it("sends the last column step to the phone list under 600 px of window, where the boxes become cards", () => {
    const phone = css.slice(css.indexOf("@media (max-width: 599px)"));
    expect(phone).toMatch(/--pulls-cols: minmax\(0, 1fr\);/);
    expect(phone).toContain(".pull-phone-line");
    expect(phone).toContain(".pull-row-actions");
  });

  it("keeps one track per visible column at every step, and hides the header and the row cell together", () => {
    const hidden = new Set<string>();
    for (const step of steps) {
      for (const [column, cls] of Object.entries(HIDES)) {
        if (step.body.includes(`.${cls}`)) hidden.add(column);
      }
      for (const [column, cls] of Object.entries(CELL)) {
        // Whatever drops from the header drops from the rows in the same step, or already has.
        if (hidden.has(column)) expect(step.body.includes(`.${cls}`) || steps.some((one) => one.width >= step.width && one.body.includes(`.${cls}`))).toBe(true);
      }
      // The tracks are set on the grids (the header and the rows): a container query never styles its own container.
      expect(step.body).toMatch(/\.pulls-head,\s*\.pull-rows > li \{\s*--pulls-cols/);
      const tracks = /--pulls-cols: ([^;]+);/.exec(step.body)![1]!.trim().split(/\s+(?![^(]*\))/).length;
      expect(tracks).toBe(FULL.length - hidden.size);
    }
  });
});

/**
 * The narrow frames by window width. The list reads its own width: the window minus 56 px of side padding, and minus the
 * docked sidebar's 224 px from 900 px up. jsdom lays nothing out, so this reads the stylesheet's own steps, as above;
 * the pixels themselves are not measured.
 */
describe("the narrow list frames", () => {
  const steps = [...css.matchAll(/@container pulls \(max-width: (\d+)px\) \{([\s\S]*?)\n\}\n/g)].map((one) => ({ width: Number(one[1]), body: one[2]! }));
  const listWidth = (viewport: number) => viewport - 56 - (viewport >= 900 ? 224 : 0);
  /** The steps that apply at a window width, widest first: a container query applies at and below its width. */
  const applied = (viewport: number) => steps.filter((step) => listWidth(viewport) <= step.width).sort((a, b) => b.width - a.width);
  const tracks = (viewport: number) => /--pulls-cols: ([^;]+);/.exec(applied(viewport).at(-1)?.body ?? css)![1];
  /**
   * The `display` the applied steps give a class: only a rule whose own selector list names exactly that class counts,
   * and the narrowest step wins. `undefined` when no applied step sets one.
   */
  const display = (viewport: number, cls: string): string | undefined => {
    let value: string | undefined;
    for (const step of applied(viewport)) {
      for (const rule of step.body.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
        const named = rule[1]!.split(",").some((selector) => selector.trim() === `.${cls}`);
        const shown = /(?:^|;|\s)display:\s*([a-z-]+)/.exec(rule[2]!);
        if (named && shown) value = shown[1];
      }
    }
    return value;
  };

  it("pr-list-narrow-900: at 900 px the docked sidebar leaves the list 620 px, so Checks is an icon and Reviewers 96 px, with Your review 130 px", () => {
    expect(listWidth(900)).toBe(620);
    expect(tracks(900)).toBe("24px minmax(0, 1fr) 36px var(--c-rev-n) var(--c-yours-n)");
    expect(css).toMatch(/--c-rev-n: 96px;\s*--c-yours-n: 130px;/);
    expect(display(900, "h-checks-icon")).toBe("inline");
    expect(display(900, "h-checks-word")).toBe("none");
    expect(display(900, "h-reviewers")).not.toBe("none");
    expect(display(900, "pull-reviewers-cell")).not.toBe("none");
  });

  it("pr-list-narrow-800: at 800 px the sidebar is a drawer and the list 744 px, so Updated and Comments are gone and Checks keeps its 132 px word", () => {
    expect(listWidth(800)).toBe(744);
    expect(tracks(800)).toBe("24px minmax(0, 1fr) 132px var(--c-rev) var(--c-yours)");
    expect(display(800, "h-age")).toBe("none");
    expect(display(800, "h-comments")).toBe("none");
    expect(display(800, "pull-comments-cell")).toBe("none");
    expect(display(800, "h-checks-icon")).toBeUndefined();
    expect(display(800, "h-checks-word")).toBeUndefined();
    expect(display(800, "h-reviewers")).not.toBe("none");
    expect(css).toMatch(/--c-rev: 118px;\s*--c-yours: 130px;/);
  });

  it("pr-list-narrow-700: at 700 px the list is 644 px, with the Checks icon at 36 px, Reviewers 96 px and Your review 130 px", () => {
    expect(listWidth(700)).toBe(644);
    expect(tracks(700)).toBe("24px minmax(0, 1fr) 36px var(--c-rev-n) var(--c-yours-n)");
    expect(display(700, "h-checks-icon")).toBe("inline");
    expect(display(700, "h-checks-word")).toBe("none");
    expect(display(700, "h-reviewers")).not.toBe("none");
    expect(display(700, "pull-reviewers-cell")).not.toBe("none");
  });

  it("pr-list-narrow-640: at 640 px the list is 584 px and Reviewers is gone too, leaving the title, the Checks icon and Your review", () => {
    expect(listWidth(640)).toBe(584);
    expect(tracks(640)).toBe("24px minmax(0, 1fr) 36px var(--c-yours-n)");
    expect(display(640, "h-reviewers")).toBe("none");
    expect(display(640, "pull-reviewers-cell")).toBe("none");
    expect(display(640, "h-checks-icon")).toBe("inline");
    expect(display(640, "h-yours")).not.toBe("none");
  });

  it("pr-list-narrow-580: under 600 px the web app uses the phone list: cards with a checks line, no column header", () => {
    const phone = css.slice(css.indexOf("@media (max-width: 599px)"));
    expect(phone).toMatch(/--pulls-cols: minmax\(0, 1fr\);/);
    expect(phone).toContain(".pulls-head");
    expect(phone).toContain(".pull-phone-line");
  });
});
