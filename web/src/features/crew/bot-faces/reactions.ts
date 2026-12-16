import type {
  BotLegacyReactionKind,
  BotReaction,
  BotReactionDirection,
  BotReactionKind,
  BotReactionSide,
  BotState,
} from "./types";

/** One reaction from Orbyn Designs Pass 618 (`motion.botReactions` in tokens/orbyn-native-feel-tokens.json). */
export interface BotReactionSpec {
  kind: BotReactionKind;
  durationMs: number;
  easing: string;
  easingName: string;
}

export const BOT_REACTION_SPECS: Readonly<Record<BotReactionKind, BotReactionSpec>> = {
  assigned: { kind: "assigned", durationMs: 320, easing: "cubic-bezier(0.22, 1, 0.36, 1)", easingName: "snappy" },
  reading: { kind: "reading", durationMs: 600, easing: "cubic-bezier(0.4, 0, 0.2, 1)", easingName: "standard" },
  building: { kind: "building", durationMs: 480, easing: "cubic-bezier(0.4, 0, 0.2, 1)", easingName: "standard" },
  waiting: { kind: "waiting", durationMs: 350, easing: "cubic-bezier(0.22, 1, 0.36, 1)", easingName: "snappy" },
  handoff: { kind: "handoff", durationMs: 420, easing: "cubic-bezier(0.22, 1, 0.36, 1)", easingName: "snappy" },
  verified: { kind: "verified", durationMs: 450, easing: "cubic-bezier(0.22, 1, 0.36, 1)", easingName: "snappy" },
  failure: { kind: "failure", durationMs: 180, easing: "ease-out", easingName: "gentle settle" },
};

export interface ResolvedBotReaction {
  kind: BotReactionKind;
  side?: BotReactionSide;
  direction?: BotReactionDirection;
  /** Event + attempt + phase + revision identity; the consume set is keyed by it. */
  key: string;
  durationMs: number;
}

const LEGACY_KINDS: Readonly<Record<BotLegacyReactionKind, { kind: BotReactionKind; side?: BotReactionSide }>> = {
  "look-up": { kind: "waiting" },
  focus: { kind: "building" },
  success: { kind: "verified" },
  send: { kind: "handoff", side: "sender" },
  receive: { kind: "handoff", side: "recipient" },
};

function isCanonicalKind(kind: string): kind is BotReactionKind {
  return Object.prototype.hasOwnProperty.call(BOT_REACTION_SPECS, kind);
}

/** Maps a legacy or canonical reaction onto its canonical kind, side and dedupe key. */
export function resolveBotReaction(reaction?: BotReaction): ResolvedBotReaction | undefined {
  if (!reaction || typeof reaction.id !== "string" || reaction.id.length === 0 || typeof reaction.kind !== "string") {
    return undefined;
  }
  const legacy = LEGACY_KINDS[reaction.kind as BotLegacyReactionKind];
  const kind = legacy?.kind ?? (isCanonicalKind(reaction.kind) ? reaction.kind : undefined);
  if (!kind) return undefined;
  const side = kind === "handoff" ? legacy?.side ?? reaction.side ?? "sender" : undefined;
  const direction = kind === "handoff" ? reaction.direction ?? "right" : undefined;
  const key = JSON.stringify([
    reaction.id,
    kind,
    side ?? "",
    reaction.attempt ?? "",
    reaction.phase ?? "",
    reaction.revision ?? "",
  ]);
  return { kind, side, direction, key, durationMs: BOT_REACTION_SPECS[kind].durationMs };
}

/**
 * The durable state each reaction is allowed to play over. Legacy `focus` maps to building
 * (working), `success` to verified (settled idle) and `look-up` to waiting, keeping the guard
 * that an event never celebrates a failed or stale face.
 */
export function reactionFitsState(kind: BotReactionKind, state: BotState): boolean {
  switch (kind) {
    case "waiting":
      return state === "waiting";
    case "verified":
      return state === "idle";
    case "reading":
    case "building":
      return state === "working";
    case "assigned":
    case "handoff":
      return state !== "failed" && state !== "waiting";
    case "failure":
      return true;
  }
}

const MAX_CONSUMED_REACTIONS = 512;
const consumed = new Set<string>();

/**
 * Consumes an event + attempt key. Returns true only the first time the key is seen, so a
 * reconnect, a remounted (virtualized) face, a history reload or a replayed prop never replays.
 * The set is capped and oldest-first.
 */
export function consumeBotReaction(key: string): boolean {
  if (consumed.has(key)) return false;
  consumed.add(key);
  if (consumed.size > MAX_CONSUMED_REACTIONS) {
    consumed.delete(consumed.values().next().value!);
  }
  return true;
}

/** Test-only: clears the cross-mount consumed history. */
export function resetBotReactionHistory(): void {
  consumed.clear();
}

/** Test-only: number of consumed keys, proving the set stays capped. */
export function consumedBotReactionCount(): number {
  return consumed.size;
}

export const MAX_CONSUMED_BOT_REACTIONS = MAX_CONSUMED_REACTIONS;
