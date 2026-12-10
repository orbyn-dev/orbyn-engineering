// kc10-notify-settings-denied-narrow: at 640 px and below the Device notifications row is one column, its switch stays on the left
// on one line, and the status line's button is not pushed to the right edge. jsdom cannot lay this out, so the rule is read from
// the stylesheet that draws it, as `narrowPages.test.tsx` does for the other narrow Crew pages.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const css = readFileSync(join(process.cwd(), "src/features/crew/autopilot/approvals/autopilot.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

/** The body of the one `@media (max-width: 640px)` block that holds `.dn-row`. */
function narrowBlock(): string {
  const blocks = [...css.matchAll(/@media \(max-width:\s*640px\)\s*\{((?:[^{}]|\{[^{}]*\})*)\}/g)].map((one) => one[1] ?? "");
  const found = blocks.find((body) => body.includes(".dn-row"));
  expect(found).toBeDefined();
  return found!;
}

describe("Settings › Crew device notifications at 640 px (kc10-notify-settings-denied-narrow)", () => {
  it("is one column at 640 px and below, and two columns above", () => {
    expect(narrowBlock()).toMatch(/\.dn-row\s*\{[^}]*grid-template-columns:\s*minmax\(0,\s*1fr\)\s*;/);
    expect(css).toMatch(/\.dn-row\s*\{[^}]*grid-template-columns:\s*minmax\(0,\s*1fr\)\s+auto\s*;/);
  });

  it("keeps the switch on the left on one line", () => {
    expect(narrowBlock()).toMatch(/\.dn-row \.ap-switch\s*\{[^}]*justify-self:\s*start[^}]*white-space:\s*nowrap/);
  });

  it("does not push the status line's button to the right", () => {
    expect(narrowBlock()).toMatch(/\.dn-status \.btn\s*\{[^}]*margin-left:\s*0/);
    expect(css).toMatch(/\.dn-status \.btn\s*\{[^}]*margin-left:\s*auto/);
  });
});
