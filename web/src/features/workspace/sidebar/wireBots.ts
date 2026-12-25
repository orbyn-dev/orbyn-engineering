import type { BotFaceShape } from "../../../generated/BotFaceShape";
import type { BotSessionState } from "../../../generated/BotSessionState";
import type { CrewBotRole } from "../../../generated/CrewBotRole";
import type { DelegatedBotSummary as WireDelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type {
  BotFaceStyle,
  BotRole,
  BotState,
  BotStatusInput,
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
  shape?: BotFaceShape;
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

const WIRE_SHAPE_MAP: Record<BotFaceShape, BotFaceShape> = {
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

export const mapWireBotShape = (shape: BotFaceShape): BotFaceShape => WIRE_SHAPE_MAP[shape] ?? "squircle";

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

const FALLBACK_LABELS: Record<BotState, string> = {
  idle: "Idle",
  thinking: "Thinking",
  working: "Working",
  compacting: "Compacting",
  waiting: "Waiting",
  failed: "Failed",
};

const WAITING_LABEL_RE = /\bwaiting(?:\s+on|\s+for)?\s+(?:approval|you|input|permission)\b/i;
const FAILED_LABEL_RE = /^(?:failed|error)\b/i;
const FALLBACK_FACE_STYLE_SET: ReadonlySet<string> = new Set([
  "mochi",
  "baby_boss",
  "peek_a_boo",
  "cap_baby",
  "coffee_hoodie",
  "doodle",
  "pixel",
  "ahoge",
]);

function fallbackIsBotFaceStyle(value: unknown): value is BotFaceStyle {
  return typeof value === "string" && FALLBACK_FACE_STYLE_SET.has(value);
}

function fallbackResolveState(wire: BotStatusInput | BotSessionState): BotState {
  if (typeof wire === "string") return WIRE_SESSION_STATE_MAP[wire]?.state ?? "idle";
  if (wire.state === "paused") return "waiting";
  if (wire.state === "dormant" || wire.state === "retired") {
    const label = wire.status_label?.trim() ?? "";
    if (label.length > 0) return FAILED_LABEL_RE.test(label) ? "failed" : "idle";
    return wire.last_error?.trim() ? "failed" : "idle";
  }
  const label = wire.status_label?.trim() ?? "";
  if (label.length > 0 && WAITING_LABEL_RE.test(label)) return "waiting";
  return WIRE_SESSION_STATE_MAP[wire.state]?.state ?? "idle";
}

export function mapWireDelegatedBot(
  parentThreadId: string,
  wire: WireDelegatedBotSummary,
  crew?: {
    resolveBotFaceState(bot: BotStatusInput | BotSessionState): BotState;
    isBotFaceStyle(value: unknown): value is BotFaceStyle;
    DEFAULT_BOT_STATUS_LABEL: Record<BotState, string>;
  } | null,
): DelegatedBotSummary | null {
  const mapped = mapWireBotSessionState(wire.state);
  if (!mapped) return null;
  const role = mapWireBotRole(wire.role);
  const name = wire.bot_name.trim() || role;
  const effectiveState = crew ? crew.resolveBotFaceState(wire) : fallbackResolveState(wire);
  const trimmedLabel = wire.status_label.trim();
  const labels = crew?.DEFAULT_BOT_STATUS_LABEL ?? FALLBACK_LABELS;
  const statusLabel =
    trimmedLabel
    || (wire.state === "queued"
      ? "Queued"
      : effectiveState === "failed"
        ? "Failed"
        : labels[effectiveState]);
  const workerThreadId = wire.worker_thread_id?.trim();
  const summary: DelegatedBotSummary = {
    id: wire.bot_id,
    parentThreadId,
    threadId: wire.thread_id || null,
    role,
    faceStyle: (crew ? crew.isBotFaceStyle(wire.face_style) : fallbackIsBotFaceStyle(wire.face_style))
      ? wire.face_style
      : "mochi",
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

const BOT_PRIORITY: readonly string[] = ["waiting", "failed", "working", "compacting", "thinking", "idle"];

/** Compact delegation summary shown in hover card and accessible details for active Crew bots or specialist roles. */
export function delegatedSubtitle(bots: readonly DelegatedBotSummary[], skillProfile: string | null): string | null {
  const active = bots.filter((bot) => bot.state !== "idle" || bot.statusLabel === "Queued");
  if (active.length > 0) {
    const primary = [...active].sort((a, b) => BOT_PRIORITY.indexOf(a.state) - BOT_PRIORITY.indexOf(b.state))[0]!;
    const suffix = active.length > 1 ? ` +${active.length - 1}` : "";
    return primary.statusLabel ? `${primary.name} · ${primary.statusLabel}${suffix}` : `${primary.name}${suffix}`;
  }
  const specialist = skillProfile?.trim() ?? "";
  return specialist && !/^(?:default|chief|chief[_\s-]of[_\s-]staff)$/i.test(specialist) ? specialist : null;
}
