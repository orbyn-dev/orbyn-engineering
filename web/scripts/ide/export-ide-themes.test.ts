import { readFileSync } from "node:fs";
import path from "node:path";
import { describe, expect, it } from "vitest";
import { buildOrbynIdeThemes } from "./export-ide-themes.mjs";

const COLOR_RE = /^(?:#(?:[0-9a-f]{6}|[0-9a-f]{8})|rgba?\([^)]+\))$/i;

describe("export-ide-themes", () => {
  it("generates Orbyn Light, Dark, and Dim themes from tokens.css with valid resolved colors", () => {
    const tokensPath = path.resolve(import.meta.dirname, "../../src/styles/tokens.css");
    const tokensCss = readFileSync(tokensPath, "utf8");
    const themes = buildOrbynIdeThemes(tokensCss);

    expect(themes.light.name).toBe("Orbyn Light");
    expect(themes.light.type).toBe("light");
    expect(themes.dark.name).toBe("Orbyn Dark");
    expect(themes.dark.type).toBe("dark");
    expect(themes.dim.name).toBe("Orbyn Dim");
    expect(themes.dim.type).toBe("dark");

    // Distinct editor backgrounds across Light, Dark, and Dim.
    const backgrounds = [
      themes.light.colors["editor.background"],
      themes.dark.colors["editor.background"],
      themes.dim.colors["editor.background"],
    ];
    expect(new Set(backgrounds).size).toBe(3);
    expect(backgrounds).toEqual(["#ffffff", "#0a0a0a", "#161616"]);

    for (const theme of [themes.light, themes.dark, themes.dim]) {
      const serialized = JSON.stringify(theme);
      expect(serialized).not.toContain("var(");

      // Required workbench color groups.
      for (const key of [
        "editor.background",
        "editor.foreground",
        "sideBar.background",
        "activityBar.background",
        "titleBar.activeBackground",
        "statusBar.background",
        "panel.background",
        "tab.activeBackground",
        "focusBorder",
        "terminal.ansiBlue",
        "terminal.ansiBrightRed",
      ]) {
        expect(theme.colors[key], `${theme.name} missing ${key}`).toBeDefined();
      }

      for (const [key, value] of Object.entries(theme.colors)) {
        expect(value, `${theme.name} colors.${key}`).toMatch(COLOR_RE);
      }

      expect(theme.tokenColors.length).toBeGreaterThanOrEqual(7);
      for (const token of theme.tokenColors) {
        expect(token.settings.foreground, `${theme.name} token ${token.name}`).toMatch(COLOR_RE);
      }
    }
  });
});
