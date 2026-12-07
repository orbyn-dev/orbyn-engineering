import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const baseCss = readFileSync(join(process.cwd(), "src/styles/base.css"), "utf8");

function stripComments(css: string): string {
  return css.replace(/\/\*[\s\S]*?\*\//g, "");
}

function normalizeWs(value: string): string {
  return value.replace(/\s+/g, " ").trim();
}

/** Extract top-level blocks and at-rule blocks by matching balanced braces. */
function parseBlocks(css: string): Array<{ header: string; body: string }> {
  const bare = stripComments(css);
  const blocks: Array<{ header: string; body: string }> = [];
  let cursor = 0;
  while (cursor < bare.length) {
    const open = bare.indexOf("{", cursor);
    if (open === -1) break;
    const header = normalizeWs(bare.slice(cursor, open));
    let depth = 1;
    let index = open + 1;
    while (index < bare.length && depth > 0) {
      if (bare[index] === "{") depth += 1;
      else if (bare[index] === "}") depth -= 1;
      index += 1;
    }
    const body = bare.slice(open + 1, index - 1);
    blocks.push({ header, body });
    cursor = index;
  }
  return blocks;
}

function rulesMatching(blocks: Array<{ header: string; body: string }>, selector: string): string[] {
  return blocks.filter((block) => block.header === selector).map((block) => normalizeWs(block.body));
}

function declarationValue(body: string, property: string): string | null {
  const match = new RegExp(`(?:^|;)\\s*${property}\\s*:\\s*([^;]+)`).exec(body);
  return match ? normalizeWs(match[1] ?? "") : null;
}

const topBlocks = parseBlocks(baseCss);
const startingStyleRules = topBlocks
  .filter((block) => block.header === "@starting-style")
  .flatMap((block) => parseBlocks(block.body));
const reducedMotionRules = topBlocks
  .filter((block) => block.header === "@media (prefers-reduced-motion: reduce)")
  .flatMap((block) => parseBlocks(block.body));

describe("motion rules (wave 3)", () => {
  it("slides the switch knob via GPU-composited translateX(12px) and fades the track with --m-fast --m-out", () => {
    const trackBody = rulesMatching(topBlocks, 'input[type="checkbox"][role="switch"]').join("; ");
    expect(declarationValue(trackBody, "transition")).toBe(
      "background-color var(--m-fast) var(--m-out)",
    );

    const knobBody = rulesMatching(topBlocks, 'input[type="checkbox"][role="switch"]::after').join("; ");
    expect(declarationValue(knobBody, "left")).toBe("2px");
    expect(declarationValue(knobBody, "transition")).toBe(
      "transform var(--m-fast) var(--m-out)",
    );

    const checkedKnobBody = rulesMatching(topBlocks, 'input[type="checkbox"][role="switch"]:checked::after').join("; ");
    expect(declarationValue(checkedKnobBody, "transform")).toBe("translateX(12px)");
    expect(declarationValue(checkedKnobBody, "left")).toBeNull();
  });

  it("transitions border-color and box-shadow on text inputs, textareas, and selects with --m-fast --m-io", () => {
    const fieldBody = rulesMatching(
      topBlocks,
      'input:not([type="checkbox"], [type="radio"]), textarea, select',
    ).join("; ");
    expect(declarationValue(fieldBody, "transition")).toBe(
      "border-color var(--m-fast) var(--m-io), box-shadow var(--m-fast) var(--m-io)",
    );
  });

  it("reveals .field-error with @starting-style -4px offset and fade, and suppresses translation under reduced motion", () => {
    const errorBody = rulesMatching(topBlocks, ".field-error").join("; ");
    expect(declarationValue(errorBody, "transition")).toBe(
      "opacity var(--m-base) var(--m-out), translate var(--m-base) var(--m-out)",
    );

    const startError = rulesMatching(startingStyleRules, ".field-error").join("; ");
    expect(declarationValue(startError, "opacity")).toBe("0");
    expect(declarationValue(startError, "translate")).toBe("0 -4px");

    const reducedError = rulesMatching(reducedMotionRules, ".field-error").join("; ");
    expect(declarationValue(reducedError, "translate")).toBe("none");
  });

  it("eases .collapsible-panel grid-template-rows and opacity with --m-base --m-out", () => {
    const panelBody = rulesMatching(topBlocks, ".collapsible-panel").join("; ");
    expect(declarationValue(panelBody, "grid-template-columns")).toBe("minmax(0, 1fr)");
    expect(declarationValue(panelBody, "grid-template-rows")).toBe("1fr");
    expect(declarationValue(panelBody, "transition")).toBe(
      "grid-template-rows var(--m-base) var(--m-out), opacity var(--m-base) var(--m-out)",
    );

    const collapsedBody = rulesMatching(topBlocks, ".collapsible-panel[data-collapsed]").join("; ");
    expect(declarationValue(collapsedBody, "grid-template-rows")).toBe("0fr");
    expect(declarationValue(collapsedBody, "opacity")).toBe("0");

    const innerBody = rulesMatching(topBlocks, ".collapsible-panel > .collapsible-panel-inner").join("; ");
    expect(declarationValue(innerBody, "min-width")).toBe("0");
    expect(declarationValue(innerBody, "min-height")).toBe("0");
  });

  it("keeps color and opacity fades under prefers-reduced-motion: reduce while dropping transform, translate, and height transitions", () => {
    const globalRule = rulesMatching(reducedMotionRules, "*, *::before, *::after").join("; ");
    const props = declarationValue(globalRule, "transition-property") ?? "";
    expect(props).toContain("background-color");
    expect(props).toContain("border-color");
    expect(props).toContain("box-shadow");
    expect(props).toContain("opacity");
    expect(props).not.toMatch(/\b(transform|translate|height)\b/);
  });
});
