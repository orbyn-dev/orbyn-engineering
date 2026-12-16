import type { BotFaceStyle } from "../../../generated/BotFaceStyle";
export type { BotFaceStyle };

export type BotRole =
  | "chief_of_staff"
  | "builder"
  | "designer"
  | "reviewer"
  | "qa"
  | "researcher"
  | "custom";

export type BotState =
  | "idle"
  | "thinking"
  | "working"
  | "compacting"
  | "waiting"
  | "failed";

export type BotShape =
  | "diamond"
  | "block"
  | "squircle"
  | "shield"
  | "hex"
  | "cloud";

export type BotSize = 16 | 24 | 28 | 32 | 40 | 48 | 56 | 64;

export type BotAnimMode = "subtle" | "expressive" | "off";

export const DEFAULT_BOT_STATUS_LABEL: Record<BotState, string> = {
  idle: "Idle",
  thinking: "Thinking",
  working: "Working",
  compacting: "Compacting",
  waiting: "Waiting",
  failed: "Failed",
};

export interface BotRoleMeta {
  label: string;
  shape: BotShape;
  colorVar: string;
  haloVar: string;
  eyeVar: string;
}

export const ROLE_META: Record<Exclude<BotRole, "custom">, BotRoleMeta> = {
  chief_of_staff: {
    label: "Chief of Staff",
    shape: "diamond",
    colorVar: "var(--bot-chief)",
    haloVar: "var(--bot-chief-halo)",
    eyeVar: "var(--bot-chief-eye)",
  },
  builder: {
    label: "Builder",
    shape: "block",
    colorVar: "var(--bot-build)",
    haloVar: "var(--bot-build-halo)",
    eyeVar: "var(--bot-eye-light)",
  },
  designer: {
    label: "Designer",
    shape: "squircle",
    colorVar: "var(--bot-designer)",
    haloVar: "var(--bot-designer-halo)",
    eyeVar: "var(--bot-eye-light)",
  },
  reviewer: {
    label: "Reviewer",
    shape: "shield",
    colorVar: "var(--bot-review)",
    haloVar: "var(--bot-review-halo)",
    eyeVar: "var(--bot-eye-light)",
  },
  qa: {
    label: "QA",
    shape: "hex",
    colorVar: "var(--bot-qa)",
    haloVar: "var(--bot-qa-halo)",
    eyeVar: "var(--bot-qa-eye)",
  },
  researcher: {
    label: "Researcher",
    shape: "cloud",
    colorVar: "var(--bot-research)",
    haloVar: "var(--bot-research-halo)",
    eyeVar: "var(--bot-eye-light)",
  },
};

export interface BotReaction {
  id: string;
  kind: "look-up" | "focus" | "success" | "send" | "receive";
}

export interface BotFaceProps {
  /** Only supply a kind for a tool that the service still reports running. */
  activity?: "read" | "edit" | "run";
  /** A fresh, explicit event, never inferred from the initial state. */
  reaction?: BotReaction;
  role: BotRole;
  faceStyle?: BotFaceStyle;
  state?: BotState;
  size?: BotSize;
  shape?: BotShape;
  color?: string;
  halo?: boolean;
  animated?: boolean;
  animMode?: BotAnimMode;
  /** Stable seed for the phase offset, so bots in one grid do not move in lockstep. */
  phaseSeed?: string;
  label?: string;
  className?: string;
}

export interface BotStatusPillProps {
  state: BotState;
  role?: BotRole;
  label?: string;
  compact?: boolean;
  muted?: boolean;
  animated?: boolean;
  animMode?: BotAnimMode;
  /** Stable seed for the phase offset, so pills in one strip do not pulse in lockstep. */
  phaseSeed?: string;
  className?: string;
}

export interface FocusedBotSession {
  id: string;
  role: BotRole;
  faceStyle?: BotFaceStyle;
  parentThreadId?: string;
  threadId?: string | null;
  workerThreadId?: string | null;
  worktree?: string | null;
  statusLabel?: string;
  name?: string;
  label?: string;
  state?: BotState;
}

export interface BotSessionFocusStore {
  focused: FocusedBotSession | null;
  focus: (session: FocusedBotSession) => void;
  clear: () => void;
}
