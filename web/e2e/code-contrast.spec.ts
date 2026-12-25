import { expect, test } from "@playwright/test";

/**
 * The rendered half of the code comment contrast fix: read the colour the browser actually paints
 * on a real highlighted comment, read the background the card actually composites (its translucent
 * tint over the page), and require WCAG 2.2 SC 1.4.3's 4.5:1 between them.
 *
 * `codeComment.contrast.test.ts` checks the same pair from the stylesheets; this one proves the
 * stylesheet lands on screen that way, in all three themes.
 */

const MIN = 4.5;

// The three themes, in the shape the preference store takes (as in reading-layout.spec.ts).
const THEMES = [
  ["light", { theme: "light" }],
  ["dark", { theme: "dark", darkPreset: null }],
  ["dim", { theme: "dark", darkPreset: "dim" }],
] as const;

type Rgba = [number, number, number, number];

/** Reads `rgb()`, `rgba()` and `color(srgb ...)`, the forms a computed background can take. */
function parse(text: string): Rgba {
  const value = text.trim();
  const fn = /^(rgba?|color)\(([^)]*)\)$/i.exec(value);
  if (!fn) throw new Error(`unsupported colour ${value}`);
  const [main, alphaPart] = fn[2]!.split("/");
  const numbers = main!
    .trim()
    .replace(/^srgb\s+/i, "")
    .split(/[\s,]+/)
    .filter(Boolean)
    .map(Number);
  // `rgb()`/`rgba()` channels are 0..255 already; `color(srgb ...)` holds them as 0..1.
  const scale = fn[1]!.toLowerCase() === "color" ? 255 : 1;
  const alpha = alphaPart !== undefined ? Number(alphaPart.trim()) : numbers[3] ?? 1;
  const colour: Rgba = [numbers[0]! * scale, numbers[1]! * scale, numbers[2]! * scale, alpha];
  if (colour.some((channel) => !Number.isFinite(channel))) throw new Error(`could not read ${value}`);
  return colour;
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

/** Backgrounds from the page down to the element, composited over the canvas. */
function paint(layers: string[]): Rgba {
  // Layers arrive from the element outward, so the canvas goes underneath the outermost one.
  return [...layers].reverse().reduce<Rgba>((base, layer) => over(parse(layer), base), [255, 255, 255, 1]);
}

for (const [name, prefs] of THEMES) {
  test(`${name}: a highlighted comment clears ${MIN}:1 on its composited code card`, async ({ page }) => {
    await page.addInitScript((stored) => localStorage.setItem("orbyn.prefs.v1", JSON.stringify(stored)), prefs);
    await page.goto("/__mock/scenario/default?to=/%23/threads/t-done");

    // The mock's rust sample opens with a comment, so this is a real token span the highlighter painted.
    const comment = page.locator(".code-card code span[style]").filter({ hasText: "// Replay first" }).first();
    await expect(comment, `${name} draws a comment span`).toBeVisible();
    await expect(comment).toHaveAttribute("style", /color/);

    const measured = await comment.evaluate((element) => {
      const card = element.closest(".code-card");
      if (!card) throw new Error("the comment is not inside a code card");
      const behind: string[] = [];
      for (let node = card.parentElement; node; node = node.parentElement) behind.push(getComputedStyle(node).backgroundColor);
      const toCard: string[] = [];
      for (let node: Element | null = card; node; node = node.parentElement) toCard.push(getComputedStyle(node).backgroundColor);
      return {
        colour: getComputedStyle(element).color,
        body: getComputedStyle(card.querySelector("pre") ?? card).color,
        toCard,
        behind,
      };
    });

    const surface = paint(measured.toCard);
    const withoutCard = paint(measured.behind);
    // The card paints a translucent tint, so its surface is the page plus that tint: if the card's
    // own background ever goes transparent, this pair stops being the one on screen and the check says so.
    expect(surface.slice(0, 3), `${name} composites the card over its page`).not.toEqual(withoutCard.slice(0, 3));

    const colour = parse(measured.colour);
    const value = ratio(colour, surface);
    expect(value, `${name} comment ${measured.colour} on rgb(${surface.slice(0, 3).map((x) => x.toFixed(1)).join(", ")}) is ${value.toFixed(3)}:1`).toBeGreaterThanOrEqual(MIN);
    // Still recognisably a comment: quieter than the code body, not repainted as body text.
    expect(ratio(colour, parse(measured.body)), `${name} comment against the code body`).toBeGreaterThanOrEqual(2);
  });
}
