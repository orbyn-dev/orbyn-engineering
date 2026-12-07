import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

const strip = (css: string) => css.replace(/\/\*[\s\S]*?\*\//g, "");
const sheet = (path: string) => strip(readFileSync(join(process.cwd(), path), "utf8"));

/** Extract the block starting at `header` by balanced braces, optionally starting from an offset. */
function extractBlock(css: string, header: RegExp, fromIndex = 0): string {
  const match = header.exec(css.slice(fromIndex));
  if (!match || match.index === undefined) return "";
  const open = fromIndex + match.index + match[0].length - 1;
  let depth = 0;
  for (let i = open; i < css.length; i++) {
    if (css[i] === "{") depth++;
    else if (css[i] === "}") {
      depth--;
      if (depth === 0) return css.slice(open + 1, i);
    }
  }
  return "";
}

/** Extract all top-level/nested rule bodies whose selector list matches `selector` exactly. */
function ruleBodies(css: string, selector: string): string[] {
  const bodies: string[] = [];
  for (const [, rawSel = "", body = ""] of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    const parts = rawSel.split(",").map((part) => part.replace(/\s+/g, " ").trim());
    if (parts.includes(selector)) bodies.push(body);
  }
  return bodies;
}

describe("Motion Wave 2", () => {
  it("gives shell drawer scrim, sidebar drawer reduced-motion, popups and nav controls designed motion", () => {
    const shell = sheet("src/styles/shell.css");

    const scrim = ruleBodies(shell, ".drawer-scrim").join("\n");
    expect(scrim).toMatch(/transition:\s*opacity var\(--m-slow\) var\(--m-out\)/);
    expect(shell).toMatch(/@starting-style\s*\{\s*\.drawer-scrim\s*\{\s*opacity:\s*0;/);

    const sidebarReduced = extractBlock(shell, /@media \(prefers-reduced-motion: reduce\)\s*\{/, shell.indexOf('[data-panel-motion="on"] .sidebar'));
    expect(sidebarReduced).toMatch(/@starting-style\s*\{[\s\S]*\[data-panel-motion="on"\] \.sidebar\s*\{[^}]*opacity:\s*0;[^}]*translate:\s*none;/);

    for (const sel of [".filter-popup", ".hero-picker"]) {
      const body = ruleBodies(shell, sel).join("\n");
      expect(body, sel).toMatch(/opacity var\(--m-base\) var\(--m-out\)/);
      expect(body, sel).toMatch(/translate var\(--m-base\) var\(--m-out\)/);
      expect(body, sel).toMatch(/scale var\(--m-base\) var\(--m-out\)/);
    }
    const popupStart = extractBlock(shell, /@starting-style\s*\{/, shell.indexOf(".hero-picker"));
    expect(popupStart).toMatch(/\.filter-popup,\s*\.hero-picker\s*\{[^}]*opacity:\s*0;[^}]*translate:\s*0 -4px;[^}]*scale:\s*0\.98;/);

    const popupReduced = extractBlock(shell, /@media \(prefers-reduced-motion: reduce\)\s*\{/, shell.indexOf(".hero-picker"));
    expect(popupReduced).toMatch(/@starting-style\s*\{[\s\S]*\.filter-popup,\s*\.hero-picker\s*\{[^}]*opacity:\s*0;[^}]*translate:\s*none;[^}]*scale:\s*none;/);

    const navRow = ruleBodies(shell, ".nav-row").join("\n");
    expect(navRow).toMatch(/background-color var\(--m-fast\) var\(--m-io\)/);
    expect(navRow).toMatch(/color var\(--m-fast\) var\(--m-io\)/);

    const folderNew = ruleBodies(shell, ".folder-head > .folder-new").join("\n");
    expect(folderNew).toMatch(/opacity var\(--m-fast\) var\(--m-io\)/);
    expect(folderNew).toMatch(/background-color var\(--m-fast\) var\(--m-io\)/);
    expect(folderNew).toMatch(/color var\(--m-fast\) var\(--m-io\)/);

    const groupHead = ruleBodies(shell, ".group-head").join("\n");
    expect(groupHead).toMatch(/color var\(--m-fast\) var\(--m-io\)/);
    expect(groupHead).toMatch(/background-color var\(--m-fast\) var\(--m-io\)/);

    const routeTabs = ruleBodies(shell, ".route-tabs button").join("\n");
    expect(routeTabs).toMatch(/background-color var\(--m-fast\) var\(--m-io\)/);
    expect(routeTabs).toMatch(/color var\(--m-fast\) var\(--m-io\)/);
  });

  it("gives composer box, send button and subagent chips designed motion and reduced-motion fallbacks", () => {
    const composer = sheet("src/styles/composer.css");

    const box = ruleBodies(composer, ".composer-box").join("\n");
    expect(box).toMatch(/border-color var\(--m-fast\) var\(--m-io\)/);
    expect(box).toMatch(/box-shadow var\(--m-fast\) var\(--m-io\)/);

    const sendBtn = ruleBodies(composer, ".send-btn").join("\n");
    expect(sendBtn).toMatch(/background-color var\(--m-fast\) var\(--m-io\)/);
    expect(sendBtn).toMatch(/color var\(--m-fast\) var\(--m-io\)/);
    expect(sendBtn).toMatch(/transform var\(--m-fast\) var\(--m-out\)/);
    expect(ruleBodies(composer, ".send-btn:hover:not(:disabled)").join("\n")).toMatch(/background:\s*var\(--color-primaryHover\)/);
    expect(ruleBodies(composer, ".send-btn:active:not(:disabled)").join("\n")).toMatch(/transform:\s*scale\(0\.97\)/);

    const chip = ruleBodies(composer, ".subagent-chip").join("\n");
    expect(chip).toMatch(/opacity var\(--m-fast\) var\(--m-out\)/);
    expect(chip).toMatch(/translate var\(--m-fast\) var\(--m-out\)/);
    expect(composer).toMatch(/@starting-style\s*\{\s*\.subagent-chip\s*\{[^}]*opacity:\s*0;[^}]*translate:\s*0 8px;/);

    const reduced = extractBlock(composer, /@media \(prefers-reduced-motion: reduce\)\s*\{/);
    expect(reduced).toMatch(/\.send-btn:active:not\(:disabled\)\s*\{\s*transform:\s*none;/);
    expect(reduced).toMatch(/@starting-style\s*\{\s*\.subagent-chip\s*\{[^}]*opacity:\s*0;[^}]*translate:\s*none;/);
  });

  it("gives details popover, bottom sheet and panel tabs/slots designed motion", () => {
    const panels = sheet("src/styles/thread-panels.css");
    const tabs = sheet("src/styles/panelTabs.css");
    const stripCss = sheet("src/styles/panelStrip.css");

    const popover = ruleBodies(panels, ".details-popover").join("\n");
    expect(popover).toMatch(/opacity var\(--m-base\) var\(--m-out\)/);
    expect(popover).toMatch(/translate var\(--m-base\) var\(--m-out\)/);
    expect(popover).toMatch(/scale var\(--m-base\) var\(--m-out\)/);

    const sheetRule = ruleBodies(panels, ".details-popover[data-sheet]").join("\n");
    expect(sheetRule).toMatch(/opacity var\(--m-slow\) var\(--m-out\)/);
    expect(sheetRule).toMatch(/translate var\(--m-slow\) var\(--m-out\)/);

    const popoverStart = extractBlock(panels, /@starting-style\s*\{/);
    expect(popoverStart).toMatch(/\.details-popover\s*\{[^}]*opacity:\s*0;[^}]*translate:\s*0 -4px;[^}]*scale:\s*0\.98;/);
    expect(popoverStart).toMatch(/\.details-popover\[data-sheet\]\s*\{[^}]*opacity:\s*0;[^}]*translate:\s*0 100%;[^}]*scale:\s*none;/);

    const popoverReduced = extractBlock(panels, /@media \(prefers-reduced-motion: reduce\)\s*\{/);
    expect(popoverReduced).toMatch(/@starting-style\s*\{[\s\S]*\.details-popover,\s*\.details-popover\[data-sheet\]\s*\{[^}]*opacity:\s*0;[^}]*translate:\s*none;[^}]*scale:\s*none;/);

    for (const [name, css, selector] of [
      ["thread-panels .chip", panels, ".chip"],
      ["thread-panels .surface-tab", panels, ".surface-tab"],
      ["panelTabs .ptab", tabs, ".ptab"],
      ["panelTabs .ptx", tabs, ".ptx"],
      ["panelTabs .padd.icon-btn", tabs, ".padd.icon-btn"],
      ["panelStrip .ctx-slot", stripCss, ".ctx-slot"],
    ] as const) {
      const body = ruleBodies(css, selector).join("\n");
      expect(body, name).toMatch(/background-color var\(--m-fast\) var\(--m-io\)/);
      expect(body, name).toMatch(/color var\(--m-fast\) var\(--m-io\)/);
    }
  });

  it("gives device toggle switches and settings nav/layout cards designed transitions", () => {
    const devices = sheet("src/features/devices/devices.css");
    const pages = sheet("src/styles/pages.css");

    expect(ruleBodies(devices, ".dev-switch").join("\n")).toMatch(/transition:\s*background-color var\(--m-fast\) var\(--m-out\)/);
    expect(ruleBodies(devices, ".dev-switch-knob").join("\n")).toMatch(/transition:\s*transform var\(--m-fast\) var\(--m-out\)/);

    const settingsNav = ruleBodies(pages, ".settings-nav a").join("\n");
    expect(settingsNav).toMatch(/background-color var\(--m-fast\) var\(--m-io\)/);
    expect(settingsNav).toMatch(/color var\(--m-fast\) var\(--m-io\)/);

    const layoutCard = ruleBodies(pages, ".layout-card").join("\n");
    expect(layoutCard).toMatch(/background-color var\(--m-fast\) var\(--m-io\)/);
    expect(layoutCard).toMatch(/color var\(--m-fast\) var\(--m-io\)/);
    expect(layoutCard).toMatch(/box-shadow var\(--m-fast\) var\(--m-io\)/);
  });
});
