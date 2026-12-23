import type { BotFaceShape } from "../../../generated/BotFaceShape";
import type { BotFaceStyle } from "../../../generated/BotFaceStyle";
export type { BotFaceShape, BotFaceStyle };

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

export type BotShape = BotFaceShape;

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

/** Canonical bot reactions from Orbyn Designs Pass 618 (tokens motion.botReactions). */
export type BotReactionKind =
  | "assigned"
  | "reading"
  | "building"
  | "waiting"
  | "handoff"
  | "verified"
  | "failure";

/** Reaction names from before Pass 618, still accepted and mapped onto a canonical kind. */
export type BotLegacyReactionKind = "look-up" | "focus" | "success" | "send" | "receive";

export type BotReactionInputKind = BotReactionKind | BotLegacyReactionKind;

/** Which half of a handoff pair a face plays. Legacy send/receive imply the side. */
export type BotReactionSide = "sender" | "recipient";

/** Handoff glance direction: right in a horizontal lane, down in the vertical thread strip. */
export type BotReactionDirection = "right" | "down";

export interface BotReaction {
  /** Event identity, for example a thread/bot/task id or an approval id. */
  id: string;
  /** Canonical kind, or a legacy alias mapped onto one. */
  kind: BotReactionInputKind;
  /** Attempt identity: a retry is a new event; reconnect, virtualization and replay are not. */
  attempt?: string;
  /** Meaningful phase for reading/building; one reaction per phase, not per tool call. */
  phase?: string;
  /** Candidate revision for a verified result. */
  revision?: string;
  /** Handoff only: which half of the pair this face plays. */
  side?: BotReactionSide;
  /** Handoff only: the glance follows the layout. Defaults to right (a horizontal lane). */
  direction?: BotReactionDirection;
}

export interface BotFaceProps {
  /** Only supply a kind for a tool that the service still reports running. */
  activity?: "read" | "edit" | "run";
  /** A fresh, explicit event, never inferred from the initial state. */
  reaction?: BotReaction;
  role: BotRole;
  faceStyle?: BotFaceStyle;
  /** Optional sunglasses accessory override; defaults to open expressive eyes (except baby_boss). */
  sunglasses?: boolean;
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
  shape?: BotShape;
  color?: string;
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
