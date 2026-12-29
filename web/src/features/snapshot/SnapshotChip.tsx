import { Check, X } from "lucide-react";
import { useEffect, useRef, useState, type Ref } from "react";
import { Dialog } from "../../ui/Dialog";
import { NativeButton } from "../../ui/native";
import { ACCESSIBILITY_TEXT_WARNING, type SnapShotSource } from "./types";
import "./snapshot.css";

const timeOf = (at: string, seconds = false): string => {
  const date = new Date(at);
  if (Number.isNaN(date.getTime())) return "";
  return date.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit", hour12: false, ...(seconds ? { second: "2-digit" } : {}) });
};

const sizeOf = (source: SnapShotSource): string => {
  if (source.width === undefined || source.height === undefined) return "";
  return `${source.width} × ${source.height}`;
};

function SelectionPreview({ preview }: { preview: string }) {
  const [actualSize, setActualSize] = useState(false);
  return (
    <div className="snapshot-review" tabIndex={actualSize ? 0 : undefined}>
      <button type="button" aria-label={actualSize ? "Fit selection" : "View selection at actual size"}
        onClick={() => setActualSize(!actualSize)} data-actual-size={actualSize || undefined}>
        <img src={preview} alt="Selected area" />
      </button>
    </div>
  );
}

/** The draft attachment chip: a capture is never sent by itself, and the person can open it and remove it. */
export function SnapshotDraftChip({
  chipRef,
  name,
  preview,
  source,
  onRemove,
  onRemoveText,
  disposable = false,
}: {
  chipRef?: Ref<HTMLDivElement>;
  name: string;
  preview: string | null;
  source: SnapShotSource;
  onRemove(): void;
  /** Drops the accessible text from this capture while the image stays. */
  onRemoveText?(): void;
  disposable?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [textGone, setTextGone] = useState(false);
  const doneRef = useRef<HTMLButtonElement>(null);
  const title = `Point and Chat · ${source.app_name}`;
  const size = sizeOf(source);
  const windowTitle = source.window_title === size ? "" : source.window_title;
  const summary = ["Not sent yet", windowTitle, size, timeOf(source.captured_at)].filter(Boolean).join(" · ");
  const text = textGone ? undefined : source.accessible_text;
  useEffect(() => {
    if (!open || text) return;
    const active = document.activeElement;
    if (!active || active === document.body || active === document.documentElement) {
      doneRef.current?.focus({ preventScroll: true });
    }
  }, [open, text]);
  return (
    <>
      <div ref={chipRef} className="pb-snap snapshot-chip" data-name={name}>
        <button type="button" className="snapshot-thumb" aria-label="Show Point and Chat details" onClick={() => setOpen(true)}>
          {preview ? <img src={preview} alt="" width={56} height={38} /> : <span className="snapshot-thumb-empty" aria-hidden />}
        </button>
        <div className="snapshot-chip-text">
          <b>
            <button type="button" className="snapshot-chip-title" onClick={() => setOpen(true)}>{title}</button>
          </b>
          <small>{disposable ? source.window_title : summary}</small>
        </div>
        <NativeButton
          variant="ghost"
          size="sm"
          className={disposable ? undefined : "snapshot-chip-remove"}
          aria-label={disposable ? "Discard" : `Remove ${title}`}
          icon={disposable ? undefined : <X size={13} aria-hidden />}
          onClick={onRemove}
        >{disposable ? "Discard" : null}</NativeButton>
      </div>
      {open ? (
        <Dialog className="snapshot-details" title="Point and Chat details" onClose={() => setOpen(false)} footer={<NativeButton ref={doneRef} onClick={() => setOpen(false)}>Done</NativeButton>}>
          {preview && <SelectionPreview preview={preview} />}
          <div className="snapshot-detail-head">
            <span>
              <b>{source.app_name}</b>
              {windowTitle && <small>{windowTitle}</small>}
              <small>Captured {timeOf(source.captured_at, true)} · Not sent yet</small>
            </span>
          </div>
          <dl className="snapshot-detail-rows">
            <div><dt>App name</dt><dd>{source.app_name}</dd></div>
            {windowTitle && <div><dt>Window title</dt><dd>{windowTitle}</dd></div>}
            {source.app_id ? <div><dt>App id</dt><dd>{source.app_id}</dd></div> : null}
            <div><dt>Size and time</dt><dd>{[size, `captured ${timeOf(source.captured_at, true)}`].filter(Boolean).join(" · ")}</dd></div>
          </dl>
          {text ? (
            <div className="snapshot-accessibility">
              <div className="snapshot-accessibility-head">
                <b>Accessibility text</b>
                <NativeButton size="sm" onClick={() => { setTextGone(true); onRemoveText?.(); }}>Remove text</NativeButton>
              </div>
              <pre tabIndex={0}>{text}</pre>
              <small>{ACCESSIBILITY_TEXT_WARNING}</small>
            </div>
          ) : null}
        </Dialog>
      ) : null}
    </>
  );
}

/** The chip while the shell is reading the window; Cancel asks it to stop and keeps no image. */
export function SnapshotCapturingChip({ onCancel }: { onCancel(): void }) {
  return (
    <div className="pb-snap snapshot-chip snapshot-capturing" role="status">
      <span className="snapshot-thumb"><i className="spin snapshot-spin" aria-label="Working" /></span>
      <div className="snapshot-chip-text">
        <b>Point and Chat</b>
        <small>Capturing · gives up after 2 minutes</small>
      </div>
      <NativeButton
        variant="ghost"
        size="sm"
        className="snapshot-chip-remove"
        aria-label="Cancel capture"
        icon={<X size={13} aria-hidden />}
        onClick={onCancel}
      />
    </div>
  );
}

/** The shell's success mark, for the setup dialog's test capture row. */
export const SnapshotWorks = () => <span className="snapshot-works"><Check size={13} aria-hidden />Works</span>;
