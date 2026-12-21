import type { ClipboardEvent, MutableRefObject } from "react";
import { readThreadFile } from "../../api";
import { pasteFiles } from "../../../../product/composer/clipboard/pasteFiles";
import {
  CHIP_MIME,
  chipsFromClipboard,
  fileExcerpt,
  languageForPath,
  refillExcerpts,
  type ComposerChip,
} from "../../../../product/composer/composerContext";
import { LARGE_PASTE_BYTES } from "./composerInput";

/** Paste in the field: carried chips, files, or a long text kept as an attachment. */
export function handleComposerPaste(
  event: ClipboardEvent<HTMLTextAreaElement>,
  {
    thread,
    shiftPaste,
    addChips,
    upload,
    setError,
    onTextPaste,
  }: {
    thread: { id: string };
    shiftPaste: MutableRefObject<boolean>;
    addChips(threadId: string, chips: ComposerChip[]): void;
    upload(files: FileList | File[] | null): void;
    setError(message: string): void;
    /** Optional interceptor for plain-text paste (both short and large). Return true to halt insertion/upload. */
    onTextPaste?(text: string, meta: { asAttachment: boolean }): boolean;
  },
) {
  const carried = chipsFromClipboard({
    json: event.clipboardData.getData(CHIP_MIME),
    html: event.clipboardData.getData("text/html"),
  });
  if (carried) {
    event.preventDefault();
    void refillExcerpts(carried, async (chip) => {
      const found = chip.repoId === undefined ? await readThreadFile(thread.id, chip.path) : await readThreadFile(thread.id, chip.path, undefined, chip.repoId);
      return { text: fileExcerpt(found.content, null), language: languageForPath(chip.path) };
    }).then((filled) => addChips(thread.id, filled));
    return;
  }
  if (pasteFiles(event, upload, setError)) return;
  const text = event.clipboardData?.getData?.("text/plain") ?? "";
  const asAttachment = text.length >= LARGE_PASTE_BYTES && !shiftPaste.current;
  if (text && onTextPaste?.(text, { asAttachment })) {
    event.preventDefault();
    shiftPaste.current = false;
    return;
  }
  if (asAttachment) {
    event.preventDefault();
    upload([new File([text], "pasted-text.txt", { type: "text/plain" })]);
  }
  shiftPaste.current = false;
}
