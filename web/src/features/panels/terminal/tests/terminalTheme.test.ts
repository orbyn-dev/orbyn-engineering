import { afterEach, describe, expect, it } from "vitest";
import { terminalTheme } from "../TerminalPanel";

const HEX_COLOR = /^#[0-9a-f]{6}$/i;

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
  document.documentElement.style.removeProperty("--color-raised");
  document.documentElement.style.removeProperty("--color-text");
  document.documentElement.style.removeProperty("--color-selected");
});

describe("terminalTheme", () => {
  it.each([
    {
      name: "Light",
      raised: "#ffffff",
      text: "rgb(0 0 0 / 92%)",
      selected: "rgb(0 0 0 / 6.5%)",
      expectedBg: "#ffffff",
      expectedFg: "#141414",
    },
    {
      name: "Dark",
      raised: "#0a0a0a",
      text: "rgb(255 255 255 / 94%)",
      selected: "rgb(255 255 255 / 8.5%)",
      expectedBg: "#0a0a0a",
      expectedFg: "#f0f0f0",
    },
    {
      name: "Dim",
      raised: "#161616",
      text: "rgb(255 255 255 / 92%)",
      selected: "rgb(255 255 255 / 8%)",
      expectedBg: "#161616",
      expectedFg: "#ececec",
    },
  ])("resolves opaque #rrggbb high-contrast xterm colors in $name theme", ({ raised, text, selected, expectedBg, expectedFg }) => {
    document.documentElement.style.setProperty("--color-raised", raised);
    document.documentElement.style.setProperty("--color-text", text);
    document.documentElement.style.setProperty("--color-selected", selected);

    const theme = terminalTheme();
    for (const [key, value] of Object.entries(theme)) {
      expect(value, `${key} must be opaque #rrggbb without slash-alpha`).toMatch(HEX_COLOR);
      expect(value).not.toContain("/");
    }
    expect(theme.background).toBe(expectedBg);
    expect(theme.foreground).toBe(expectedFg);
    expect(theme.cursor).toBe(expectedFg);
    expect(theme.cursorAccent).toBe(expectedBg);
    expect(contrastRatio(theme.foreground, theme.background)).toBeGreaterThan(10);
  });
});
