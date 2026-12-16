/** Shared chip metadata for composer attachments: image or file, with a human size. */
import { formatBytes } from "../../../../lib/format";

export function attachmentKindOf(file: Pick<File, "type">): "image" | "file" {
  return file.type.startsWith("image/") ? "image" : "file";
}

export function attachmentMetaText(file: Pick<File, "type" | "size">): string {
  return `${attachmentKindOf(file) === "image" ? "Image" : "File"} · ${formatBytes(file.size)}`;
}
