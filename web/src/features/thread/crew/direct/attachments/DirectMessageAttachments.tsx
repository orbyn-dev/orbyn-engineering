/** Metadata-only attachment chips for durable direct rows (queued, edited, removed, failed): name · size · kind. */
import { Image as ImageIcon } from "lucide-react";
import { attachmentKindOf, attachmentMetaText } from "../../../composer/attachments/attachmentMeta";
import type { DirectAttachmentMeta } from "./directAttachments";

export function DirectMessageAttachments({ attachments, label }: { attachments: readonly DirectAttachmentMeta[]; label: string }) {
  if (attachments.length === 0) return null;
  return (
    <ul className="crew-msg-attachments" aria-label={label}>
      {attachments.map((meta) => {
        const kind = meta.kind ?? attachmentKindOf({ type: meta.mime });
        const text = attachmentMetaText({ type: kind === "image" ? meta.mime || "image/*" : meta.mime, size: meta.size });
        return (
          <li key={meta.id} data-kind={kind}>
            {kind === "image" ? <ImageIcon size={12} aria-hidden /> : null}
            <span className="crew-msg-attachment-name">{meta.name}</span>
            <span className="crew-msg-attachment-meta">{text}</span>
          </li>
        );
      })}
    </ul>
  );
}
