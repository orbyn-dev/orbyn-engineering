#!/usr/bin/env node
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const stripComments = (css) => css.replace(/\/\*[\s\S]*?\*\//g, "");

/** Extract top-level CSS blocks (skipping nested @-rules like @media). */
function parseTopLevelBlocks(css) {
  const clean = stripComments(css);
  const blocks = [];
  let i = 0;
  const n = clean.length;
  while (i < n) {
    while (i < n && /\s/.test(clean[i])) i += 1;
    if (i >= n) break;
    const start = i;
    while (i < n && clean[i] !== "{") i += 1;
    if (i >= n) break;
    const selector = clean.slice(start, i).trim();
    i += 1; // skip '{'
    const bodyStart = i;
    let depth = 1;
    while (i < n && depth > 0) {
      if (clean[i] === "{") depth += 1;
      else if (clean[i] === "}") depth -= 1;
      i += 1;
    }
    const body = clean.slice(bodyStart, i - 1);
    if (!selector.startsWith("@")) {
      blocks.push({ selector, body });
    }
  }
  return blocks;
}

function parseCustomProps(body) {
  const props = {};
  for (const decl of body.split(";")) {
    const colon = decl.indexOf(":");
    if (colon === -1) continue;
    const name = decl.slice(0, colon).trim();
    const value = decl.slice(colon + 1).trim();
    if (name.startsWith("--") && value !== "") {
      props[name] = value;
    }
  }
  return props;
}

function resolveVars(rawVars) {
  const resolved = {};
  const resolveOne = (name, seen = new Set()) => {
    if (name in resolved) return resolved[name];
    if (seen.has(name) || !(name in rawVars)) return undefined;
    seen.add(name);
    const replaced = rawVars[name].replace(/var\(\s*(--[a-zA-Z0-9_-]+)(?:\s*,\s*([^)]+))?\s*\)/g, (_, ref, fallback) => {
      const target = resolveOne(ref, new Set(seen));
      if (target !== undefined) return target;
      return fallback ? fallback.trim() : "";
    });
    resolved[name] = replaced.trim();
    return resolved[name];
  };
  for (const key of Object.keys(rawVars)) {
    resolveOne(key);
  }
  return resolved;
}

const clamp = (value, min, max) => Math.min(max, Math.max(min, value));
const toHexByte = (value) => Math.round(clamp(value, 0, 255)).toString(16).padStart(2, "0");

function parseAlpha(raw) {
  if (raw === undefined) return 1;
  const trimmed = raw.trim();
  if (trimmed.endsWith("%")) return clamp(Number.parseFloat(trimmed) / 100, 0, 1);
  return clamp(Number.parseFloat(trimmed), 0, 1);
}

function hslToRgb(h, s, l) {
  const hue = (((h % 360) + 360) % 360) / 360;
  const sat = clamp(s, 0, 100) / 100;
  const light = clamp(l, 0, 100) / 100;
  if (sat === 0) {
    const v = Math.round(light * 255);
    return [v, v, v];
  }
  const q = light < 0.5 ? light * (1 + sat) : light + sat - light * sat;
  const p = 2 * light - q;
  const channel = (t) => {
    let x = t;
    if (x < 0) x += 1;
    if (x > 1) x -= 1;
    if (x < 1 / 6) return p + (q - p) * 6 * x;
    if (x < 1 / 2) return q;
    if (x < 2 / 3) return p + (q - p) * (2 / 3 - x) * 6;
    return p;
  };
  return [channel(hue + 1 / 3) * 255, channel(hue) * 255, channel(hue - 1 / 3) * 255];
}

function cssColorToHex(input) {
  const value = input.trim().toLowerCase();
  if (value === "transparent") return "#00000000";
  if (/^#[0-9a-f]{6}$/.test(value) || /^#[0-9a-f]{8}$/.test(value)) return value;
  if (/^#[0-9a-f]{3}$/.test(value)) {
    return `#${value[1]}${value[1]}${value[2]}${value[2]}${value[3]}${value[3]}`;
  }
  if (/^#[0-9a-f]{4}$/.test(value)) {
    return `#${value[1]}${value[1]}${value[2]}${value[2]}${value[3]}${value[3]}${value[4]}${value[4]}`;
  }
  const rgbMatch = /^rgba?\(\s*([0-9.]+%?)\s*[,\s]\s*([0-9.]+%?)\s*[,\s]\s*([0-9.]+%?)(?:\s*[/,]\s*([0-9.]+%?))?\s*\)$/.exec(value);
  if (rgbMatch) {
    const parseChannel = (part) => (part.endsWith("%") ? (Number.parseFloat(part) / 100) * 255 : Number.parseFloat(part));
    const r = toHexByte(parseChannel(rgbMatch[1]));
    const g = toHexByte(parseChannel(rgbMatch[2]));
    const b = toHexByte(parseChannel(rgbMatch[3]));
    const a = parseAlpha(rgbMatch[4]);
    return a < 1 ? `#${r}${g}${b}${toHexByte(a * 255)}` : `#${r}${g}${b}`;
  }
  const hslMatch = /^hsla?\(\s*([0-9.]+)(?:deg)?\s*[,\s]\s*([0-9.]+)%\s*[,\s]\s*([0-9.]+)%(?:\s*[/,]\s*([0-9.]+%?))?\s*\)$/.exec(value);
  if (hslMatch) {
    const [r, g, b] = hslToRgb(Number.parseFloat(hslMatch[1]), Number.parseFloat(hslMatch[2]), Number.parseFloat(hslMatch[3]));
    const a = parseAlpha(hslMatch[4]);
    const hex = `#${toHexByte(r)}${toHexByte(g)}${toHexByte(b)}`;
    return a < 1 ? `${hex}${toHexByte(a * 255)}` : hex;
  }
  throw new Error(`Unsupported CSS color value: ${input}`);
}

function buildTheme(name, type, vars) {
  const color = (...keys) => {
    for (const key of keys) {
      if (vars[key] !== undefined && vars[key] !== "") {
        return cssColorToHex(vars[key]);
      }
    }
    throw new Error(`Missing required CSS token(s): ${keys.join(", ")}`);
  };

  return {
    $schema: "vscode://schemas/color-theme",
    name,
    type,
    colors: {
      focusBorder: color("--color-focus"),
      foreground: color("--color-text"),
      descriptionForeground: color("--color-muted"),
      errorForeground: color("--color-danger"),
      "widget.shadow": color("--color-panelShadow"),

      "editor.background": color("--color-background"),
      "editor.foreground": color("--code-text", "--color-text"),
      "editor.lineHighlightBackground": color("--color-rowHover"),
      "editor.selectionBackground": color("--color-selected"),
      "editor.inactiveSelectionBackground": color("--color-hover"),
      "editorCursor.foreground": color("--color-primary"),
      "editorLineNumber.foreground": color("--color-faint"),
      "editorLineNumber.activeForeground": color("--color-text"),
      "editorIndentGuide.background1": color("--color-border"),
      "editorIndentGuide.activeBackground1": color("--color-borderStrong"),
      "editorWidget.background": color("--color-surface"),
      "editorWidget.border": color("--color-borderStrong"),
      "editorError.foreground": color("--color-danger"),
      "editorWarning.foreground": color("--color-warn"),
      "editorInfo.foreground": color("--color-info"),
      "diffEditor.insertedTextBackground": color("--color-diffAdd"),
      "diffEditor.removedTextBackground": color("--color-diffDel"),

      "sideBar.background": color("--color-sidebar"),
      "sideBar.foreground": color("--color-textSoft"),
      "sideBar.border": color("--color-border"),
      "sideBarTitle.foreground": color("--color-text"),
      "sideBarSectionHeader.background": color("--color-sidebar"),
      "sideBarSectionHeader.foreground": color("--color-muted"),

      "activityBar.background": color("--color-sidebar"),
      "activityBar.foreground": color("--color-text"),
      "activityBar.inactiveForeground": color("--color-muted"),
      "activityBar.border": color("--color-border"),
      "activityBarBadge.background": color("--color-primary"),
      "activityBarBadge.foreground": color("--color-onAccent"),

      "titleBar.activeBackground": color("--color-sidebar"),
      "titleBar.activeForeground": color("--color-text"),
      "titleBar.inactiveBackground": color("--color-sidebar"),
      "titleBar.inactiveForeground": color("--color-muted"),
      "titleBar.border": color("--color-border"),

      "statusBar.background": color("--color-sidebar"),
      "statusBar.foreground": color("--color-muted"),
      "statusBar.border": color("--color-border"),
      "statusBar.noFolderBackground": color("--color-sidebar"),

      "panel.background": color("--color-surface"),
      "panel.border": color("--color-border"),
      "panelTitle.activeForeground": color("--color-text"),
      "panelTitle.inactiveForeground": color("--color-muted"),
      "panelTitle.activeBorder": color("--color-primary"),

      "editorGroupHeader.tabsBackground": color("--color-sidebar"),
      "editorGroupHeader.tabsBorder": color("--color-border"),
      "tab.activeBackground": color("--color-background"),
      "tab.activeForeground": color("--color-text"),
      "tab.inactiveBackground": color("--color-sidebar"),
      "tab.inactiveForeground": color("--color-muted"),
      "tab.hoverBackground": color("--color-rowHover"),
      "tab.border": color("--color-border"),

      "list.hoverBackground": color("--color-rowHover"),
      "list.activeSelectionBackground": color("--color-selected"),
      "list.activeSelectionForeground": color("--color-selectedText"),
      "list.inactiveSelectionBackground": color("--color-rowActive"),
      "input.background": color("--color-background"),
      "input.foreground": color("--color-text"),
      "input.border": color("--color-borderStrong"),
      "button.background": color("--color-primary"),
      "button.foreground": color("--color-onAccent"),
      "button.hoverBackground": color("--color-primaryHover"),

      "terminal.background": color("--color-background"),
      "terminal.foreground": color("--color-text"),
      "terminal.ansiBlack": color("--ansi-black"),
      "terminal.ansiRed": color("--ansi-red"),
      "terminal.ansiGreen": color("--ansi-green"),
      "terminal.ansiYellow": color("--ansi-yellow"),
      "terminal.ansiBlue": color("--ansi-blue"),
      "terminal.ansiMagenta": color("--ansi-magenta"),
      "terminal.ansiCyan": color("--ansi-cyan"),
      "terminal.ansiWhite": color("--ansi-white"),
      "terminal.ansiBrightBlack": color("--ansi-bright-black"),
      "terminal.ansiBrightRed": color("--ansi-bright-red"),
      "terminal.ansiBrightGreen": color("--ansi-bright-green"),
      "terminal.ansiBrightYellow": color("--ansi-bright-yellow"),
      "terminal.ansiBrightBlue": color("--ansi-bright-blue"),
      "terminal.ansiBrightMagenta": color("--ansi-bright-magenta"),
      "terminal.ansiBrightCyan": color("--ansi-bright-cyan"),
      "terminal.ansiBrightWhite": color("--ansi-bright-white"),
    },
    tokenColors: [
      {
        name: "Comment",
        scope: ["comment", "punctuation.definition.comment"],
        settings: {
          foreground: color("--syn-comment", "--code-comment"),
          fontStyle: "italic",
        },
      },
      {
        name: "String",
        scope: ["string", "string.quoted", "string.template"],
        settings: {
          foreground: color("--syn-string", "--code-string"),
        },
      },
      {
        name: "Number & Constant",
        scope: ["constant.numeric", "constant.language", "constant.character"],
        settings: {
          foreground: color("--syn-number", "--code-number"),
        },
      },
      {
        name: "Keyword & Storage",
        scope: ["keyword", "storage.type", "storage.modifier"],
        settings: {
          foreground: color("--syn-keyword", "--code-keyword"),
          fontStyle: "bold",
        },
      },
      {
        name: "Function",
        scope: ["entity.name.function", "support.function", "meta.function-call"],
        settings: {
          foreground: color("--syn-function", "--code-function"),
        },
      },
      {
        name: "Type",
        scope: ["entity.name.type", "entity.name.class", "support.type", "support.class"],
        settings: {
          foreground: color("--syn-type", "--code-type"),
        },
      },
      {
        name: "Variable & Identifier",
        scope: ["variable", "variable.parameter", "variable.other", "entity.name.tag"],
        settings: {
          foreground: color("--syn-variable", "--code-variable"),
        },
      },
      {
        name: "Punctuation & Operator",
        scope: ["punctuation", "keyword.operator"],
        settings: {
          foreground: color("--syn-text", "--code-text"),
        },
      },
    ],
  };
}

/**
 * Parses Orbyn's `tokens.css` and generates canonical VS Code / RSCode color
 * themes for Orbyn Light, Orbyn Dark, and Orbyn Dim.
 */
export function buildOrbynIdeThemes(tokensCss) {
  const blocks = parseTopLevelBlocks(tokensCss);
  const lightRaw = {};
  const darkOverride = {};
  const dimOverride = {};

  for (const { selector, body } of blocks) {
    const normalized = selector.replace(/\s+/g, "");
    const props = parseCustomProps(body);
    if (normalized === ":root") {
      Object.assign(lightRaw, props);
    } else if (normalized === ':root[data-theme="dark"]') {
      Object.assign(darkOverride, props);
    } else if (normalized === ':root[data-theme="dark"][data-preset="dim"]') {
      Object.assign(dimOverride, props);
    }
  }

  const lightVars = resolveVars(lightRaw);
  const darkVars = resolveVars({ ...lightRaw, ...darkOverride });
  const dimVars = resolveVars({ ...lightRaw, ...darkOverride, ...dimOverride });

  return {
    light: buildTheme("Orbyn Light", "light", lightVars),
    dark: buildTheme("Orbyn Dark", "dark", darkVars),
    dim: buildTheme("Orbyn Dim", "dark", dimVars),
  };
}

function main() {
  const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..", "..");
  const tokensPath = path.join(root, "src", "styles", "tokens.css");
  const outIdx = process.argv.indexOf("--out");
  const outDir = outIdx !== -1 && process.argv[outIdx + 1]
    ? path.resolve(process.argv[outIdx + 1])
    : path.join(root, "dist", "ide-themes");

  const tokensCss = readFileSync(tokensPath, "utf8");
  const themes = buildOrbynIdeThemes(tokensCss);
  mkdirSync(outDir, { recursive: true });
  writeFileSync(path.join(outDir, "orbyn-light.json"), `${JSON.stringify(themes.light, null, 2)}\n`);
  writeFileSync(path.join(outDir, "orbyn-dark.json"), `${JSON.stringify(themes.dark, null, 2)}\n`);
  writeFileSync(path.join(outDir, "orbyn-dim.json"), `${JSON.stringify(themes.dim, null, 2)}\n`);
  console.log(`Exported Orbyn IDE themes to ${outDir}`);
}

const norm = (href) => (process.platform === "win32" ? href.toLowerCase() : href);
if (process.argv[1] && norm(pathToFileURL(path.resolve(process.argv[1])).href) === norm(import.meta.url)) {
  main();
}
