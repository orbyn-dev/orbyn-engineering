import type { BotRole } from "../types";

export type BotColorId =
  | "amber" | "cobalt" | "emerald" | "violet" | "rose"
  | "teal" | "indigo" | "terracotta" | "slate" | "ochre";

export type AccessibleEyeInk = "#FFFFFF" | "#18181B";

export interface BotColorSwatch {
  id: BotColorId;
  label: string;
  bg: string;
  ink: AccessibleEyeInk;
  contrastLabel: string;
}

/** Exact 10 WCAG 2.1 AA (>= 4.5:1) swatches from orbyn-designs#1135 (57734a33). */
export const BOT_COLOR_PALETTE: readonly BotColorSwatch[] = [
  { id: "amber", label: "Amber", bg: "#B45309", ink: "#FFFFFF", contrastLabel: "5.02:1" },
  { id: "cobalt", label: "Cobalt", bg: "#2563EB", ink: "#FFFFFF", contrastLabel: "5.17:1" },
  { id: "emerald", label: "Emerald", bg: "#047857", ink: "#FFFFFF", contrastLabel: "5.48:1" },
  { id: "violet", label: "Violet", bg: "#7C3AED", ink: "#FFFFFF", contrastLabel: "5.70:1" },
  { id: "rose", label: "Rose", bg: "#E11D48", ink: "#FFFFFF", contrastLabel: "4.70:1" },
  { id: "teal", label: "Teal", bg: "#0F766E", ink: "#FFFFFF", contrastLabel: "5.47:1" },
  { id: "indigo", label: "Indigo", bg: "#4F46E5", ink: "#FFFFFF", contrastLabel: "6.29:1" },
  { id: "terracotta", label: "Terracotta", bg: "#C2410C", ink: "#FFFFFF", contrastLabel: "5.18:1" },
  { id: "slate", label: "Slate", bg: "#334155", ink: "#FFFFFF", contrastLabel: "10.35:1" },
  { id: "ochre", label: "Ochre", bg: "#CA8A04", ink: "#18181B", contrastLabel: "6.03:1" },
];

export const BOT_COLOR_IDS: readonly BotColorId[] = BOT_COLOR_PALETTE.map((s) => s.id);

const SWATCH_BY_ID = Object.fromEntries(
  BOT_COLOR_PALETTE.map((s) => [s.id, s]),
) as Readonly<Record<BotColorId, BotColorSwatch>>;

const SWATCH_BY_HEX = new Map(BOT_COLOR_PALETTE.map((s) => [s.bg.toUpperCase(), s]));

const COLOR_ALIAS: Readonly<Record<string, BotColorId>> = {
  amber: "amber", cobalt: "cobalt", blue: "cobalt", emerald: "emerald", green: "emerald",
  violet: "violet", purple: "violet", rose: "rose", pink: "rose", red: "rose",
  teal: "teal", cyan: "teal", indigo: "indigo", terracotta: "terracotta", orange: "terracotta",
  slate: "slate", gray: "slate", grey: "slate", ochre: "ochre", yellow: "ochre", gold: "ochre",
};

export const DEFAULT_ROLE_COLOR_ID: Readonly<Record<BotRole, BotColorId>> = {
  chief_of_staff: "amber",
  builder: "cobalt",
  designer: "rose",
  reviewer: "emerald",
  qa: "teal",
  researcher: "violet",
  custom: "indigo",
};

const HEX_3_RE = /^#([0-9a-f]{3})$/i;
const HEX_6_RE = /^#([0-9a-f]{6})$/i;

export function normalizeHexColor(raw: string): string | null {
  const trimmed = raw.trim();
  const six = HEX_6_RE.exec(trimmed);
  if (six) return `#${six[1]!.toUpperCase()}`;
  const three = HEX_3_RE.exec(trimmed);
  if (three) {
    const [r, g, b] = three[1]!.toUpperCase();
    return `#${r}${r}${g}${g}${b}${b}`;
  }
  return null;
}

export function parseHexRgb(hex: string): readonly [number, number, number] | null {
  const normalized = normalizeHexColor(hex);
  if (!normalized) return null;
  return [
    Number.parseInt(normalized.slice(1, 3), 16),
    Number.parseInt(normalized.slice(3, 5), 16),
    Number.parseInt(normalized.slice(5, 7), 16),
  ];
}

const srgbToLinear = (c: number) => {
  const s = c / 255;
  return s <= 0.04045 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
};

/** WCAG 2.1 relative luminance in [0, 1] for a #RGB or #RRGGBB hex color. */
export function relativeLuminance(hex: string): number {
  const rgb = parseHexRgb(hex);
  if (!rgb) return 0;
  return 0.2126 * srgbToLinear(rgb[0]) + 0.7152 * srgbToLinear(rgb[1]) + 0.0722 * srgbToLinear(rgb[2]);
}

/** WCAG 2.1 contrast ratio in [1, 21] between two hex colors. */
export function contrastRatio(hexA: string, hexB: string): number {
  const lA = relativeLuminance(hexA);
  const lB = relativeLuminance(hexB);
  return (Math.max(lA, lB) + 0.05) / (Math.min(lA, lB) + 0.05);
}

/** Selects the higher-contrast AA eye ink (#FFFFFF or #18181B) for any hex fill. */
export function pickAccessibleEyeInk(bgHex: string): AccessibleEyeInk {
  return contrastRatio(bgHex, "#FFFFFF") >= contrastRatio(bgHex, "#18181B") ? "#FFFFFF" : "#18181B";
}

export function isBotColorId(value: unknown): value is BotColorId {
  return typeof value === "string" && value in SWATCH_BY_ID;
}

export interface ResolvedBotColor {
  id: BotColorId | null;
  label: string;
  bg: string;
  ink: AccessibleEyeInk;
}

export function resolveBotColor(rawColor?: string | null, role: BotRole = "custom"): ResolvedBotColor {
  const trimmed = rawColor?.trim() ?? "";
  if (trimmed) {
    const alias = COLOR_ALIAS[trimmed.toLowerCase()];
    if (alias) {
      const s = SWATCH_BY_ID[alias];
      return { id: s.id, label: s.label, bg: s.bg, ink: s.ink };
    }
    const hex = normalizeHexColor(trimmed);
    if (hex) {
      const known = SWATCH_BY_HEX.get(hex);
      return known
        ? { id: known.id, label: known.label, bg: known.bg, ink: known.ink }
        : { id: null, label: hex, bg: hex, ink: pickAccessibleEyeInk(hex) };
    }
  }
  const fallback = SWATCH_BY_ID[DEFAULT_ROLE_COLOR_ID[role]];
  return { id: fallback.id, label: fallback.label, bg: fallback.bg, ink: fallback.ink };
}
