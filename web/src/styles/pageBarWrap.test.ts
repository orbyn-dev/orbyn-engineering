import { readFileSync } from "node:fs";
import { join } from "node:path";
import { expect, it } from "vitest";

/**
 * jsdom has no layout, so the narrow page heading is read from its stylesheet: under 900 px every page bar's sub line (the
 * meta, then a state pill) wraps under the title on its own row, the meta in full and the pill beneath it, left aligned,
 * instead of being cut off at the right edge (issues-detail-narrow-header; pull request pages follow the same rule).
 */
const css = readFileSync(join(process.cwd(), "src/product/ui/PageBar.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
const block = css.match(/@media \(max-width: 899px\) \{([\s\S]*)\}\s*$/)?.[1] ?? "";
const body = (selector: string) => {
  for (const [, selectors = "", declarations = ""] of block.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (selectors.split(",").some((part) => part.trim() === selector)) return declarations;
  }
  return "";
};

it("wraps the sub line under the title below 900 px", () => {
  expect(block).not.toBe("");
  expect(body(".page-bar .crumbs")).toMatch(/flex-wrap:\s*wrap/);
  const sub = body(".page-bar .crumbs .page-sub");
  expect(sub).toMatch(/flex:\s*1 0 100%/);
  expect(sub).toMatch(/flex-wrap:\s*wrap/);
  expect(sub).toMatch(/overflow:\s*visible/);
});

it("shows the meta in full and puts the state pill on its own row under it", () => {
  const item = body(".page-bar .crumbs .page-sub-item");
  expect(item).toMatch(/max-width:\s*100%/);
  expect(item).toMatch(/white-space:\s*normal/);
  expect(body(".page-bar .crumbs .page-sub-item.iss-state")).toMatch(/flex:\s*0 0 100%/);
});

it("drops vertical padding on single-line PageBars at 640 px and under so 44 px hit targets stay inside the 44 px topbar", () => {
  const narrowBlock = css.match(/@media \(max-width: 640px\), \(pointer: coarse\) \{([\s\S]*?)\n\}\n/)?.[1] ?? "";
  expect(narrowBlock).not.toBe("");
  expect(narrowBlock).toMatch(/\.topbar\.page-bar\s*\{[^}]*padding-top:\s*0;[^}]*padding-bottom:\s*0;/s);
  expect(narrowBlock).toMatch(/\.topbar\.page-bar:has\(\.page-sub,\s*\.pull-sub\)\s*\{[^}]*padding-top:\s*7px;[^}]*padding-bottom:\s*7px;/s);
});
