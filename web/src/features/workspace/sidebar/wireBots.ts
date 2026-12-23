import type { BotFaceShape } from "../../../generated/BotFaceShape";
import type { BotSessionState } from "../../../generated/BotSessionState";
import type { CrewBotRole } from "../../../generated/CrewBotRole";
import type { DelegatedBotSummary as WireDelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import {
  DEFAULT_BOT_STATUS_LABEL,
  isBotFaceStyle,
  resolveBotFaceState,
  type BotFaceStyle,
  type BotRole,
  type BotShape,
  type BotState,
} from "../../crew";

export interface DelegatedBotSummary {
  id: string;
  parentThreadId: string;
  threadId?: string | null;
  workerThreadId?: string | null;
  role: BotRole;
  faceStyle?: BotFaceStyle;
  name: string;
  state: BotState;
  statusLabel: string;
  muted?: boolean;
  shape?: BotShape;
  color?: string;
}

const WIRE_ROLE_MAP: Record<CrewBotRole, BotRole> = {
  builder: "builder",
  reviewer: "reviewer",
  designer: "designer",
  tester: "qa",
  researcher: "researcher",
  architect: "custom",
  custom: "custom",
};

export const mapWireBotRole = (role: CrewBotRole): BotRole => WIRE_ROLE_MAP[role] ?? "custom";

const WIRE_SHAPE_MAP: Record<BotFaceShape, BotShape> = {
  diamond: "diamond",
  hex: "hex",
  squircle: "squircle",
  arch: "shield",
  pill: "block",
  circle: "cloud",
  blob: "blob",
  pebble: "pebble",
  cloud: "cloud",
  shield: "shield",
  gem: "gem",
  sprout: "sprout",
  drop: "drop",
  clover: "clover",
  star: "star",
  block: "block",
};

export const mapWireBotShape = (shape: BotFaceShape): BotShape => WIRE_SHAPE_MAP[shape] ?? "squircle";

const WIRE_SESSION_STATE_MAP: Record<BotSessionState, { state: BotState; muted: boolean } | null> = {
  executing: { state: "working", muted: false },
  acquiring: { state: "thinking", muted: false },
  compacting: { state: "compacting", muted: false },
  paused: { state: "waiting", muted: false },
  queued: { state: "idle", muted: true },
  dormant: { state: "idle", muted: true },
  retired: null,
};

export const mapWireBotSessionState = (state: BotSessionState): { state: BotState; muted: boolean } | null =>
  WIRE_SESSION_STATE_MAP[state] ?? null;

export function mapWireDelegatedBot(
  parentThreadId: string,
  wire: WireDelegatedBotSummary,
): DelegatedBotSummary | null {
  const mapped = mapWireBotSessionState(wire.state);
  if (!mapped) return null;
  const role = mapWireBotRole(wire.role);
  const name = wire.bot_name.trim() || role;
  const effectiveState = resolveBotFaceState(wire);
  const trimmedLabel = wire.status_label.trim();
  const statusLabel =
    trimmedLabel
    || (wire.state === "queued"
      ? "Queued"
      : effectiveState === "failed"
        ? "Failed"
        : DEFAULT_BOT_STATUS_LABEL[effectiveState]);
  const workerThreadId = wire.worker_thread_id?.trim();
  const summary: DelegatedBotSummary = {
    id: wire.bot_id,
    parentThreadId,
    threadId: wire.thread_id || null,
    role,
    faceStyle: isBotFaceStyle(wire.face_style) ? wire.face_style : "mochi",
    name,
    state: effectiveState,
    statusLabel,
    muted: effectiveState === "failed" || effectiveState === "waiting" ? false : mapped.muted,
  };
  if (workerThreadId) summary.workerThreadId = workerThreadId;
  if (role === "custom") {
    summary.shape = mapWireBotShape(wire.face_shape);
    summary.color = wire.face_color.trim() || undefined;
  }
  return summary;
}
