// @vitest-environment node
import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";
import { describe, expect, it } from "vitest";
import { MOTION } from "../lib/motion";
import { displayColour, isColour } from "./themes";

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

// orbyn-designs #1148, Pass 644, kit/engineering/point_chat.css at 712e8a32 (app #5430).
const POINT_CHAT = "features/point-chat/pointChat.css";
const pointChatSizes = [
  [".pc-card", "border-radius", "18px"],
  [".pc-card textarea", "font-size", "17px"],
] as const;

// Keep every other declaration in the usual scale checks, including compound selectors.
function checkPointChatSizes(text: string, name: string): string {
  if (name !== POINT_CHAT) return text;
  const bare = text.replace(/\/\*[\s\S]*?\*\//g, "");
  const seen: string[] = [];
  const remaining = bare.replace(/([^{}]+)\{([^{}]*)\}/g, (rule: string, selector: string, body: string) => {
    const size = pointChatSizes.find(([target]) => selector.trim() === target);
    if (!size) return rule;
    const [target, property, value] = size;
    const declarations = body.split(";").filter((part) => {
      const [key, actual] = part.split(":").map((token) => token.trim());
      if (key !== property) return true;
      expect(actual, target + " " + property).toBe(value);
      seen.push(target);
      return false;
    });
    return selector + "{" + declarations.join(";") + "}";
  });
  expect(seen.sort()).toEqual(pointChatSizes.map(([selector]) => selector));
  return remaining;
}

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

const FAINT_COLOR_ALLOWED = /^(?:.*> svg|.*\.icon-btn|\.crumb-slash|\.tbi\[data-dim\]|.*:disabled)$/;

/** Rules that colour text with `--color-faint` outside the allowed icon/separator/disabled selectors. */
function faintTextOffenders(raw: string, name: string): string[] {
  const offenders: string[] = [];
  const text = raw.replace(/\/\*[\s\S]*?\*\//g, "");
  for (const [, selector = "", body = ""] of text.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (!/(?<![-\w])color:\s*[^;]*--color-faint/.test(body)) continue;
    if (selector.split(",").every((part) => FAINT_COLOR_ALLOWED.test(part.trim()))) continue;
    offenders.push(`${name}: ${selector.trim().replace(/\s+/g, " ")}`);
  }
  return offenders;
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
    const offenders = Object.entries(allCss)
      .filter(([name]) => !name.endsWith("tokens.css"))
      .flatMap(([name, raw]) => faintTextOffenders(raw, name));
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
    expect(faintTextOffenders(bad, "x")).toEqual(["x: .note"]);
    expect(faintTextOffenders(".x { border-color: var(--color-faint); }", "x")).toEqual([]);
    expect(faintTextOffenders(".btn > svg { color: var(--color-faint); }", "x")).toEqual([]);
  });

  it("keeps font sizes on the type scale", () => {
    for (const [name, text] of Object.entries(allCss)) {
      expect(violations(textFontSizes(checkPointChatSizes(text, name)), /font-size:\s*([\d.]+)px/g, SCALE, name)).toEqual([]);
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
      expect(radiusViolations(checkPointChatSizes(text, name), name)).toEqual([]);
    }
  });

  it("keeps Point Chat sizes exclusive to their designed selectors and file", () => {
    const rules = ".pc-card { border-radius: 18px; } .pc-card textarea { font-size: 17px; }";
    const extra = ".pc-card, .other { border-radius: 18px; font-size: 17px; }";
    for (const [name, css] of [[POINT_CHAT, rules + extra], ["other.css", rules]] as const) {
      const checked = checkPointChatSizes(css, name);
      expect(radiusViolations(checked, name)).toEqual([name + ": 18px"]);
      expect(violations(textFontSizes(checked), /font-size:\s*([\d.]+)px/g, SCALE, name)).toEqual([name + ": font-size: 17px"]);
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
    expect(tokens).toContain("--spring-snappy: cubic-bezier(0.22, 1.12, 0.36, 1);");
    expect(tokens).toContain("--spring-drawer: cubic-bezier(0.2, 0.9, 0.25, 1);");
    expect(tokens).toContain("--spring-handoff: cubic-bezier(0.32, 0.72, 0, 1);");
    expect(tokens).toContain("--m-reduce: 120ms linear;");
  });

  it("runs one loop only: the spinner, 900ms linear", () => {
    const loops = Object.entries(allCss)
      .filter(([name]) => !name.startsWith("features/crew/") && !name.startsWith("features/thread/crew/"))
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

  it("gives buttons pill radius, every segmented control 10px with 7px segments, and menus 14px", () => {
    expect(block(allCss["styles/base.css"]!, ".btn")).toContain("border-radius: var(--radius-pill)");
    expect(block(allCss["styles/pages.css"]!, ".segmented")).toContain("border-radius: var(--radius-10)");
    expect(block(allCss["styles/pages.css"]!, ".segmented button")).toContain("border-radius: var(--radius-7)");
    expect(block(allCss["styles/pages.css"]!, ".segment")).toContain("border-radius: var(--radius-10)");
    expect(block(allCss["styles/pages.css"]!, ".segment button")).toContain("border-radius: var(--radius-7)");
    expect(block(allCss["styles/model-picker.css"]!, ".access-segment")).toContain("border-radius: var(--radius-10)");
    expect(block(allCss["styles/model-picker.css"]!, ".access-segment button")).toContain("border-radius: var(--radius-7)");
    expect(block(allCss["features/ide/ideMode.css"]!, ".ide-mode-switch")).toContain("border-radius: var(--radius-10)");
    expect(block(allCss["features/ide/ideMode.css"]!, ".ide-mode-switch .ide-mode-btn")).toContain("border-radius: var(--radius-7)");
    expect(block(allCss["app/shell/styles/shell-chrome.css"]!, ".route-tabs button")).toContain("border-radius: var(--radius-md)");
    expect(block(allCss["styles/base.css"]!, ".menu")).toContain("border-radius: var(--radius-14)");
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

  it("displayColour formats alpha 0 and near-1 values as valid colours accepted by isColour", () => {
    expect(displayColour("rgba(0, 0, 0, 0)")).toBe("rgba(0,0,0,0)");
    expect(isColour(displayColour("rgba(0, 0, 0, 0)"))).toBe(true);
    expect(displayColour("rgba(0, 0, 0, 0.0001)")).toBe("rgba(0,0,0,0)");
    expect(isColour(displayColour("rgba(0, 0, 0, 0.0001)"))).toBe(true);
    expect(displayColour("rgba(0, 0, 0, 0.9999)")).toBe("#000000");
    expect(isColour(displayColour("rgba(0, 0, 0, 0.9999)"))).toBe(true);
    expect(displayColour("rgb(0 0 0 / 3.5%)")).toBe("rgba(0,0,0,.035)");
    expect(isColour(displayColour("rgb(0 0 0 / 3.5%)"))).toBe(true);
  });
});
