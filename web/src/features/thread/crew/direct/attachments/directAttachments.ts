/** Addressed attachments for one direct recipient's draft: key, metadata, restored chips and validation helpers. */
import type { ShownAttachment } from "../../../composer/attachments/AttachmentStrip";
import type { DirectRecipient } from "../directModel";

export interface DirectAttachmentMeta {
  id: string;
  name: string;
  mime: string;
  /** Bytes; 0 when the service did not report a size. */
  size: number;
  /** W2's kind snapshot; absent for metadata restored from older local drafts (derived from mime). */
  kind?: "file" | "image";
}

/** Project + parent thread + recipient + target bot: switching recipient or bot never moves an attachment. */
export function directAttachmentKey(input: { projectId: string; parentThreadId: string; recipient: DirectRecipient; botId: string }): string {
  return [input.projectId, input.parentThreadId, "attach", input.recipient, input.botId].join("|");
}

/** The metadata kept beside the draft and passed to failure rows for honest chips and retries. */
export function attachmentMetaOf(entry: Pick<ShownAttachment, "name" | "id" | "file">): DirectAttachmentMeta | null {
  if (!entry.id) return null;
  const kind = entry.file.type.startsWith("image/") ? "image" as const : "file" as const;
  return {
    id: entry.id,
    name: entry.name,
    mime: entry.file.type || "",
    size: Number.isFinite(entry.file.size) ? entry.file.size : 0,
    kind,
  };
}

/** Uploaded, non-failed attachments in shelf order; these are what a send (or retry) references. */
export function readyAttachmentMetas(attachments: readonly ShownAttachment[]): DirectAttachmentMeta[] {
  return attachments
    .filter((entry) => entry.id !== null && !entry.failure)
    .map(attachmentMetaOf)
    .filter((entry): entry is DirectAttachmentMeta => entry !== null);
}

export function attachmentIdsOf(metas: readonly DirectAttachmentMeta[]): string[] {
  return metas.map((meta) => meta.id);
}

export function sameAttachmentIds(a: readonly string[], b: readonly string[]): boolean {
  return a.length === b.length && a.every((id, index) => id === b[index]);
}

/** A persisted uploaded attachment becomes a metadata chip again after a reload (no File/thumbnail survives). */
export function restoreShownAttachment(meta: DirectAttachmentMeta): ShownAttachment {
  const mime = meta.mime || (meta.kind === "image" ? "image/*" : "");
  const file = new File([], meta.name, { type: mime });
  try {
    Object.defineProperty(file, "size", { value: meta.size });
  } catch {
    // Older engines refuse redefining size; the chip still carries name and kind.
  }
  return { key: "stored:" + meta.id, file, name: meta.name, preview: null, id: meta.id, failure: null };
}

export function restoreShownAttachments(metas: readonly DirectAttachmentMeta[]): ShownAttachment[] {
  return metas.map(restoreShownAttachment);
}

/** Exposes a W2-shape attachment (e.g. from a bot row) as metadata without trusting extra fields. */
export function attachmentMetaFromWire(raw: { id: string; name: string; mime?: string | null; size?: number | null; kind?: "file" | "image" | null }): DirectAttachmentMeta {
  return {
    id: raw.id,
    name: raw.name,
    mime: raw.mime ?? "",
    size: typeof raw.size === "number" && Number.isFinite(raw.size) ? raw.size : 0,
    ...(raw.kind === "file" || raw.kind === "image" ? { kind: raw.kind } : {}),
  };
}
