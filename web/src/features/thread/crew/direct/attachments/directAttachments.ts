/** Addressed attachments for one direct recipient's draft: key, metadata, restored chips and validation helpers. */
import type { DirectBotAttachment } from "../../../../../generated/DirectBotAttachment";
import type { ShownAttachment } from "../../../composer/attachments/AttachmentStrip";
import type { DirectRecipient } from "../directModel";

/** W2's generated attachment snapshot is the one metadata shape for drafts, rows and failures. */
export type DirectAttachmentMeta = DirectBotAttachment;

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

