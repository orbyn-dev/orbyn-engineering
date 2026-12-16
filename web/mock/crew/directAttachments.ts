// Round-16 mock for W2's direct-bot attachments contract: capability read, parent-thread upload
// metadata, and send/limit/kind validation. Types are generated from W2's Rust contract; no bytes or paths.
import type { DirectAttachmentCapabilities } from "../../src/generated/DirectAttachmentCapabilities.ts";
import type { DirectAttachmentKind } from "../../src/generated/DirectAttachmentKind.ts";
import type { DirectBotAttachment } from "../../src/generated/DirectBotAttachment.ts";
export type { DirectAttachmentCapabilities, DirectAttachmentKind, DirectBotAttachment };

export interface UploadedAttachment extends DirectBotAttachment {
  thread_id: string;
  created_at: string;
}

export const DIRECT_ATTACHMENT_CAPS = {
  max_count: 10,
  max_image_bytes: 10_485_760,
  max_file_bytes: 52_428_800,
  max_total_bytes: 83_886_080,
} as const;

export const FILE_ONLY_REASON = "This bot's engine can't take image attachments; files are delivered as readable paths.";
export const ATTACHMENTS_STEER_MESSAGE = "Attachments can't ride a steer. Send or queue the message instead.";
const UNSUPPORTED_KIND_MESSAGE = "This bot's engine can't take image attachments. Attach files instead, or choose a bot that accepts images.";
const NOT_READY_MESSAGE = "That attachment is not ready.";

/** The QA/test uploads W9 uses; other names get deterministic metadata from their extension. */
const KNOWN_UPLOADS: Record<string, Omit<DirectBotAttachment, "kind"> & { kind: DirectAttachmentKind }> = {
  "keyboard-focus.png": { id: "att-qa-1", name: "keyboard-focus.png", mime: "image/png", size: 245_760, kind: "image" },
  "focus-trace.log": { id: "att-qa-2", name: "focus-trace.log", mime: "text/plain", size: 18_432, kind: "file" },
  "keyboard-spec.png": { id: "att-qa-3", name: "keyboard-spec.png", mime: "image/png", size: 245_760, kind: "image" },
  // Limit fixtures for the mock's 422 paths (W2 caps: image 10 MiB, file 50 MiB, total 80 MiB).
  "huge-image.png": { id: "att-limit-image", name: "huge-image.png", mime: "image/png", size: 10_485_761, kind: "image" },
  "huge-file.bin": { id: "att-limit-file", name: "huge-file.bin", mime: "application/octet-stream", size: 52_428_801, kind: "file" },
  "large-a.bin": { id: "att-total-a", name: "large-a.bin", mime: "application/octet-stream", size: 45_000_000, kind: "file" },
  "large-b.bin": { id: "att-total-b", name: "large-b.bin", mime: "application/octet-stream", size: 45_000_000, kind: "file" },
};

function metadataOf(name: string): { mime: string; kind: DirectAttachmentKind; size: number } {
  const lower = name.toLowerCase();
  if (/\.(png|jpe?g|gif|webp|heic|heif)$/.test(lower)) {
    const mime = lower.endsWith(".png") ? "image/png" : lower.endsWith(".gif") ? "image/gif" : lower.endsWith(".webp") ? "image/webp" : "image/jpeg";
    return { mime, kind: "image", size: 245_760 };
  }
  if (/\.(log|txt|md|json|csv)$/.test(lower)) {
    const mime = lower.endsWith(".json") ? "application/json" : lower.endsWith(".csv") ? "text/csv" : "text/plain";
    return { mime, kind: "file", size: 18_432 };
  }
  return { mime: "application/octet-stream", kind: "file", size: 4_096 };
}

/** Capability for a bot's engine: codex/pi/cursor/muse take images; others receive files only, with the reason. */
export function capabilityForProvider(provider: string | null | undefined): DirectAttachmentCapabilities {
  const imageCapable = provider === "codex" || provider === "pi" || provider === "cursor" || provider === "muse";
  return {
    supported: true,
    kinds: imageCapable ? ["file", "image"] : ["file"],
    ...DIRECT_ATTACHMENT_CAPS,
    ...(imageCapable ? {} : { reason: FILE_ONLY_REASON }),
  };
}

/** Registers an upload on its parent thread; a known QA name keeps a stable id, other names get att-up-N. */
export function registerUpload(store: UploadedAttachment[], threadId: string, name: string, now: string): UploadedAttachment {
  const existing = store.find((entry) => entry.thread_id === threadId && entry.name === name);
  if (existing) return existing;
  const known = KNOWN_UPLOADS[name];
  let id: string;
  if (known) {
    id = known.id;
  } else {
    let next = store.length + 1;
    do {
      id = "att-up-" + next;
      next += 1;
    } while (store.some((entry) => entry.id === id));
  }
  const meta = known ?? { id, name, ...metadataOf(name) };
  const attachment: UploadedAttachment = { ...meta, id, name, thread_id: threadId, created_at: now };
  store.push(attachment);
  return attachment;
}

export interface DirectAttachmentRefusal {
  ok: false;
  status: number;
  code: string;
  message: string;
}

export type DirectAttachmentResolution =
  | { ok: true; snapshots: DirectBotAttachment[] }
  | DirectAttachmentRefusal;

/** Validates a direct message's attachment ids against the parent thread, caps and the bot's accepted kinds. */
export function resolveDirectAttachments(
  ids: readonly string[],
  threadId: string,
  capability: DirectAttachmentCapabilities,
  store: readonly UploadedAttachment[],
): DirectAttachmentResolution {
  const resolved = ids.map((id) => store.find((entry) => entry.id === id && entry.thread_id === threadId));
  if (resolved.some((entry) => entry === undefined)) {
    return { ok: false, status: 400, code: "invalid_request", message: NOT_READY_MESSAGE };
  }
  const items = resolved as UploadedAttachment[];
  if (items.length > capability.max_count) {
    return { ok: false, status: 422, code: "attachment_limit", message: "A direct message can carry up to " + capability.max_count + " attachments." };
  }
  if (items.some((entry) => !capability.kinds.includes(entry.kind))) {
    return { ok: false, status: 422, code: "unsupported_attachment_kind", message: UNSUPPORTED_KIND_MESSAGE };
  }
  if (items.some((entry) => entry.kind === "image" && entry.size > capability.max_image_bytes)) {
    return { ok: false, status: 422, code: "attachment_limit", message: "Images can be up to " + Math.round(capability.max_image_bytes / (1024 * 1024)) + " MiB." };
  }
  if (items.some((entry) => entry.kind === "file" && entry.size > capability.max_file_bytes)) {
    return { ok: false, status: 422, code: "attachment_limit", message: "Files can be up to " + Math.round(capability.max_file_bytes / (1024 * 1024)) + " MiB." };
  }
  if (items.reduce((total, entry) => total + entry.size, 0) > capability.max_total_bytes) {
    return { ok: false, status: 422, code: "attachment_limit", message: "Attachments in one direct message can total up to " + Math.round(capability.max_total_bytes / (1024 * 1024)) + " MiB." };
  }
  return {
    ok: true,
    snapshots: items.map((entry) => ({ id: entry.id, name: entry.name, mime: entry.mime, size: entry.size, kind: entry.kind })),
  };
}
