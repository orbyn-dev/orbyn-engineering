import type { BotFaceStyle } from "../types";

export const DEFAULT_BOT_FACE_STYLE: BotFaceStyle = "mochi";

export const BOT_FACE_STYLE_IDS: readonly BotFaceStyle[] = [
  "mochi",
  "baby_boss",
  "peek_a_boo",
  "cap_baby",
  "coffee_hoodie",
  "doodle",
  "pixel",
  "ahoge",
];

const STYLE_SET: ReadonlySet<string> = new Set(BOT_FACE_STYLE_IDS);

export function isBotFaceStyle(value: unknown): value is BotFaceStyle {
  return typeof value === "string" && STYLE_SET.has(value);
}

export interface FaceStyleMeta {
  id: BotFaceStyle;
  label: string;
  description: string;
}

export const BOT_FACE_STYLES: readonly FaceStyleMeta[] = [
  {
    id: "mochi",
    label: "Mochi",
    description: "Squishy mochi-bun baby head with rosy blushes and expressive blinking eyes.",
  },
  {
    id: "baby_boss",
    label: "Baby Boss",
    description: "Chubby rosy-cheeked baby head with hair tuft and signature Wayfarers, toggleable.",
  },
  {
    id: "peek_a_boo",
    label: "Peek-a-Boo",
    description: "Sparkly expressive eyes peeking over low-perched Wayfarers.",
  },
  {
    id: "cap_baby",
    label: "Cap Baby",
    description: "Giant cream baseball cap, bright open eyes, and cheeky tongue-out grin.",
  },
  {
    id: "coffee_hoodie",
    label: "Coffee Hoodie",
    description: "Cozy heather-grey hoodie framing a lively baby face with a tiny sippy coffee.",
  },
  {
    id: "doodle",
    label: "Doodle",
    description: "Playful hand-drawn ink strokes with expressive eyes, curly tuft, and blush scribbles.",
  },
  {
    id: "pixel",
    label: "Pixel",
    description: "Crisp 16x16 Tamagotchi-inspired pixel baby with rosy cheeks and blinking pixel eyes.",
  },
  {
    id: "ahoge",
    label: "Ahoge",
    description: "Springy hair sprout, wide joyful laugh, and bright reactive eyes.",
  },
];
