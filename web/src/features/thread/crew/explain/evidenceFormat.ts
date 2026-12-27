import type { JsonValue } from "../../../../api/types";

export type EvidenceTone = "good" | "info" | "wait" | "muted" | "bad";

export type EvidenceLevel = "available" | "selected" | "included_by_orbyn" | "confirmed_by_provider" | "unknown";

const LEVELS: readonly EvidenceLevel[] = ["available", "selected", "included_by_orbyn", "confirmed_by_provider", "unknown"];

export const EVIDENCE_LEVEL_LABEL: Record<EvidenceLevel, string> = {
  available: "Available",
  selected: "Selected",
  included_by_orbyn: "Included by Orbyn",
  confirmed_by_provider: "Confirmed by provider",
  unknown: "Unknown",
};
export const EVIDENCE_LEVEL_TONE: Record<EvidenceLevel, EvidenceTone> = {
  available: "muted",
  selected: "info",
  included_by_orbyn: "info",
  confirmed_by_provider: "good",
  unknown: "muted",
};

export function asRecord(value: JsonValue | undefined | null): Record<string, JsonValue | undefined> | null;
export function asRecord(value: unknown): Record<string, unknown> | null;
export function asRecord(value: unknown): Record<string, unknown> | null {
  return value && typeof value === "object" && !Array.isArray(value)
    ? (value as Record<string, unknown>)
    : null;
}
export function asText(value: unknown): string | null {
  return typeof value === "string" && value.trim() ? value.trim() : null;
}
export function asNumber(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}
export function countOf(value: number | bigint | null | undefined): number | null {
  if (typeof value === "number" && Number.isFinite(value) && value >= 0) return value;
  if (typeof value === "bigint" && value >= 0n && value <= BigInt(Number.MAX_SAFE_INTEGER)) return Number(value);
  return null;
}
export function asStringList(value: JsonValue | undefined): string[] {
  return Array.isArray(value) ? value.filter((entry): entry is string => typeof entry === "string") : [];
}
export function digestLabel(value: string | null): string | null {
  if (!value) return null;
  if (value.length <= 12) return "sha256:" + value;
  return "sha256:" + value.slice(0, 8) + "…" + value.slice(-4);
}
export function levelOf(value: JsonValue | undefined): EvidenceLevel {
  return typeof value === "string" && (LEVELS as readonly string[]).includes(value) ? (value as EvidenceLevel) : "unknown";
}

const CONTROL_CHARS = /[\p{Cc}\p{Cf}]/u;

/** An instruction path we may show: relative, bounded, no control characters and no parent segments. */
export function safeRelativePath(value: string | null): string | null {
  if (!value) return null;
  if (value.length > 512 || CONTROL_CHARS.test(value)) return null;
  if (value.startsWith("/") || value.startsWith("\\") || /^[A-Za-z]:[\\/]/.test(value)) return null;
  if (value.split(/[\\/]/).includes("..")) return null;
  return value;
}

/** A display name or origin that carries no control characters or oversized text. */
export function safeText(value: string | null, max = 200): string | null {
  if (!value) return null;
  if (value.length > max || CONTROL_CHARS.test(value)) return null;
  return value;
}

const REASON_LABEL: Record<string, string> = {
  unreadable: "could not be read",
  too_large: "over the size limit",
  invalid_frontmatter: "invalid frontmatter",
  name_mismatch: "name mismatch",
  budget: "over budget",
  changed_during_read: "changed during read",
  not_utf8: "not UTF-8",
  limit_reached: "limit reached",
};

/** Hand-written omission reasons give their known words; an unknown reason is never echoed raw. */
export function omissionReason(value: string | null): string | null {
  if (!value) return null;
  return REASON_LABEL[value] ?? null;
}
