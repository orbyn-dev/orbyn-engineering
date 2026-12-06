import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const stylesDir = join(process.cwd(), "src/styles");
const baseCss = readFileSync(join(stylesDir, "base.css"), "utf8");
const tokensCss = readFileSync(join(stylesDir, "tokens.css"), "utf8");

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

describe("motion rules (wave 1)", () => {
  it("defines the fast, base, out, and io motion tokens", () => {
    const bareTokens = stripComments(tokensCss);
    expect(bareTokens).toMatch(/--m-fast:\s*calc\(150ms \* var\(--motion-k\)\);/);
    expect(bareTokens).toMatch(/--m-base:\s*calc\(200ms \* var\(--motion-k\)\);/);
    expect(bareTokens).toMatch(/--m-out:\s*cubic-bezier\(0\.2,\s*0\.8,\s*0\.2,\s*1\);/);
    expect(bareTokens).toMatch(/--m-io:\s*cubic-bezier\(0\.4,\s*0,\s*0\.2,\s*1\);/);
  });

  it("animates .btn hover/focus/press transitions and scales active non-disabled buttons to 0.97", () => {
    const btnBodies = rulesMatching(topBlocks, ".btn");
    const transition = btnBodies.map((body) => declarationValue(body, "transition")).find(Boolean);
    expect(transition).toBe(
      "background-color var(--m-fast) var(--m-io), border-color var(--m-fast) var(--m-io), box-shadow var(--m-fast) var(--m-io), transform var(--m-fast) var(--m-io)",
    );

    const activeBodies = rulesMatching(topBlocks, ".btn:active:not(:disabled)");
    expect(activeBodies.map((body) => declarationValue(body, "transform")).find(Boolean)).toBe("scale(0.97)");
  });

  it("animates .dialog and .dialog::backdrop with @starting-style 8px rise, 0.98 scale, and fade", () => {
    const dialogBodies = rulesMatching(topBlocks, ".dialog");
    const dialogTransition = dialogBodies.map((body) => declarationValue(body, "transition")).find(Boolean);
    expect(dialogTransition).toBe(
      "translate var(--m-base) var(--m-out), scale var(--m-base) var(--m-out), opacity var(--m-base) var(--m-out)",
    );

    const backdropBodies = rulesMatching(topBlocks, ".dialog::backdrop");
    expect(backdropBodies.map((body) => declarationValue(body, "transition")).find(Boolean)).toBe(
      "opacity var(--m-base) var(--m-out)",
    );

    const startDialog = rulesMatching(startingStyleRules, ".dialog[open]").join("; ");
    expect(declarationValue(startDialog, "translate")).toBe("0 8px");
    expect(declarationValue(startDialog, "scale")).toBe("0.98");
    expect(declarationValue(startDialog, "opacity")).toBe("0");

    const startBackdrop = rulesMatching(startingStyleRules, ".dialog[open]::backdrop").join("; ");
    expect(declarationValue(startBackdrop, "opacity")).toBe("0");
  });

  it("animates .palette and .palette::backdrop with @starting-style -8px drop and fade without altering palette layout", () => {
    const paletteBodies = rulesMatching(topBlocks, ".palette");
    const paletteCombined = paletteBodies.join("; ");
    expect(declarationValue(paletteCombined, "margin")).toBe("90px auto auto");
    expect(declarationValue(paletteCombined, "transition")).toBe(
      "translate var(--m-base) var(--m-out), opacity var(--m-base) var(--m-out)",
    );

    const paletteOpen = rulesMatching(topBlocks, ".palette[open]").join("; ");
    expect(declarationValue(paletteOpen, "display")).toBe("flex");
    expect(declarationValue(paletteOpen, "flex-direction")).toBe("column");

    const backdropBodies = rulesMatching(topBlocks, ".palette::backdrop");
    expect(backdropBodies.map((body) => declarationValue(body, "transition")).find(Boolean)).toBe(
      "opacity var(--m-base) var(--m-out)",
    );

    const startPalette = rulesMatching(startingStyleRules, ".palette[open]").join("; ");
    expect(declarationValue(startPalette, "translate")).toBe("0 -8px");
    expect(declarationValue(startPalette, "opacity")).toBe("0");

    const startBackdrop = rulesMatching(startingStyleRules, ".palette[open]::backdrop").join("; ");
    expect(declarationValue(startBackdrop, "opacity")).toBe("0");
  });

  it("animates .hover-card, .toast, and .banner entrances with @starting-style", () => {
    const hoverBody = rulesMatching(topBlocks, ".hover-card").join("; ");
    expect(declarationValue(hoverBody, "transition")).toBe(
      "translate var(--m-fast) var(--m-out), scale var(--m-fast) var(--m-out), opacity var(--m-fast) var(--m-out)",
    );
    const startHover = rulesMatching(startingStyleRules, ".hover-card").join("; ");
    expect(declarationValue(startHover, "translate")).toBe("0 -2px");
    expect(declarationValue(startHover, "scale")).toBe("0.98");
    expect(declarationValue(startHover, "opacity")).toBe("0");

    const toastBody = rulesMatching(topBlocks, ".toast").join("; ");
    expect(declarationValue(toastBody, "transition")).toBe(
      "translate var(--m-base) var(--m-out), opacity var(--m-base) var(--m-out)",
    );
    const startToast = rulesMatching(startingStyleRules, ".toast").join("; ");
    expect(declarationValue(startToast, "translate")).toBe("0 12px");
    expect(declarationValue(startToast, "opacity")).toBe("0");

    const bannerBody = rulesMatching(topBlocks, ".banner").join("; ");
    expect(declarationValue(bannerBody, "transition")).toBe(
      "translate var(--m-base) var(--m-out), opacity var(--m-base) var(--m-out)",
    );
    const startBanner = rulesMatching(startingStyleRules, ".banner").join("; ");
    expect(declarationValue(startBanner, "translate")).toBe("0 -8px");
    expect(declarationValue(startBanner, "opacity")).toBe("0");
  });

  it("suppresses movement and button press scale under prefers-reduced-motion: reduce", () => {
    const globalRule = rulesMatching(reducedMotionRules, "*, *::before, *::after").join("; ");
    const props = declarationValue(globalRule, "transition-property");
    expect(props).toBe("opacity, color, background-color, border-color, box-shadow, fill, stroke !important");
    expect(props).not.toMatch(/\b(translate|scale|transform)\b/);
    expect(declarationValue(globalRule, "transition-duration")).toBe("var(--m-fast) !important");
    expect(declarationValue(globalRule, "transition-timing-function")).toBe("var(--m-io) !important");

    const btnReduced = rulesMatching(reducedMotionRules, ".btn:active:not(:disabled)").join("; ");
    expect(declarationValue(btnReduced, "transform")).toBe("none");
  });
});
