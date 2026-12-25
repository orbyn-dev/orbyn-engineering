import type { ITheme } from "@xterm/xterm";

const FALLBACK_MONO = '"JetBrains Mono", ui-monospace, SFMono-Regular, Menlo, Consolas, monospace';

const ANSI_FALLBACK = {
  light: {
    black: "#27272a",
    red: "#b91c1c",
    green: "#166534",
    yellow: "#854d0e",
    blue: "#1d4ed8",
    magenta: "#a21caf",
    cyan: "#155e75",
    white: "#52525b",
    brightBlack: "#71717a",
    brightRed: "#dc2626",
    brightGreen: "#15803d",
    brightYellow: "#a16207",
    brightBlue: "#2563eb",
    brightMagenta: "#c026d3",
    brightCyan: "#0e7490",
    brightWhite: "#3f3f46",
  },
  dark: {
    black: "#3f3f46",
    red: "#f87171",
    green: "#4ade80",
    yellow: "#facc15",
    blue: "#60a5fa",
    magenta: "#e879f9",
    cyan: "#22d3ee",
    white: "#d4d4d8",
    brightBlack: "#a1a1aa",
    brightRed: "#fca5a5",
    brightGreen: "#86efac",
    brightYellow: "#fde047",
    brightBlue: "#93c5fd",
    brightMagenta: "#f0abfc",
    brightCyan: "#67e8f9",
    brightWhite: "#fafafa",
  },
} as const;

export const readCssVar = (name: string): string =>
  typeof document === "undefined"
    ? ""
    : getComputedStyle(document.documentElement).getPropertyValue(name).trim();

export function resolvedTerminalFontFamily(codeFont = ""): string {
  const custom = codeFont.trim();
  if (custom) return custom;
  const token = readCssVar("--font-mono");
  return token || FALLBACK_MONO;
}

export const prefersCursorBlink = (): boolean =>
  typeof window !== "undefined" &&
  typeof window.matchMedia === "function" &&
  !window.matchMedia("(prefers-reduced-motion: reduce)").matches;

const isDarkTheme = () =>
  typeof document !== "undefined" && document.documentElement.getAttribute("data-theme") === "dark";

function parseColor(value: string): [number, number, number, number] | null {
  const trimmed = value.trim();
  const hex = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(trimmed);
  if (hex) {
    const digits = hex[1]!;
    if (digits.length === 3) {
      return [
        parseInt(digits[0]! + digits[0]!, 16),
        parseInt(digits[1]! + digits[1]!, 16),
        parseInt(digits[2]! + digits[2]!, 16),
        1,
      ];
    }
    return [
      parseInt(digits.slice(0, 2), 16),
      parseInt(digits.slice(2, 4), 16),
      parseInt(digits.slice(4, 6), 16),
      1,
    ];
  }
  if (/^rgba?\(/i.test(trimmed)) {
    const parts = trimmed.match(/[\d.]+%?/g);
    if (parts && parts.length >= 3) {
      const channel = (raw: string) =>
        Math.max(0, Math.min(255, raw.endsWith("%") ? (parseFloat(raw) / 100) * 255 : parseFloat(raw)));
      const rawAlpha = parts[3];
      const alpha =
        rawAlpha === undefined
          ? 1
          : Math.max(0, Math.min(1, rawAlpha.endsWith("%") ? parseFloat(rawAlpha) / 100 : parseFloat(rawAlpha)));
      return [channel(parts[0]!), channel(parts[1]!), channel(parts[2]!), alpha];
    }
  }
  return null;
}

/** A theme colour as the opaque #rrggbb xterm and search marks need, laid over the terminal's own background. */
function solid(name: string, backdrop: string, fallback = "#808080"): string {
  const resolve = (color: string): [number, number, number, number] | null => {
    const direct = parseColor(color);
    if (direct) return direct;
    if (typeof document === "undefined" || !document.body) return null;
    const probe = document.createElement("span");
    probe.style.color = color;
    document.body.append(probe);
    const computed = getComputedStyle(probe).color;
    probe.remove();
    return parseColor(computed);
  };
  const raw = readCssVar(name);
  if (!raw) return fallback;
  const front = resolve(raw);
  const back = resolve(backdrop) ?? [255, 255, 255, 1];
  if (!front) return fallback;
  const alpha = front[3];
  const channel = (at: number) => Math.max(0, Math.min(255, Math.round(front[at]! * alpha + back[at]! * (1 - alpha))));
  return `#${[0, 1, 2].map((at) => channel(at).toString(16).padStart(2, "0")).join("")}`;
}

export const terminalTheme = (): ITheme => {
  const dark = isDarkTheme();
  const baseBg = dark ? "#0a0a0a" : "#ffffff";
  const bg = solid("--color-background", baseBg, baseBg);
  const fg = solid("--color-text", bg, dark ? "#f0f0f0" : "#111111");
  const ansi = dark ? ANSI_FALLBACK.dark : ANSI_FALLBACK.light;
  return {
    background: bg,
    foreground: fg,
    cursor: fg,
    cursorAccent: bg,
    selectionBackground: solid("--color-selected", bg),
    black: solid("--ansi-black", bg, ansi.black),
    red: solid("--ansi-red", bg, ansi.red),
    green: solid("--ansi-green", bg, ansi.green),
    yellow: solid("--ansi-yellow", bg, ansi.yellow),
    blue: solid("--ansi-blue", bg, ansi.blue),
    magenta: solid("--ansi-magenta", bg, ansi.magenta),
    cyan: solid("--ansi-cyan", bg, ansi.cyan),
    white: solid("--ansi-white", bg, ansi.white),
    brightBlack: solid("--ansi-bright-black", bg, ansi.brightBlack),
    brightRed: solid("--ansi-bright-red", bg, ansi.brightRed),
    brightGreen: solid("--ansi-bright-green", bg, ansi.brightGreen),
    brightYellow: solid("--ansi-bright-yellow", bg, ansi.brightYellow),
    brightBlue: solid("--ansi-bright-blue", bg, ansi.brightBlue),
    brightMagenta: solid("--ansi-bright-magenta", bg, ansi.brightMagenta),
    brightCyan: solid("--ansi-bright-cyan", bg, ansi.brightCyan),
    brightWhite: solid("--ansi-bright-white", bg, ansi.brightWhite),
  };
};

export function terminalSearchMarks() {
  const dark = isDarkTheme();
  const baseBg = dark ? "#0a0a0a" : "#ffffff";
  const back = solid("--color-background", baseBg, baseBg);
  const match = solid("--color-selected", back);
  const text = solid("--color-textSoft", back, dark ? "#cccccc" : "#444444");
  return {
    matchBackground: match,
    matchOverviewRuler: match,
    activeMatchBackground: match,
    activeMatchBorder: text,
    activeMatchColorOverviewRuler: text,
  };
}
