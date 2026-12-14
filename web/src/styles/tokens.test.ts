// @vitest-environment node
import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";
import { describe, expect, it } from "vitest";
import { MOTION } from "../lib/motion";

const dir = join(process.cwd(), "src/styles");
const files = readdirSync(dir).filter((name) => name.endsWith(".css"));
const css = Object.fromEntries(files.map((name) => [name, readFileSync(join(dir, name), "utf8")]));

const srcDir = join(process.cwd(), "src");

function stylesheets(folder: string): string[] {
  return readdirSync(folder, { withFileTypes: true }).flatMap((entry) => {
    const path = join(folder, entry.name);
    if (entry.isDirectory()) return stylesheets(path);
    return entry.isFile() && entry.name.endsWith(".css") ? [path] : [];
  });
}

// Every stylesheet under src, so CSS imported by feature modules is checked too. Keys are paths from src.
const allCss = Object.fromEntries(stylesheets(srcDir).map((path) => [
  relative(srcDir, path).replaceAll("\\", "/"), readFileSync(path, "utf8"),
]));

// Sizes and radii the internal designs use; 10.5, 13.5, 14.5 and 15 and the 5–20 radii come from their source.
const SCALE = new Set(["10", "10.5", "11", "11.5", "12", "12.5", "13", "13.5", "14", "14.5", "15", "16", "18", "20", "22", "26", "30", "36"]);
const RADII = new Set(["2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "16", "20", "999"]);

/**
 * Badge glyphs drawn below the 11px floor, by selector. They are decorative letters inside a
 * fixed-size badge, not reading text; everything that reads as text stays on the scale.
 */
const GLYPH_SIZES: Record<string, string> = {
  ".pull-av": "avatar initials, 20 px circle",
  ".welcome-avatar": "project letter tile, 18 px",
  ".set-mark": "project letter tile, 18 px",
  ".ac-avs": "account initial in the sidebar footer, 22 px circle",
};

/** The font-size declarations the scale applies to: those outside the allow-listed glyph selectors. */
function textFontSizes(text: string): string {
  const bare = text.replace(/\/\*[\s\S]*?\*\//g, "");
  return Array.from(bare.matchAll(/([^{}]+)\{([^{}]*)\}/g))
    .filter(([, selector = ""]) => !selector.split(",").every((part) => part.trim() in GLYPH_SIZES))
    .map(([, , body = ""]) => body)
    .join("\n");
}

function violations(text: string, pattern: RegExp, allowed: Set<string>, name: string): string[] {
  return Array.from(text.matchAll(pattern), ([declaration, value]) =>
    value !== undefined && allowed.has(value) ? null : `${name}: ${declaration}`,
  ).filter((violation): violation is string => violation !== null);
}

/** Every pixel value in a border-radius, so a shorthand or a "/" form cannot hide an off-set corner. */
function radiusViolations(text: string, name: string): string[] {
  return Array.from(text.matchAll(/border-radius:\s*([^;{}]+)/g)).flatMap(([, value]) =>
    violations(value ?? "", /([\d.]+)px/g, RADII, name),
  );
}

describe("design tokens", () => {
  it("keeps literal colours in the token owner only", () => {
    for (const [name, text] of Object.entries(css)) {
      if (name === "tokens.css") continue;
      expect(text.match(/#[0-9a-f]{3,8}\b/gi), name).toBeNull();
    }
  });

  it("keeps the faint step off text: it colours icons, separators and disabled controls only", () => {
    // --color-faint is under 4.5:1 as text in Light and Dark, so a rule may set `color` to it only when the rule
    // paints an icon (a direct svg or an icon button), a "/" separator, a dimmed icon button or a disabled control
    // (WCAG exempts inactive components). Text, placeholders and the text inside a search field use --color-muted.
    const allowed = /^(?:.*> svg|.*\.icon-btn|\.crumb-slash|\.tbi\[data-dim\]|.*:disabled)$/;
    const offenders: string[] = [];
    for (const [name, raw] of Object.entries(allCss)) {
      if (name.endsWith("tokens.css")) continue;
      const text = raw.replace(/\/\*[\s\S]*?\*\//g, "");
      for (const [, selector = "", body = ""] of text.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
        if (!/(?<![-\w])color:\s*[^;]*--color-faint/.test(body)) continue;
        if (selector.split(",").every((part) => allowed.test(part.trim()))) continue;
        offenders.push(`${name}: ${selector.trim().replace(/\s+/g, " ")}`);
      }
    }
    expect(offenders, "text must use var(--color-muted); --color-faint is for icons, separators and disabled controls (it is under 4.5:1 as text). Fix the rule, or allow it here only if it paints an icon").toEqual([]);
  });

  it("keeps the faint step out of inline text styles", () => {
    // Chart series fills are not text. Any other TSX file naming the token needs the same review as a stylesheet rule.
    const fills = new Set(["features/usage/UsageView.tsx"]);
    const tsx = (folder: string): string[] => readdirSync(folder, { withFileTypes: true }).flatMap((entry) => {
      const path = join(folder, entry.name);
      return entry.isDirectory() ? tsx(path) : /\.tsx$/.test(entry.name) ? [path] : [];
    });
    const offenders = tsx(srcDir)
      .map((path) => relative(srcDir, path).replaceAll("\\", "/"))
      .filter((name) => !fills.has(name) && readFileSync(join(srcDir, name), "utf8").includes("--color-faint"));
    expect(offenders, "inline text must use var(--color-muted), not var(--color-faint)").toEqual([]);
  });

  it("flags a text rule that uses the faint step", () => {
    const bad = ".note { color: color-mix(in srgb, var(--color-faint) 80%, transparent); }";
    expect(/(?<![-\w])color:\s*[^;]*--color-faint/.test(bad)).toBe(true);
    expect(/(?<![-\w])color:\s*[^;]*--color-faint/.test(".x { border-color: var(--color-faint); }")).toBe(false);
  });

  it("keeps font sizes on the type scale", () => {
    for (const [name, text] of Object.entries(allCss)) {
      expect(violations(textFontSizes(text), /font-size:\s*([\d.]+)px/g, SCALE, name)).toEqual([]);
      expect(violations(text, /--(?:text-[a-z]+|control-fs(?:-sm)?|button-fs):\s*([\d.]+)px/g, SCALE, name)).toEqual([]);
    }
  });

  it("allows a size under 11px only on a named badge glyph, with its reason", () => {
    for (const [selector, reason] of Object.entries(GLYPH_SIZES)) expect(reason, selector).not.toBe("");
    const css = (selector: string) => `${selector} { font-size: 9px; }`;
    expect(violations(textFontSizes(css(".pull-av")), /font-size:\s*([\d.]+)px/g, SCALE, "x")).toEqual([]);
    expect(violations(textFontSizes(css(".caption, .pull-av")), /font-size:\s*([\d.]+)px/g, SCALE, "x")).toEqual(["x: font-size: 9px"]);
    expect(violations(textFontSizes(css(".some-label")), /font-size:\s*([\d.]+)px/g, SCALE, "x")).toEqual(["x: font-size: 9px"]);
  });

  it("keeps every glyph exception in use", () => {
    const all = Object.values(allCss).join("\n");
    for (const selector of Object.keys(GLYPH_SIZES)) expect(all, selector).toContain(`${selector} {`);
  });

  it("keeps corners on the radius set", () => {
    for (const [name, text] of Object.entries(allCss)) {
      expect(radiusViolations(text, name)).toEqual([]);
    }
  });

  it("reports off-scale values in feature stylesheets", () => {
    const name = "features/settings/ScheduledTasks.css";
    expect(Object.keys(allCss)).toContain(name);
    const text = ".example { font-size: 17px; border-radius: var(--radius-sm) 15px / 0 50%; }";
    expect(violations(text, /font-size:\s*([\d.]+)px/g, SCALE, name)).toEqual([
      `${name}: font-size: 17px`,
    ]);
    expect(radiusViolations(text, name)).toEqual([`${name}: 15px`]);
  });

  it("mirrors the motion durations in the timers and keeps the panel tokens on them", () => {
    const tokens = css["tokens.css"] ?? "";
    const ms = (name: string) => Number(new RegExp(`--${name}: calc\\((\\d+)ms`).exec(tokens)?.[1]);
    expect(MOTION).toEqual({ fast: ms("m-fast"), baseOut: ms("m-base-out"), slow: ms("m-slow"), slowOut: ms("m-slow-out"), wait: ms("m-wait") });
    expect(tokens).toContain("--ease-drawer: var(--m-out);");
    expect(tokens).toContain("--panel-duration: var(--m-slow);");
  });

  it("runs one loop only: the spinner, 900ms linear", () => {
    const loops = Object.entries(allCss)
      .filter(([name]) => !name.startsWith("features/crew/") && !name.startsWith("features/thread/crew/") && !name.startsWith("components/crew/"))
      .flatMap(([, text]) => text.match(/animation:[^;]*\binfinite\b[^;]*;/g) ?? []);
    expect(loops).toEqual(["animation: spin 900ms linear infinite;"]);
  });

  it("keeps the hold-to-quit fill linear under reduced motion", () => {
    const shell = allCss["app/shell/styles/shell-chrome.css"] ?? "";
    expect(shell).toMatch(/\.quit-progress-fill\s*\{[^}]*transform:\s*scaleX\(0\);[^}]*transform-origin:\s*0 50%;[^}]*transition:\s*transform var\(--m-fast\) var\(--m-out\);/s);
    expect(shell).toMatch(/\.quit-progress\[data-holding\] \.quit-progress-fill\s*\{\s*transform:\s*scaleX\(1\);\s*transition:\s*transform var\(--hold-ms\) linear;/);
    const reduced = shell.slice(shell.indexOf("@media (prefers-reduced-motion: reduce)", shell.indexOf(".quit-progress")));
    expect(reduced).toContain("transition-property: transform !important;");
    expect(reduced).toContain("transition-timing-function: linear !important;");
  });
});

describe("control radii (Orbyn Components)", () => {
  const block = (text: string, selector: string) => new RegExp(`(?:^|\\n)${selector.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")}\\s*\\{([^}]*)\\}`).exec(text)?.[1] ?? "";

  it("gives buttons 9px, every segmented control 10px with 7px segments, menus 12px and fields 10px", () => {
    expect(block(allCss["styles/base.css"]!, ".btn")).toContain("border-radius: var(--radius-9)");
    expect(block(allCss["styles/pages.css"]!, ".segmented")).toContain("border-radius: var(--radius-10)");
    expect(block(allCss["styles/pages.css"]!, ".segmented button")).toContain("border-radius: var(--radius-7)");
    expect(block(allCss["styles/pages.css"]!, ".segment")).toContain("border-radius: var(--radius-10)");
    expect(block(allCss["styles/pages.css"]!, ".segment button")).toContain("border-radius: var(--radius-7)");
    expect(block(allCss["styles/model-picker.css"]!, ".access-segment")).toContain("border-radius: var(--radius-10)");
    expect(block(allCss["styles/model-picker.css"]!, ".access-segment button")).toContain("border-radius: var(--radius-7)");
    expect(block(allCss["app/shell/styles/shell-chrome.css"]!, ".route-tabs button")).toContain("border-radius: var(--radius-md)");
    expect(block(allCss["product/ui/styles/fields-dialogs.css"]!, ".menu")).toContain("border-radius: var(--radius-lg)");
  });

  it("escapes a selector's backslash and plus before matching its block", () => {
    // The #849 case: a class that leaves a backslash unescaped reads "\b" as a word boundary, and one
    // that leaves "+" alone reads it as a quantifier, so neither block below is found.
    expect(block("\n.a\\b {\n  color: red;\n}\n", ".a\\b")).toContain("color: red");
    expect(block("\n.a+b {\n  gap: 1px;\n}\n", ".a+b")).toContain("gap: 1px");
  });

  it("has no settings-only radius override for them", () => {
    const settings = [
      "features/settings/styles/design-layout.css",
      "features/settings/styles/design-controls.css",
      "features/settings/styles/design-sections.css",
      "features/settings/styles/design-pages.css",
    ].map((file) => allCss[file] ?? "").join("\n");
    expect(settings).not.toMatch(/\.segmented[^{]*\{[^}]*border-radius/);
    expect(settings).not.toMatch(/\.btn[^{]*\{[^}]*border-radius/);
    const pagesAll = [
      "features/settings/styles/settings-page.css",
      "styles/pages.css",
      "features/settings/styles/settings-extras.css",
    ].map((file) => allCss[file] ?? "").join("\n");
    expect(pagesAll).not.toMatch(/\.settings-(?:main|scope) \.btn\s*\{[^}]*border-radius/);
  });
});

describe("native-tokens.json visual sync", () => {
  const tokensCss = css["tokens.css"] ?? "";
  const baseCss = css["base.css"] ?? "";

  function themeBlock(selector: string): string {
    const start = tokensCss.indexOf(`${selector} {`);
    expect(start, selector).toBeGreaterThanOrEqual(0);
    return tokensCss.slice(start, tokensCss.indexOf("\n}", start));
  }

  function normalizeColor(raw: string): string {
    const trimmed = raw.trim().toLowerCase();
    const modern = /^rgb\(\s*(\d+)\s+(\d+)\s+(\d+)\s*\/\s*([\d.]+)%\s*\)$/.exec(trimmed);
    if (modern) {
      const alpha = Number((Number(modern[4]) / 100).toFixed(4));
      return `rgba(${modern[1]},${modern[2]},${modern[3]},${alpha})`;
    }
    const legacy = /^rgba\(\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)\s*,\s*([\d.]+)\s*\)$/.exec(trimmed);
    if (legacy) {
      const alpha = Number(Number(legacy[4]).toFixed(4));
      return `rgba(${legacy[1]},${legacy[2]},${legacy[3]},${alpha})`;
    }
    return trimmed.replace(/\s+/g, " ");
  }

  function readToken(blockText: string, name: string): string {
    const match = new RegExp(`${name}:\\s*([^;]+);`).exec(blockText);
    expect(match, `${name} missing`).not.toBeNull();
    return match![1]!.trim();
  }

  const EXPECTED: Record<"light" | "dark" | "dim", { selector: string; tokens: Record<string, string> }> = {
    light: {
      selector: ":root",
      tokens: {
        "--color-sidebar": "#f6f6f6",
        "--color-background": "#ffffff",
        "--color-sunken": "rgba(0, 0, 0, 0.035)",
        "--surface-popover": "rgba(255, 255, 255, 0.94)",
        "--color-selected": "rgba(0, 0, 0, 0.065)",
        "--color-hover": "rgba(0, 0, 0, 0.045)",
        "--color-border": "rgba(0, 0, 0, 0.07)",
        "--color-borderStrong": "rgba(0, 0, 0, 0.12)",
        "--color-text": "rgba(0, 0, 0, 0.92)",
        "--color-textSoft": "rgba(0, 0, 0, 0.74)",
        "--color-muted": "rgba(0, 0, 0, 0.60)",
        "--color-faint": "rgba(0, 0, 0, 0.44)",
        "--color-primary": "#111111",
        "--color-onAccent": "#ffffff",
        "--color-blue": "#1d4ed8",
        "--color-blueSoft": "rgba(59, 130, 246, 0.09)",
        "--color-blueBorder": "rgba(29, 78, 216, 0.24)",
        "--color-green": "#046c4e",
        "--color-greenSoft": "rgba(16, 185, 129, 0.09)",
        "--color-greenBorder": "rgba(4, 108, 78, 0.24)",
        "--color-warnText": "#8f5004",
        "--color-warnSoft": "rgba(245, 158, 11, 0.07)",
        "--color-warnBorder": "rgba(217, 119, 6, 0.32)",
        "--color-danger": "#c22020",
        "--color-dangerSoft": "rgba(239, 68, 68, 0.07)",
        "--color-dangerBorder": "rgba(194, 32, 32, 0.28)",
        "--color-purple": "#7c3aed",
        "--color-purpleSoft": "rgba(124, 58, 237, 0.10)",
        "--role-chief": "#f59e0b",
        "--role-builder": "#2563eb",
        "--role-reviewer": "#059669",
        "--role-researcher": "#7c3aed",
        "--shadow-popover": "0 10px 28px rgba(0, 0, 0, 0.10), 0 1px 3px rgba(0, 0, 0, 0.06)",
        "--shadow-sheet": "0 18px 44px rgba(0, 0, 0, 0.13), 0 2px 6px rgba(0, 0, 0, 0.06)",
        "--shadow-card": "0 1px 2px rgba(0, 0, 0, 0.04)",
      },
    },
    dark: {
      selector: ':root[data-theme="dark"]',
      tokens: {
        "--color-sidebar": "#000000",
        "--color-background": "#0a0a0a",
        "--color-sunken": "rgba(255, 255, 255, 0.05)",
        "--surface-popover": "rgba(20, 20, 22, 0.94)",
        "--color-selected": "rgba(255, 255, 255, 0.085)",
        "--color-hover": "rgba(255, 255, 255, 0.06)",
        "--color-border": "rgba(255, 255, 255, 0.075)",
        "--color-borderStrong": "rgba(255, 255, 255, 0.14)",
        "--color-text": "rgba(255, 255, 255, 0.94)",
        "--color-textSoft": "rgba(255, 255, 255, 0.74)",
        "--color-muted": "rgba(255, 255, 255, 0.58)",
        "--color-faint": "rgba(255, 255, 255, 0.42)",
        "--color-primary": "#ffffff",
        "--color-onAccent": "#000000",
        "--color-blue": "#60a5fa",
        "--color-blueSoft": "rgba(59, 130, 246, 0.13)",
        "--color-blueBorder": "rgba(96, 165, 250, 0.32)",
        "--color-green": "#34d399",
        "--color-greenSoft": "rgba(16, 185, 129, 0.12)",
        "--color-greenBorder": "rgba(52, 211, 153, 0.28)",
        "--color-warnText": "#fbbf24",
        "--color-warnSoft": "rgba(245, 158, 11, 0.08)",
        "--color-warnBorder": "rgba(251, 191, 36, 0.30)",
        "--color-danger": "#f05252",
        "--color-dangerSoft": "rgba(239, 68, 68, 0.10)",
        "--color-dangerBorder": "rgba(240, 82, 82, 0.34)",
        "--color-purple": "#a78bfa",
        "--color-purpleSoft": "rgba(139, 92, 246, 0.14)",
        "--role-chief": "#fbbf24",
        "--role-builder": "#3b82f6",
        "--role-reviewer": "#10b981",
        "--role-researcher": "#8b5cf6",
        "--shadow-popover": "0 12px 32px rgba(0, 0, 0, 0.62), 0 0 0 1px rgba(255, 255, 255, 0.06)",
        "--shadow-sheet": "0 22px 48px rgba(0, 0, 0, 0.72), 0 0 0 1px rgba(255, 255, 255, 0.07)",
        "--shadow-card": "0 0 0 1px rgba(255, 255, 255, 0.05)",
      },
    },
    dim: {
      selector: ':root[data-theme="dark"][data-preset="dim"]',
      tokens: {
        "--color-sidebar": "#101010",
        "--color-background": "#161616",
        "--color-sunken": "rgba(255, 255, 255, 0.04)",
        "--surface-popover": "rgba(28, 28, 32, 0.95)",
        "--color-selected": "rgba(255, 255, 255, 0.08)",
        "--color-hover": "rgba(255, 255, 255, 0.055)",
        "--color-border": "rgba(255, 255, 255, 0.08)",
        "--color-borderStrong": "rgba(255, 255, 255, 0.14)",
        "--color-text": "rgba(255, 255, 255, 0.92)",
        "--color-textSoft": "rgba(255, 255, 255, 0.78)",
        "--color-muted": "rgba(255, 255, 255, 0.64)",
        "--color-faint": "rgba(255, 255, 255, 0.48)",
        "--color-primary": "#f2f2f2",
        "--color-onAccent": "#101010",
        "--color-blue": "#93c5fd",
        "--color-blueSoft": "rgba(59, 130, 246, 0.13)",
        "--color-blueBorder": "rgba(147, 197, 253, 0.32)",
        "--color-green": "#6ee7b7",
        "--color-greenSoft": "rgba(16, 185, 129, 0.12)",
        "--color-greenBorder": "rgba(110, 231, 183, 0.28)",
        "--color-warnText": "#eab34b",
        "--color-warnSoft": "rgba(219, 162, 36, 0.10)",
        "--color-warnBorder": "rgba(217, 165, 59, 0.32)",
        "--color-danger": "#f16860",
        "--color-dangerSoft": "rgba(222, 68, 59, 0.14)",
        "--color-dangerBorder": "rgba(248, 113, 113, 0.32)",
        "--color-purple": "#c4b5fd",
        "--color-purpleSoft": "rgba(139, 92, 246, 0.14)",
        "--role-chief": "#fbbf24",
        "--role-builder": "#3b82f6",
        "--role-reviewer": "#10b981",
        "--role-researcher": "#8b5cf6",
        "--shadow-popover": "0 12px 30px rgba(0, 0, 0, 0.48), 0 0 0 1px rgba(255, 255, 255, 0.06)",
        "--shadow-sheet": "0 20px 44px rgba(0, 0, 0, 0.56), 0 0 0 1px rgba(255, 255, 255, 0.07)",
        "--shadow-card": "0 0 0 1px rgba(255, 255, 255, 0.05)",
      },
    },
  };

  for (const [theme, { selector, tokens }] of Object.entries(EXPECTED)) {
    it(`matches canonical native-tokens.json values in ${theme}`, () => {
      const blockText = themeBlock(selector);
      for (const [name, expected] of Object.entries(tokens)) {
        expect(normalizeColor(readToken(blockText, name)), `${theme} ${name}`).toBe(normalizeColor(expected));
      }
    });
  }

  it("leads font stacks with Geist and JetBrains Mono and disables mono ligatures", () => {
    const root = themeBlock(":root");
    expect(readToken(root, "--font-sans")).toMatch(/^"Geist",/);
    expect(readToken(root, "--font-mono")).toMatch(/^"JetBrains Mono",/);
    expect(readToken(root, "--m-reduce-duration")).toBe("120ms");
    expect(readToken(root, "--m-reduce-easing")).toBe("linear");
    expect(baseCss).toMatch(/code,\s*pre,\s*kbd,\s*samp,\s*\.mono\s*\{[^}]*font-variant-ligatures:\s*none;/s);
    expect(baseCss).toMatch(/code,\s*pre,\s*kbd,\s*samp,\s*\.mono\s*\{[^}]*font-feature-settings:\s*"liga"\s*0,\s*"calt"\s*0;/s);
  });
});
