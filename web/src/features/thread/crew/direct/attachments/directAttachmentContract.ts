/**
 * Adapter for W2's direct bot-message attachment contract (v1). The capability read, DTO metadata,
 * caps and server refusal copy live here; no per-provider gating is guessed in the UI.
 */
import type { DirectAttachmentCapabilities } from "../../../../../generated/DirectAttachmentCapabilities";
import type { DirectAttachmentKind } from "../../../../../generated/DirectAttachmentKind";
import type { DirectBotAttachment } from "../../../../../generated/DirectBotAttachment";
import type { DirectAttachmentMeta } from "./directAttachments";

export type { DirectAttachmentCapabilities, DirectAttachmentKind };

/** W2's exact 422 copy when an attachment would ride a text-only steer. */
export const DIRECT_ATTACHMENT_STEER_COPY = "Attachments can't ride a steer. Send or queue the message instead.";

const finish = (text: string): string => (/[.!?]$/.test(text) ? text : `${text}.`);
const reasonText = (reason: string | null | undefined): string => (reason ?? "").trim();

/** True when the chosen bot can receive this kind (unknown capability leaves the server the authority). */
export function attachmentKindAllowed(capability: DirectAttachmentCapabilities | null, kind: DirectAttachmentKind): boolean {
  return capability === null || (capability.supported && capability.kinds.includes(kind));
}

/** True when the bot can receive no attachments at all. */
export function attachmentKindsUnavailable(capability: DirectAttachmentCapabilities | null): boolean {
  return capability !== null && (!capability.supported || capability.kinds.length === 0);
}

/** Honest copy when the bot cannot receive attachments at all; W2's reason is shown verbatim. */
export function directAttachmentUnsupportedCopy(capability: DirectAttachmentCapabilities, botName: string): string {
  return `Attachments can’t be sent to ${botName}: ${finish(reasonText(capability.reason) || "this bot can’t receive attachments")}`;
}

/** Honest copy when one kind is refused; W2's reason is shown verbatim, never a guessed provider table. */
export function directAttachmentKindCopy(capability: DirectAttachmentCapabilities, kind: DirectAttachmentKind, botName: string): string {
  const noun = kind === "image" ? "Images" : "Files";
  const why = reasonText(capability.reason);
  return why ? `${noun} can’t be sent to ${botName}: ${finish(why)}` : `${noun} can’t be sent to ${botName}.`;
}

const mib = (bytes: number): number => Math.max(1, Math.round(bytes / (1024 * 1024)));

/** W2's pre-enqueue cap copy, enforced client-side for a nice early error; the server stays the authority. */
export function directAttachmentCountCopy(maxCount: number): string {
  return `A direct message can carry up to ${maxCount} attachments.`;
}
export function directAttachmentImageLimitCopy(bytes: number): string {
  return `Images can be up to ${mib(bytes)} MiB.`;
}
export function directAttachmentFileLimitCopy(bytes: number): string {
  return `Files can be up to ${mib(bytes)} MiB.`;
}
export function directAttachmentTotalLimitCopy(bytes: number): string {
  return `Attachments in one direct message can total up to ${mib(bytes)} MiB.`;
}

/** A W2 pre-enqueue refusal code and whether it means the message was not accepted (never uncertain). */
export const DIRECT_ATTACHMENT_REFUSAL_CODES: readonly string[] = [
  "unsupported_attachment_kind",
  "attachments_unsupported",
  "attachment_limit",
  "invalid_request",
  "invalid_input",
];

const isKind = (value: unknown): value is DirectAttachmentKind => value === "file" || value === "image";

/** Validates the capability read; malformed data is treated as unknown (the service still validates sends). */
export function normalizeDirectAttachmentCapabilities(raw: unknown): DirectAttachmentCapabilities {
  if (typeof raw !== "object" || raw === null || Array.isArray(raw)) throw new Error("Direct attachment capabilities are missing.");
  const value = raw as Record<string, unknown>;
  const kinds = Array.isArray(value.kinds) ? value.kinds.filter(isKind) : [];
  if (typeof value.supported !== "boolean") throw new Error("Direct attachment capabilities are missing supported.");
  if (!Array.isArray(value.kinds)) throw new Error("Direct attachment capabilities are missing kinds.");
  const count = (field: string): number => (typeof value[field] === "number" && Number.isFinite(value[field]) && (value[field] as number) >= 0 ? value[field] as number : 0);
  const reason = typeof value.reason === "string" && value.reason.trim() !== "" ? value.reason.trim() : null;
  return {
    supported: value.supported,
    kinds,
    max_count: count("max_count"),
    max_image_bytes: count("max_image_bytes"),
    max_file_bytes: count("max_file_bytes"),
    max_total_bytes: count("max_total_bytes"),
    ...(reason ? { reason } : {}),
  };
}

const metaOf = (raw: DirectBotAttachment | null | undefined): DirectAttachmentMeta | null => {
  if (!raw || typeof raw.id !== "string" || typeof raw.name !== "string" || !isKind(raw.kind)) return null;
  if (typeof raw.mime !== "string" || typeof raw.size !== "number" || !Number.isFinite(raw.size)) return null;
  return { id: raw.id, name: raw.name, mime: raw.mime, size: Math.max(0, raw.size), kind: raw.kind };
};

/** Metadata-only attachments on a durable direct-message row (queued, edited, removed, declined): W2's snapshot. */
export function directMessageAttachments(message: { attachments?: readonly DirectBotAttachment[] } | null | undefined): DirectAttachmentMeta[] {
  if (!message?.attachments) return [];
  return message.attachments.map(metaOf).filter((entry): entry is DirectAttachmentMeta => entry !== null);
}
