import type { ClipboardEvent } from "react";

export const UNREADABLE_IMAGE = "Couldn’t read the pasted image. Copy it again or use Attach files.";

/** Clipboard files and items can describe the same screenshot. Read only one representation during the paste event. */
export function pasteFiles(
  event: ClipboardEvent<HTMLTextAreaElement>,
  attach: (files: File[]) => void,
  setError: (message: string) => void,
) {
  const files = Array.from(event.clipboardData.files);
  let unreadable = false;
  if (!files.length) {
    for (const item of event.clipboardData.items ?? []) {
      if (item.kind !== "file" || !item.type.startsWith("image/")) continue;
      try {
        const file = item.getAsFile();
        if (file) files.push(file);
        else unreadable = true;
      } catch {
        unreadable = true;
      }
    }
  }
  if (files.length) {
    event.preventDefault();
    attach(files);
  }
  if (unreadable) setError(UNREADABLE_IMAGE);
  return files.length > 0;
}
