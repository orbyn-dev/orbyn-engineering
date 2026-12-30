import { useEffect, useRef } from "react";
import { useAttachmentShelf } from "./useAttachmentShelf";
import { api } from "../../api";
import type { Thread } from "../../../../api/types";
import { formatBytes } from "../../../../lib/format";
import { toFailure } from "../../../../lib/useAsync";
import { canDrawImageThumbnail } from "../../../../product/projects/projectImagePreview";
import type { ShownAttachment } from "./AttachmentStrip";
import { conversionKindOf, photoConversionApi, type ConversionKind, type ConvertedPhoto } from "./photoConversion";

const REFUSALS: Record<string, string> = {
  unreadable_image: "Couldn’t convert this photo. It may be damaged.",
  still_too_large: "Still over 10 MiB after shrinking. Pick a smaller photo.",
};

const workingNote = (kind: ConversionKind, file: File) =>
  kind === "convert" ? "Converting photo…" : `Shrinking photo · ${formatBytes(file.size)}…`;

/** What was done to a kept photo. `none` is not reached for a file this composer flags, but the contract allows it. */
const doneNote = (done: Pick<ConvertedPhoto, "action" | "size" | "original_size">) =>
  done.action === "converted"
    ? `Converted to JPEG · ${formatBytes(done.size)}`
    : done.action === "shrunk"
      ? `Shrunk from ${formatBytes(done.original_size)} to ${formatBytes(done.size)}`
      : `Ready · ${formatBytes(done.size)}`;

/** Ordinary files upload independently. Snapshots stay local until Send. */
export function useAttachments(thread: Thread, setError: (message: string | null) => void, session?: string) {
  const [attachments, setAttachments, getAttachments] = useAttachmentShelf(session);
  const filePicker = useRef<HTMLInputElement>(null);
  const uploading = attachments.some((file) => !file.snapshot && file.id === null);
  /** The conversions in flight, so a cancel (or leaving the thread) ends the request. */
  const running = useRef(new Map<string, AbortController>());
  useEffect(() => {
    const live = running.current;
    return () => {
      if (session && live.size > 0) {
        setAttachments((files) => files.map((file) => live.has(file.key) && file.conversion && !file.id
          ? { ...file, failure: "Conversion interrupted. Retry to attach.", conversion: { ...file.conversion, phase: "failed" } }
          : file));
      }
      live.forEach((control) => control.abort());
      live.clear();
    };
  }, [session, setAttachments]);

  const startUpload = (entry: ShownAttachment) => {
    const settle = (patch: Partial<ShownAttachment>) =>
      setAttachments((current) => current.map((file) => (file.key === entry.key ? { ...file, ...patch } : file)));
    if (entry.conversion) {
      const client = photoConversionApi();
      const { kind } = entry.conversion;
      const control = new AbortController();
      running.current.set(entry.key, control);
      settle({ failure: null, conversion: { kind, phase: "converting", note: workingNote(kind, entry.file) } });
      client.convert(thread.id, entry.file, control.signal).then(
        (done) => {
          if (control.signal.aborted) return;
          settle({
            id: done.id,
            name: done.name,
            stored: { mime: done.action === "converted" ? "image/jpeg" : entry.file.type, size: done.size },
            conversion: {
              kind,
              phase: "converted",
              note: doneNote(done),
            },
          });
        },
        (failure: unknown) => {
          if (control.signal.aborted) return;
          const known = toFailure(failure);
          settle({ failure: REFUSALS[known.code] ?? known.message, conversion: { kind, phase: "failed", note: "" } });
        },
      ).finally(() => running.current.delete(entry.key));
      return;
    }
    settle({ failure: null });
    api.uploadAttachment(thread.id, entry.file).then(
      (kept) => settle({ id: kept.id, name: kept.name, stored: { mime: kept.mime, size: Number(kept.size) } }),
      (failure: unknown) => settle({ failure: toFailure(failure).message }),
    );
  };

  /** Ends a conversion and takes its chip off the shelf. */
  const cancel = (entry: ShownAttachment) => {
    running.current.get(entry.key)?.abort();
    running.current.delete(entry.key);
    setAttachments((current) => current.filter((file) => file.key !== entry.key));
  };

  /** Each file starts at once and ends up kept or refused on its own. */
  const upload = (files: FileList | File[] | null) => {
    const selected = files ? Array.from(files) : [];
    if (filePicker.current) filePicker.current.value = "";
    if (selected.length === 0) return;
    setError(null);
    const added: ShownAttachment[] = selected.map((file) => {
      const kind = conversionKindOf(file);
      return {
        key: crypto.randomUUID(),
        file,
        name: file.name,
        // A photo the browser cannot draw, or one going through conversion, shows no thumbnail until it is ready.
        preview: canDrawImageThumbnail(file) && kind !== "convert" ? URL.createObjectURL(file) : null,
        id: null,
        failure: null,
        ...(kind ? { conversion: { kind, phase: "converting" as const, note: workingNote(kind, file) } } : {}),
      };
    });
    setAttachments((current) => [...current, ...added]);
    added.forEach(startUpload);
  };

  return { attachments, setAttachments, getAttachments, filePicker, uploading, startUpload, upload, cancel };
}
