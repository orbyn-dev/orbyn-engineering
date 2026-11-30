import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";
import { describe, expect, it } from "vitest";

/**
 * One page-title scale and one section-heading style (#1115). docs/design.md draws one page heading, a 22px medium
 * title with -0.015em tracking, and gives the open Settings section that same 22px title; every size stays on the
 * scale in tokens.css. Settings draws its visible title in a span with the page's own h1 left to the screen reader,
 * so a feature stylesheet can size that title apart from the one every other page draws, and the checks below fail
 * when one does. jsdom applies no stylesheet, so the rules are read from their source, the way the target-size tests
 * read theirs.
 */

const SRC = join(process.cwd(), "src");

function walk(dir: string): string[] {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) =>
    entry.isDirectory() ? walk(join(dir, entry.name)) : [join(dir, entry.name)],
  );
}

/** Every stylesheet under src, by its path from src. */
const STYLESHEETS = Object.fromEntries(
  walk(SRC)
    .filter((file) => file.endsWith(".css"))
    .map((file) => [relative(SRC, file).replaceAll("\\", "/"), readFileSync(file, "utf8")]),
);

interface Rule {
  /** The stylesheet, by its path from src. */
  file: string;
  /** One selector from the rule's selector list, trimmed. */
  selector: string;
  /** The rule's declarations, comments removed. */
  body: string;
}

/** Every selector of every rule under src, in source order. */
const RULES: Rule[] = Object.entries(STYLESHEETS).flatMap(([file, css]) =>
  Array.from(css.replace(/\/\*[\s\S]*?\*\//g, "").matchAll(/([^{}]+)\{([^{}]*)\}/g)).flatMap(([, list = "", body = ""]) =>
    list.split(",").map((selector) => ({ file, selector: selector.trim(), body })),
  ),
);

const tokens = STYLESHEETS["styles/tokens.css"] ?? "";

/** A px token from tokens.css. */
function tokenPx(name: string): number {
  const found = new RegExp("--" + name + ":\\s*(\\d+(?:\\.\\d+)?)px").exec(tokens)?.[1];
  if (found === undefined) throw new Error("--" + name + " is not a pixel token");
  return Number(found);
}

/** The one rule that names a selector exactly, from the stylesheet that owns it. */
function rule(file: string, selector: string): Rule {
  const found = RULES.filter((one) => one.file === file && one.selector === selector);
  expect(found, file + ": " + selector).toHaveLength(1);
  return found[0] as Rule;
}

/** A declaration's value from a rule body, whitespace collapsed, or undefined when the rule sets none. */
function declaration(body: string, property: string): string | undefined {
  return new RegExp("(?:^|;)\\s*" + property + ":\\s*([^;]+)").exec(body)?.[1]?.trim().replace(/\s+/g, " ");
}

/** A letter-spacing value in em, however the leading zero is written (-.015em or -0.015em). */
function em(value: string | undefined): number {
  return Number.parseFloat((value ?? "").replace(/em$/, ""));
}

/** The rules that draw a page title: the shared page heading the crumb marks (the thread topbar and PageBar), a skill page's own heading, and the Settings title. */
const PAGE_TITLES = [
  ["styles/thread.css", ".crumbs h1"],
  ["styles/thread.css", ".crumb-title"],
  ["styles/pages.css", ".settings-title"],
  ["styles/pages.css", ".settings-main > h1"],
  ["features/skills/skills.css", ".skills-heading h1"],
] as const;

describe("the page-title scale", () => {
  it("is the design's 22px medium title from the token scale", () => {
    expect(tokenPx("text-page")).toBe(22);
  });

  it.each(PAGE_TITLES)("%s draws %s on the one page-title rule", (file, selector) => {
    const body = rule(file, selector).body;
    expect(declaration(body, "font-size"), "font-size").toBe("var(--text-page)");
    expect(declaration(body, "font-weight"), "font-weight").toBe("500");
    expect(em(declaration(body, "letter-spacing")), "letter-spacing").toBeCloseTo(-0.015, 5);
    // The ruled 28px leading, so a title is not 31.9px lead on one page and 27.5px on the next (#1115).
    expect(declaration(body, "line-height"), "line-height").toBe("28px");
  });

  it("keeps the reading bar's 13.5px title on the bar's own leading", () => {
    // Reading draws the title in the 44px bar at 13.5px, so it takes a compact leading rather than the 28px
    // the full-size title takes. The frame sets that size, and the bar is a compact context, not the page.
    const body = rule(
      "styles/layouts.css",
      ':root[data-workspace="reading"] .thread-main > .topbar .crumbs h1',
    ).body;
    expect(declaration(body, "font-size")).toBe("13.5px");
    expect(declaration(body, "line-height"), "line-height").toBe("1.25");
  });

  it("leaves both Settings titles to the shared rule, so no feature styles them apart", () => {
    // Settings draws its visible title in the .settings-title span because its h1 stays for the screen reader; a
    // rule that sized either of them again drew Settings off the shared scale (#1115). Both take the title rule.
    // A feature stylesheet can reach a title through a qualified selector too, and .settings-page .settings-title
    // outranks the shared rule, so a selector counts whether it names the hook alone or qualifies it.
    /** A selector with one space around each combinator, so `a>b` and `a > b` compare the same. */
    const normalized = (selector: string) => selector.replace(/\s*([>+~])\s*/g, " $1 ").replace(/\s+/g, " ").trim();
    const hooks = [".settings-title", ".settings-main > h1"].map(normalized);
    const sizing = RULES.filter(
      (one) => hooks.some((hook) => normalized(one.selector).endsWith(hook)) && declaration(one.body, "font-size") !== undefined,
    );
    expect(sizing.map((one) => one.file + ": " + one.selector)).toEqual([
      "styles/pages.css: .settings-title",
      "styles/pages.css: .settings-main > h1",
    ]);
  });
});

/**
 * The section headings a page draws over its own content (Usage's plot, summary and breakdown sections, a skill's
 * sections, and the shared settings group heading) are one style: 13px at weight 500 in ink. They are not the quieter
 * group labels below, which label a list the way the settings and Limits frames draw them.
 */
const SECTION_HEADINGS = [
  ["styles/pages.css", ".setting-group > h2"],
  ["styles/pages.css", ".settings-body .section > h2"],
  ["features/usage/usage.css", ".usage-plot h2"],
  ["features/usage/usage.css", ".usage-summary h2"],
  ["features/usage/usage.css", ".usage-section h2"],
  ["features/skills/skills.css", ".skills-detail h2"],
] as const;

describe("the section-heading style", () => {
  it("uses the 13px step at medium weight, never the muted label step", () => {
    expect(tokenPx("text-small")).toBe(13);
    for (const [file, selector] of SECTION_HEADINGS) {
      const body = rule(file, selector).body;
      expect(declaration(body, "font-size"), file + ": " + selector + " font-size").toBe("var(--text-small)");
      expect(declaration(body, "font-weight"), file + ": " + selector + " font-weight").toBe("500");
      expect(body, file + ": " + selector + " must not read as a quieter label").not.toMatch(/--color-(?:muted|faint)/);
      // The heading's own 19px leading, so it never inherits the body's and reads 18.59px on one page and
      // 19px on the next.
      expect(declaration(body, "line-height"), file + ": " + selector + " line-height").toBe("19px");
    }
  });
});

describe("the Settings group label", () => {
  it("is the section-heading style: 13px at medium weight in ink, not the quiet label it was", () => {
    // Components v30 (type-scale-pages) rules one section heading on every page: Settings Maintenance, Labs and Secrets adopt
    // Usage's 13/500 in ink and no longer draw 11.5/400 muted (#1115).
    const body = rule("features/settings/settingsDesign.css", ".settings-page .setting-group > h2").body;
    expect(declaration(body, "font-size")).toBe("var(--text-small)");
    expect(declaration(body, "font-weight")).toBe("500");
    expect(declaration(body, "color")).toBe("var(--color-text)");
    expect(declaration(body, "line-height")).toBe("19px");
  });
});

describe("the body leading", () => {
  it("is one value, so the same size reads the same leading on every page", () => {
    // The default was 1.43 while the feature stylesheets set 1.45, which made 13px read 18.59px on one page
    // and 18.85px on the next (#1115). Body text now takes the majority value everywhere.
    const sizing = RULES.filter((one) => one.file === "styles/base.css" && one.selector === "body" && declaration(one.body, "font-size") !== undefined);
    expect(sizing, "styles/base.css: body").toHaveLength(1);
    expect(declaration((sizing[0] as Rule).body, "line-height"), "body line-height").toBe("1.45");
    expect(13 * 1.45, "13px at the one leading").toBeCloseTo(18.85, 5);
    const strays = RULES.filter((one) => declaration(one.body, "line-height") === "1.43");
    expect(strays.map((one) => one.file + ": " + one.selector)).toEqual([]);
  });
});

describe("the base heading", () => {
  it("draws an h1 as the page title, so a page that styles none still reads 22/500 with the same tracking", () => {
    // base.css names h1 twice: in the margin reset list and in the one rule that sizes it.
    const sizing = RULES.filter((one) => one.file === "styles/base.css" && one.selector === "h1" && declaration(one.body, "font-size") !== undefined);
    expect(sizing).toHaveLength(1);
    const body = (sizing[0] as Rule).body;
    expect(declaration(body, "font-size"), "font-size").toBe("var(--text-page)");
    expect(declaration(body, "font-weight"), "font-weight").toBe("500");
    expect(declaration(body, "line-height"), "line-height").toBe("28px");
    expect(em(declaration(body, "letter-spacing")), "letter-spacing").toBeCloseTo(-0.015, 5);
  });
});
