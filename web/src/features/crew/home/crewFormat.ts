import { ROLE_META, type BotRole, type BotState } from "../bot-faces";

export type PlainStatusKey = "working" | "waiting" | "done" | "failed";

export interface PlainStatus {
  key: PlainStatusKey;
  label: "Working" | "Waiting on you" | "Done" | "Failed";
}

export const PLAIN_STATUS: Record<PlainStatusKey, PlainStatus> = {
  working: { key: "working", label: "Working" },
  waiting: { key: "waiting", label: "Waiting on you" },
  done: { key: "done", label: "Done" },
  failed: { key: "failed", label: "Failed" },
};

const ROLE_KEYS = new Set<string>(Object.keys(ROLE_META));
const PREFIXED_ID_RE = /^(?:worker|crew|task|run|bg|thread)[-_][0-9a-z-]{4,}$/i;
const HEX_HASH_RE = /^[0-9a-f]{40,64}$/i;
const UUID_RE = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
const ULID_RE = /^[0-9A-HJKMNP-TV-Z]{26}$/i;
const SINGLE_TOKEN_WITH_DIGITS_RE = /^[0-9a-z._:-]{4,}$/i;

export function looksLikeInternalId(text: string | null | undefined): boolean {
  if (!text) return true;
  const trimmed = text.trim();
  if (!trimmed) return true;
  if (/^sha256:/i.test(trimmed)) return true;
  if (HEX_HASH_RE.test(trimmed)) return true;
  if (PREFIXED_ID_RE.test(trimmed)) return true;
  if (UUID_RE.test(trimmed)) return true;
  if (ULID_RE.test(trimmed)) return true;
  if (!/\s/.test(trimmed) && /\d/.test(trimmed) && SINGLE_TOKEN_WITH_DIGITS_RE.test(trimmed)) {
    return true;
  }
  return false;
}

export function inferCanonicalBotRole(
  text: string | null | undefined,
  fallback: BotRole = "custom",
): BotRole {
  const trimmed = text?.trim() ?? "";
  if (!trimmed) return fallback;
  const normalized = trimmed.toLowerCase().replace(/[_-]+/g, " ");
  if (/\bchief of staff\b|\bchief\b|\bcos\b|\barchitect\b|\blead\b/.test(normalized)) {
    return "chief_of_staff";
  }
  if (/\breviewer\b|\breview\b|\bsecurity\b|\baudit\b/.test(normalized)) {
    return "reviewer";
  }
  if (/\bqa\b|\btester\b|\btesting\b|\btests\b|\bverify\b|\bverifying\b/.test(normalized)) {
    return "qa";
  }
  if (/\bdesigner\b|\bdesign\b|\bui\b|\bux\b/.test(normalized)) {
    return "designer";
  }
  if (/\bresearcher\b|\bresearch\b|\bexplorer\b|\bexplore\b/.test(normalized)) {
    return "researcher";
  }
  if (/\bbuilder\b|\bbuild\b|\bworker\b|\bimplement\b|\bcoder\b|\bengineer\b/.test(normalized)) {
    return "builder";
  }
  return fallback;
}

export function friendlyBotName(
  raw: string | null | undefined,
  fallbackRole?: BotRole,
): string {
  const trimmed = raw?.trim() ?? "";
  if (trimmed && trimmed !== "custom") {
    if (ROLE_KEYS.has(trimmed)) {
      return ROLE_META[trimmed as Exclude<BotRole, "custom">].label;
    }
    if (!looksLikeInternalId(trimmed)) {
      return trimmed;
    }
  }
  const role = inferCanonicalBotRole(trimmed, fallbackRole ?? "custom");
  return role === "custom" ? "Team bot" : ROLE_META[role].label;
}

export function friendlyTaskTitle(
  raw: string | null | undefined,
  fallback: string,
): string {
  const trimmed = raw?.trim() ?? "";
  if (!trimmed || looksLikeInternalId(trimmed)) {
    return fallback;
  }
  return trimmed;
}

export function formatScrubbedError(raw: string | null | undefined): string | null {
  if (!raw) return null;
  const normalized = raw.trim().replace(/\s+/g, " ");
  if (!normalized || looksLikeInternalId(normalized)) return null;
  const scrubbed = normalized
    .replace(/\bsha256:[0-9a-f]{8,}\b/gi, "")
    .replace(/\b[0-9a-f]{40,64}\b/gi, "")
    .replace(/\s{2,}/g, " ")
    .replace(/\s+([.,;:])/g, "$1")
    .trim();
  if (!scrubbed || looksLikeInternalId(scrubbed)) return null;
  return scrubbed.length > 240 ? `${scrubbed.slice(0, 237)}...` : scrubbed;
}

const STATUS_TO_BOT_STATE: Record<PlainStatusKey, BotState> = {
  working: "working",
  waiting: "waiting",
  done: "idle",
  failed: "failed",
};

export function botStateForPlainStatus(status: PlainStatusKey): BotState {
  return STATUS_TO_BOT_STATE[status];
}
