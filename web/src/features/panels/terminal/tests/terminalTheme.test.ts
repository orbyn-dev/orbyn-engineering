import { readFileSync } from "node:fs";
import { join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { terminalTheme } from "../../../../product/terminal";

const HEX_COLOR = /^#[0-9a-f]{6}$/i;

const ANSI_KEYS = [
  ["black", "--ansi-black"],
  ["red", "--ansi-red"],
  ["green", "--ansi-green"],
  ["yellow", "--ansi-yellow"],
  ["blue", "--ansi-blue"],
  ["magenta", "--ansi-magenta"],
  ["cyan", "--ansi-cyan"],
  ["white", "--ansi-white"],
  ["brightBlack", "--ansi-bright-black"],
  ["brightRed", "--ansi-bright-red"],
  ["brightGreen", "--ansi-bright-green"],
  ["brightYellow", "--ansi-bright-yellow"],
  ["brightBlue", "--ansi-bright-blue"],
  ["brightMagenta", "--ansi-bright-magenta"],
  ["brightCyan", "--ansi-bright-cyan"],
  ["brightWhite", "--ansi-bright-white"],
] as const;

const TOKENS_CSS = readFileSync(join(process.cwd(), "src/styles/tokens.css"), "utf8");

function readAnsiFromTokens(dark: boolean): Record<string, string> {
  const darkStart = TOKENS_CSS.indexOf(':root[data-theme="dark"] {');
  const dimStart = TOKENS_CSS.indexOf(':root[data-theme="dark"][data-preset="dim"] {');
  const block = dark ? TOKENS_CSS.slice(darkStart, dimStart) : TOKENS_CSS.slice(0, darkStart);
  const out: Record<string, string> = {};
  for (const [, cssName] of ANSI_KEYS) {
    const match = new RegExp(`${cssName}:\\s*(#[0-9a-f]{6});`, "i").exec(block);
    if (match?.[1]) out[cssName] = match[1];
  }
  return out;
}

function luminance(hex: string): number {
  const channels = [0, 2, 4].map((offset) => {
    const value = parseInt(hex.slice(1 + offset, 3 + offset), 16) / 255;
    return value <= 0.03928 ? value / 12.92 : ((value + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * channels[0]! + 0.7152 * channels[1]! + 0.0722 * channels[2]!;
}

function contrastRatio(a: string, b: string): number {
  const la = luminance(a);
  const lb = luminance(b);
  const lighter = Math.max(la, lb);
  const darker = Math.min(la, lb);
  return (lighter + 0.05) / (darker + 0.05);
}

afterEach(() => {
  document.documentElement.removeAttribute("data-theme");
  document.documentElement.removeAttribute("data-preset");
  document.documentElement.style.removeProperty("--color-background");
  document.documentElement.style.removeProperty("--color-text");
  document.documentElement.style.removeProperty("--color-selected");
  for (const [, cssName] of ANSI_KEYS) {
    document.documentElement.style.removeProperty(cssName);
  }
});

describe("terminalTheme", () => {
  it.each([
    {
      name: "Light",
      dark: false,
      preset: null,
      background: "#ffffff",
      text: "rgb(0 0 0 / 92%)",
      selected: "rgb(0 0 0 / 6.5%)",
      expectedBg: "#ffffff",
      expectedFg: "#141414",
    },
    {
      name: "Dark",
      dark: true,
      preset: null,
      background: "#0a0a0a",
      text: "rgb(255 255 255 / 94%)",
      selected: "rgb(255 255 255 / 8.5%)",
      expectedBg: "#0a0a0a",
      expectedFg: "#f0f0f0",
    },
    {
      name: "Dim",
      dark: true,
      preset: "dim",
      background: "#161616",
      text: "rgb(255 255 255 / 92%)",
      selected: "rgb(255 255 255 / 8%)",
      expectedBg: "#161616",
      expectedFg: "#ececec",
    },
    {
      name: "Dusk (custom preset)",
      dark: true,
      preset: "dusk",
      background: "#1c1f27",
      text: "#e6e8ee",
      selected: "rgb(255 255 255 / 8.5%)",
      expectedBg: "#1c1f27",
      expectedFg: "#e6e8ee",
    },
  ])(
    "resolves opaque #rrggbb high-contrast xterm + 16-color ANSI tokens in $name theme",
    ({ dark, preset, background, text, selected, expectedBg, expectedFg }) => {
      if (dark) document.documentElement.setAttribute("data-theme", "dark");
      if (preset) document.documentElement.setAttribute("data-preset", preset);
      document.documentElement.style.setProperty("--color-background", background);
      document.documentElement.style.setProperty("--color-text", text);
      document.documentElement.style.setProperty("--color-selected", selected);
      const ansi = readAnsiFromTokens(dark);
      for (const [cssName, hex] of Object.entries(ansi)) {
        document.documentElement.style.setProperty(cssName, hex);
      }

      const theme = terminalTheme();
      for (const [key, value] of Object.entries(theme)) {
        expect(value, `${key} must be opaque #rrggbb without slash-alpha`).toMatch(HEX_COLOR);
        expect(value).not.toContain("/");
      }
      expect(theme.background).toBe(expectedBg);
      expect(theme.foreground).toBe(expectedFg);
      expect(theme.cursor).toBe(expectedFg);
      expect(theme.cursorAccent).toBe(expectedBg);
      expect(contrastRatio(theme.foreground!, theme.background!)).toBeGreaterThan(10);

      for (const [prop, cssName] of ANSI_KEYS) {
        const value = theme[prop];
        expect(value, `${prop} must resolve from ${cssName}`).toBe(ansi[cssName]);
        if (!dark || prop !== "black") {
          expect(
            contrastRatio(value!, theme.background!),
            `${prop} (${value}) on ${theme.background} must meet WCAG AA 4.5:1`,
          ).toBeGreaterThanOrEqual(4.5);
        }
      }
    },
  );
});
