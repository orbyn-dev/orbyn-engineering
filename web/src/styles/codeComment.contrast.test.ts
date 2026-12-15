// @vitest-environment node
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { describe, expect, it } from "vitest";

/**
 * WCAG 2.2 SC 1.4.3 for the comments inside a highlighted code block.
 *
 * The pair measured is the one the app paints: `--code-comment` over the code card's own
 * surface, and that surface is a translucent tint over whatever the card sits on, not the
 * theme's page colour and not a solid swatch. Both sides are read out of the stylesheets, so
 * moving the comment token, the card's tint or the surface under it all move the number, and a
 * hex equality could not pass while the background underneath had changed.
 *
 * `color-mix(in srgb, ...)` interpolates in premultiplied alpha (CSS Color 5), so mixing the
 * theme's text colour at 3.5% with `transparent` keeps that colour's channels and multiplies its
 * alpha by 3.5%: Light's `rgb(0 0 0 / 92%)` gives black at 3.22%, Dark's
 * `rgb(255 255 255 / 94%)` white at 3.29%.
 */

type Rgba = [number, number, number, number];
type Theme = "light" | "dark" | "dim";

const MIN = 4.5;

const styles = (file: string) => readFileSync(join(process.cwd(), "src/styles", file), "utf8");
const tokensCss = styles("tokens.css");

function block(text: string, selector: string): string {
  const start = text.indexOf(`\n${selector} {`);
  expect(start, `${selector} is in the stylesheet`).toBeGreaterThanOrEqual(0);
  return text.slice(start, text.indexOf("\n}", start));
}

function declaration(rule: string, property: string): string {
  const value = new RegExp(`${property}:\\s*([^;]+);`).exec(rule)?.[1]?.trim();
  expect(value, `${property} in ${rule.slice(0, 40)}`).toBeDefined();
  return value as string;
}

function matched(value: string, pattern: RegExp, what: string): RegExpExecArray {
  const match = pattern.exec(value);
  if (!match) throw new Error(`${what} is not the shape this test reads: ${value}`);
  return match;
}

function parse(value: string): Rgba {
  const hex = /^#([0-9a-f]{6})$/i.exec(value);
  if (hex?.[1]) return [0, 2, 4].map((i) => parseInt(hex[1]!.slice(i, i + 2), 16)).concat(1) as Rgba;
  const rgb = /^rgb\((\d+) (\d+) (\d+)(?: \/ ([\d.]+)%)?\)$/.exec(value);
  if (rgb) return [Number(rgb[1]), Number(rgb[2]), Number(rgb[3]), rgb[4] ? Number(rgb[4]) / 100 : 1];
  const hsl = /^hsl\(([\d.]+) ([\d.]+)% ([\d.]+)%(?: \/ ([\d.]+)%)?\)$/.exec(value);
  if (hsl) {
    const h = Number(hsl[1]);
    const s = Number(hsl[2]) / 100;
    const l = Number(hsl[3]) / 100;
    const a = s * Math.min(l, 1 - l);
    const channel = (n: number) => {
      const k = (n + h / 30) % 12;
      return 255 * (l - a * Math.max(-1, Math.min(k - 3, 9 - k, 1)));
    };
    return [channel(0), channel(8), channel(4), hsl[4] ? Number(hsl[4]) / 100 : 1];
  }
  throw new Error(`unsupported colour ${value}`);
}

// Dim replaces only what differs from Dark, and Dark only what differs from Light.
const BLOCKS: Record<Theme, string[]> = {
  light: [block(tokensCss, ":root")],
  dark: [block(tokensCss, ':root[data-theme="dark"]'), block(tokensCss, ":root")],
  dim: [block(tokensCss, ':root[data-theme="dark"][data-preset="dim"]'), block(tokensCss, ':root[data-theme="dark"]'), block(tokensCss, ":root")],
};

function token(theme: Theme, name: string): Rgba {
  for (const text of BLOCKS[theme]) {
    const value = new RegExp(`${name}:\\s*([^;]+);`).exec(text)?.[1]?.trim();
    if (value !== undefined) return parse(value);
  }
  throw new Error(`${name} is not defined for ${theme}`);
}

const over = (top: Rgba, base: Rgba): Rgba => [0, 1, 2].map((i) => top[i]! * top[3] + base[i]! * (1 - top[3])).concat(1) as Rgba;

function luminance(c: Rgba): number {
  const [r, g, b] = c.slice(0, 3).map((x) => {
    const v = x / 255;
    return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
  }) as [number, number, number];
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function ratio(a: Rgba, b: Rgba): number {
  const [hi, lo] = [luminance(a), luminance(b)].sort((x, y) => y - x) as [number, number];
  return (hi + 0.05) / (lo + 0.05);
}

/** What the card paints: `color-mix(in srgb, var(<token>) <share>%, transparent)`, premultiplied. */
const CARD_TINT = matched(
  declaration(block(readFileSync(join(process.cwd(), "src/features/thread/styles/thread-markdown.css"), "utf8"), ".code-card"), "background"),
  /^color-mix\(in srgb, var\((--[A-Za-z-]+)\) ([\d.]+)%, transparent\)$/,
  "the code card's background",
);
/** The one surface a highlighted block also appears on besides the page: a question card's tint. */
const QUESTION_CARD = matched(
  declaration(block(styles("thread-home.css"), ".question-card"), "background"),
  /^var\((--[A-Za-z-]+)\)$/,
  "the question card's background",
);

/** The card's own surface: its translucent tint composited over what the card sits on. */
const tintOver = (theme: Theme, base: Rgba): Rgba => {
  const text = token(theme, CARD_TINT[1]!);
  return over([text[0], text[1], text[2], text[3] * (Number(CARD_TINT[2]) / 100)], base);
};

const HOSTS: { name: string; surface: (theme: Theme) => Rgba }[] = [
  { name: "the thread background", surface: (theme) => token(theme, "--color-background") },
  { name: "a dialog surface", surface: (theme) => token(theme, "--color-surface") },
  { name: "a question card", surface: (theme) => over(token(theme, QUESTION_CARD[1]!), token(theme, "--color-background")) },
];

describe("code comment contrast on the composited code card", () => {
  it("reads the card's tint from the stylesheet instead of assuming a solid swatch", () => {
    expect(Number(CARD_TINT[2])).toBeGreaterThan(0);
    expect(Number(CARD_TINT[2])).toBeLessThan(10);
    expect(CARD_TINT[1]).toBe("--color-text");
    expect(QUESTION_CARD[1]).toBe("--color-warnSoft");
  });

  for (const theme of ["light", "dark", "dim"] as const) {
    for (const host of HOSTS) {
      it(`keeps a comment at ${MIN}:1 or more in ${theme}, on ${host.name}`, () => {
        const base = host.surface(theme);
        const surface = tintOver(theme, base);
        // The card is translucent, so its surface is not the page it sits on: a test that
        // measured the raw swatch would report a different pair.
        expect(surface.slice(0, 3), `the card tint is composited over ${host.name}`).not.toEqual(base.slice(0, 3));
        const value = ratio(token(theme, "--code-comment"), surface);
        expect(value, `${theme} comment on ${host.name} is ${value.toFixed(3)}:1`).toBeGreaterThanOrEqual(MIN);
      });
    }
  }

  it("keeps the comment quieter than the code around it in every theme", () => {
    for (const theme of ["light", "dark", "dim"] as const) {
      // Not a hex: a comment repainted in the body's colour would pass contrast and lose its
      // place in the syntax, so the two roles must stay visibly apart.
      const apart = ratio(token(theme, "--code-comment"), token(theme, "--code-text"));
      expect(apart, `${theme} comment against the code body is ${apart.toFixed(2)}:1`).toBeGreaterThanOrEqual(2);
    }
  });

  it("measures a known pair, and fails for the colour the token replaced", () => {
    expect(ratio([0, 0, 0, 1], [255, 255, 255, 1])).toBeCloseTo(21, 5);
    // Light's comment was #8a8a8a, 3.22:1 on this card, which is what issue #2406 measured.
    expect(ratio(parse("#8a8a8a"), tintOver("light", token("light", "--color-background")))).toBeLessThan(MIN);
  });
});
