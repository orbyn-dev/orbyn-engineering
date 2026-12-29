import { Image as ImageIcon, RotateCcw, X } from "lucide-react";
import { useLayoutEffect, useMemo, useRef, type Dispatch, type Ref, type SetStateAction } from "react";
import { attachmentKindOf, attachmentMetaText } from "./attachmentMeta";
import type { ConversionKind } from "./photoConversion";
import { SnapshotDraftChip, useSnapshot, type SnapShotDraft } from "../../../snapshot";
import { focusIfDropped, useListRemovalFocus } from "../../focus/focusRestore";

/** A photo the service is converting or shrinking (parity B8, hidden until core does it): what it is doing and the line to say so. */
export interface PhotoConversion {
  kind: ConversionKind;
  phase: "converting" | "converted" | "failed";
  /** The one line under the name. Empty when failed: the reason is the failure. */
  note: string;
}

/** A file on its way to the service: `id` once kept, `failure` if it was refused. */
export interface ShownAttachment {
  key: string;
  file: File;
  stored?: { mime: string; size: number };
  name: string;
  /** An object URL for images added here, so the shelf can show them. */
  preview: string | null;
  id: string | null;
  failure: string | null;
  conversion?: PhotoConversion;
  /** A Snap Shot draft: where it came from, and the shell's id for a discard when the person removes it. */
  snapshot?: Pick<SnapShotDraft, "source" | "captureId" | "recipient">;
}

function PhotoChip({
  ref,
  file,
  retry,
  cancel,
  remove,
}: {
  ref?: Ref<HTMLLIElement>;
  file: ShownAttachment & { conversion: PhotoConversion };
  retry(): void;
  cancel(): void;
  remove(): void;
}) {
  const { phase, kind } = file.conversion;
  return (
    <li ref={ref} data-photo="" data-conversion={phase} data-failed={phase === "failed" || undefined}>
      <span className="photo-box">
        {phase === "converting" ? (
          <i className="spin photo-spin" aria-label="Working" />
        ) : file.preview ? (
          <img src={file.preview} alt="" className="attachment-thumb" width={28} height={28} />
        ) : (
          <ImageIcon size={14} aria-hidden />
        )}
      </span>
      <span className="photo-text">
        <span className="photo-name">{file.name}</span>
        {phase === "failed" ? (
          <span className="photo-line photo-failure" role="alert">
            {file.failure}
          </span>
        ) : (
          <span className="photo-line" role={phase === "converting" ? "status" : undefined}>
            {file.conversion.note}
          </span>
        )}
      </span>
      {phase === "failed" ? (
        <button type="button" className="photo-retry" aria-label={`Retry ${file.name}`} onClick={retry}>
          <RotateCcw size={12} aria-hidden />
        </button>
      ) : null}
      {phase === "converting" ? (
        <button type="button" aria-label={`Cancel ${kind === "convert" ? "converting" : "shrinking"} ${file.name}`} onClick={cancel}>
          <X size={12} aria-hidden />
        </button>
      ) : (
        <button type="button" aria-label={`Remove ${file.name}`} onClick={remove}>
          <X size={12} aria-hidden />
        </button>
      )}
    </li>
  );
}

export function AttachmentStrip({
  attachments,
  setAttachments,
  startUpload,
  cancel,
  onRemoveSnapshotText,
  showMeta = false,
}: {
  attachments: ShownAttachment[];
  setAttachments: Dispatch<SetStateAction<ShownAttachment[]>>;
  startUpload(entry: ShownAttachment): void;
  /** Ends a conversion in flight and drops its chip. Without it a converting chip can only be removed. */
  cancel?(entry: ShownAttachment): void;
  /** Drops accessible text from the local capture before submission. */
  onRemoveSnapshotText?(entry: ShownAttachment): void;
  /** Direct composer: name · size · kind with an image glyph when no thumbnail survived a reload. */
  showMeta?: boolean;
}) {
  const listRef = useRef<HTMLUListElement>(null);
  const keys = useMemo(() => attachments.map((entry) => entry.key), [attachments]);
  const removeFocus = useListRemovalFocus(keys, "attachments", undefined, true);
  const retryKeyRef = useRef<string | null>(null);

  useLayoutEffect(() => {
    const key = retryKeyRef.current;
    if (!key) return;
    const current = attachments.find((entry) => entry.key === key);
    if (current && (current.failure !== null || current.conversion?.phase === "failed")) return;
    retryKeyRef.current = null;
    focusIfDropped(removeFocus.row(key)?.querySelector<HTMLElement>("button:not(:disabled)"));
  }, [attachments, removeFocus]);

  const retryEntry = (file: ShownAttachment) => { if (removeFocus.row(file.key)?.contains(document.activeElement)) retryKeyRef.current = file.key; startUpload(file); };
  const remove = (key: string, index: number) => { removeFocus.arm(key, index, listRef.current); setAttachments((current) => current.filter((entry) => entry.key !== key)); };
  return (
    <ul ref={listRef} className="attachment-strip" aria-label="Attachments">
      {attachments.map((file, index) =>
        file.snapshot ? (
          <li key={file.key} ref={removeFocus.bind(file.key)} className="attachment-snapshot">
            <SnapshotDraftChip
              name={file.name}
              preview={file.preview}
              source={file.snapshot.source}
              onRemove={() => {
                void useSnapshot.getState().discard(file.snapshot!.captureId);
                if (file.preview) URL.revokeObjectURL(file.preview);
                remove(file.key, index);
              }}
              onRemoveText={() => onRemoveSnapshotText?.(file)}
            />
          </li>
        ) : file.conversion ? (
          <PhotoChip
            key={file.key}
            ref={removeFocus.bind(file.key)}
            file={{ ...file, conversion: file.conversion }}
            retry={() => retryEntry(file)}
            cancel={() => { removeFocus.arm(file.key, index, listRef.current); if (cancel) cancel(file); else setAttachments((current) => current.filter((entry) => entry.key !== file.key)); }}
            remove={() => remove(file.key, index)}
          />
        ) : (
          <li key={file.key} ref={removeFocus.bind(file.key)} data-failed={file.failure !== null || undefined} data-photo={file.preview ? "" : undefined} data-kind={showMeta ? attachmentKindOf(file.file) : undefined}>
            {file.preview ? (
              <img src={file.preview} alt="" className="attachment-thumb" width={28} height={28} />
            ) : showMeta && attachmentKindOf(file.file) === "image" ? (
              <ImageIcon size={14} aria-hidden />
            ) : null}
            <span title={file.failure ?? undefined}>{file.name}</span>
            {showMeta ? <span className="attachment-meta">{attachmentMetaText(file.file)}</span> : null}
            {file.failure ? (
              <>
                <span className="attachment-failure" role="alert">
                  {file.failure}
                </span>
                <button type="button" aria-label={`Retry ${file.name}`} onClick={() => retryEntry(file)}>
                  <RotateCcw size={12} aria-hidden />
                </button>
              </>
            ) : file.id === null ? (
              <span className="sr-only" role="status">
                Uploading
              </span>
            ) : null}
            <button type="button" aria-label={`Remove ${file.name}`} onClick={() => remove(file.key, index)}>
              <X size={12} aria-hidden />
            </button>
          </li>
        ),
      )}
    </ul>
  );
}
