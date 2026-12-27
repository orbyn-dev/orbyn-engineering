import { Brain, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import type { MemoryEntry } from "../../generated/MemoryEntry";
import type { MemoryStatus } from "../../generated/MemoryStatus";
import type { UpdateMemoryInput } from "../../generated/UpdateMemoryInput";
import { relativeTime } from "../../lib/format";
import { toFailure } from "../../lib/useAsync";
import { navigate } from "../../product/state/route";
import { Field, IconButton } from "../../ui/controls";
import { NativeButton, StatusPill, type StatusPillTone } from "../../ui/native";

export const statusLabel: Record<MemoryStatus, string> = {
  approved: "Approved",
  pending: "Needs you",
  stale: "Stale",
};

export const statusTone: Record<MemoryStatus, StatusPillTone> = {
  approved: "done",
  pending: "waiting",
  stale: "idle",
};

export function formatStamp(iso: string | null | undefined): string {
  if (!iso) return "Not yet";
  const rel = relativeTime(iso);
  return rel || iso;
}

const hasOpenModal = () => Boolean(document.querySelector("dialog[open], [aria-modal='true']"));

const hasBlockingOverlay = () => {
  const live = ":not([data-closing]):not([inert])";
  return Boolean(
    document.querySelector(`dialog[open], [aria-modal='true'], [data-menu-root]${live}, [data-popover-root]${live}`),
  );
};

const restoreOpenerElement = (opener: HTMLElement | null) => {
  if (hasOpenModal()) return;
  if (opener && opener.isConnected && !opener.matches(":disabled")) {
    opener.focus({ preventScroll: true });
  }
};

export function MemoryDrawer({
  entry,
  projectName,
  readOnly,
  inline,
  onClose,
  onUpdate,
  onApprove,
  onDiscard,
  onForget,
}: {
  entry: MemoryEntry;
  projectName?: string | null;
  readOnly?: boolean;
  inline?: boolean;
  onClose(): void;
  onUpdate?(id: string, input: UpdateMemoryInput): Promise<void>;
  onApprove?(entry: MemoryEntry): Promise<void>;
  onDiscard?(entry: MemoryEntry): Promise<void>;
  onForget?(entry: MemoryEntry): void;
}) {
  const [editing, setEditing] = useState(false);
  const [title, setTitle] = useState(entry.title);
  const [lesson, setLesson] = useState(entry.lesson);
  const [why, setWhy] = useState(entry.why);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const drawerRef = useRef<HTMLElement | null>(null);
  const closeButtonRef = useRef<HTMLButtonElement | null>(null);
  const titleInputRef = useRef<HTMLInputElement | null>(null);
  const editButtonRef = useRef<HTMLButtonElement | null>(null);
  const openerRef = useRef<HTMLElement | null>(null);
  const focusInsideRef = useRef(false);
  const restoreEditFocusRef = useRef(false);

  const focusLostOrInside = () => {
    const active = document.activeElement;
    return !active || active === document.body || Boolean(drawerRef.current?.contains(active));
  };

  useEffect(() => {
    setEditing(false);
    setTitle(entry.title);
    setLesson(entry.lesson);
    setWhy(entry.why);
    setError(null);
  }, [entry.id, entry.title, entry.lesson, entry.why]);

  useEffect(() => {
    restoreEditFocusRef.current = false;
    if (hasOpenModal()) return;
    const active = document.activeElement;
    if (active instanceof HTMLElement && active !== document.body && !drawerRef.current?.contains(active)) {
      openerRef.current = active;
    }
    const closeButton = closeButtonRef.current;
    if (closeButton && closeButton.isConnected && !closeButton.disabled) {
      closeButton.focus({ preventScroll: true });
    }
  }, [entry.id]);

  useEffect(() => {
    if (editing) {
      if (!hasOpenModal() && focusLostOrInside()) {
        titleInputRef.current?.focus({ preventScroll: true });
      }
      return;
    }
    if (!restoreEditFocusRef.current) return;
    restoreEditFocusRef.current = false;
    if (hasOpenModal() || !focusLostOrInside()) return;
    const editButton = editButtonRef.current;
    if (editButton && editButton.isConnected && !editButton.disabled) {
      editButton.focus({ preventScroll: true });
    } else {
      closeButtonRef.current?.focus({ preventScroll: true });
    }
  }, [editing]);

  useEffect(() => () => {
    if (!focusInsideRef.current) return;
    const active = document.activeElement;
    if (!active || active === document.body) {
      restoreOpenerElement(openerRef.current);
    }
  }, []);

  const handleClose = () => {
    if (focusLostOrInside()) restoreOpenerElement(openerRef.current);
    onClose();
  };
  const handleCloseRef = useRef(handleClose);
  handleCloseRef.current = handleClose;

  useEffect(() => {
    if (inline || busy) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape" || event.defaultPrevented || event.isComposing) return;
      if (hasBlockingOverlay()) return;
      event.preventDefault();
      handleCloseRef.current();
    };
    document.addEventListener("keydown", onKeyDown);
    return () => document.removeEventListener("keydown", onKeyDown);
  }, [inline, busy]);

  const saveEdit = async (event: React.FormEvent) => {
    event.preventDefault();
    if (!onUpdate || busy || readOnly) return;
    if (!title.trim()) {
      setError("Title cannot be empty.");
      return;
    }
    if (!lesson.trim()) {
      setError("Lesson cannot be empty.");
      return;
    }
    setBusy(true);
    setError(null);
    restoreEditFocusRef.current = true;
    try {
      await onUpdate(entry.id, {
        title: title.trim(),
        lesson: lesson.trim(),
        why: why.trim(),
      });
      setEditing(false);
    } catch (failure) {
      restoreEditFocusRef.current = false;
      setError(toFailure(failure).message);
    } finally {
      setBusy(false);
    }
  };

  const runAction = async (action?: (item: MemoryEntry) => Promise<void>) => {
    if (!action || busy) return;
    setBusy(true);
    setError(null);
    try {
      await action(entry);
    } catch (failure) {
      setError(toFailure(failure).message);
    } finally {
      setBusy(false);
    }
  };

  const scopeText = entry.scope === "project" ? (projectName ? `This project (${projectName})` : "This project") : "Personal";
  const savedByText = entry.saved_by === "user" ? "You" : entry.saved_by;
  const changes = [
    { field: "Title", before: entry.title, after: title.trim() },
    { field: "Lesson", before: entry.lesson, after: lesson.trim() },
    { field: "Why", before: entry.why, after: why.trim() },
  ].filter(({ before, after }) => before !== after);

  return (
    <aside
      ref={drawerRef}
      className="mem-drawer"
      data-inline={inline || undefined}
      aria-label={entry.title}
      onFocusCapture={() => { focusInsideRef.current = true; }}
      onBlurCapture={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget as Node | null)) {
          focusInsideRef.current = false;
        }
      }}
    >
      <header className="mem-drawer-head">
        <div className="mem-drawer-title-wrap">
          <h2 className="mem-drawer-title">{entry.title}</h2>
          <StatusPill tone={statusTone[entry.status]} label={statusLabel[entry.status]} />
        </div>
        <IconButton ref={closeButtonRef} label="Close memory details" onClick={handleClose} disabled={busy}>
          <X size={16} strokeWidth={1.5} aria-hidden />
        </IconButton>
      </header>

      <div className="mem-drawer-body">
        {editing ? (
          <form className="mem-form" onSubmit={(event) => void saveEdit(event)}>
            <p className="mem-row-meta">{scopeText} · Saved by {savedByText}</p>
            <Field label="Title">
              {(props) => (
                <input
                  {...props}
                  ref={titleInputRef}
                  type="text"
                  maxLength={200}
                  value={title}
                  onChange={(event) => setTitle(event.target.value)}
                />
              )}
            </Field>
            <Field label="Lesson">
              {(props) => (
                <textarea
                  {...props}
                  className="mem-textarea"
                  rows={4}
                  maxLength={2000}
                  value={lesson}
                  onChange={(event) => setLesson(event.target.value)}
                />
              )}
            </Field>
            <Field label="Why">
              {(props) => (
                <textarea
                  {...props}
                  className="mem-textarea"
                  rows={2}
                  maxLength={2000}
                  value={why}
                  onChange={(event) => setWhy(event.target.value)}
                />
              )}
            </Field>
            {changes.length ? (
              <details className="mem-preview-changes">
                <summary>Preview changes ({changes.length})</summary>
                {changes.map(({ field, before, after }) => (
                  <section key={field}>
                    <h3>{field}</h3>
                    <p><b>Before</b> {before || "Empty"}</p>
                    <p><b>After</b> {after || "Empty"}</p>
                  </section>
                ))}
              </details>
            ) : null}
            {error ? (
              <p className="field-error" role="alert">
                {error}
              </p>
            ) : null}
            <div className="mem-drawer-actions">
              <NativeButton
                size="sm"
                variant="secondary"
                onClick={() => {
                  setTitle(entry.title);
                  setLesson(entry.lesson);
                  setWhy(entry.why);
                  setError(null);
                  restoreEditFocusRef.current = true;
                  setEditing(false);
                }}
                disabled={busy}
              >
                Cancel
              </NativeButton>
              <NativeButton size="sm" type="submit" variant="primary" busy={busy} disabled={readOnly}>
                Save changes
              </NativeButton>
            </div>
          </form>
        ) : (
          <>
            <section className="mem-detail-section">
              <h3>Lesson</h3>
              <p className="mem-detail-text">{entry.lesson}</p>
            </section>
            {entry.why.trim() ? (
              <section className="mem-detail-section">
                <h3>Why</h3>
                <p className="mem-detail-text">{entry.why}</p>
              </section>
            ) : null}
            <section className="mem-detail-section">
              <h3>Details</h3>
              <dl className="mem-details-grid">
                <div className="mem-detail-row">
                  <dt>Scope</dt>
                  <dd>{scopeText}</dd>
                </div>
                <div className="mem-detail-row">
                  <dt>Saved by</dt>
                  <dd>{savedByText}</dd>
                </div>
                <div className="mem-detail-row">
                  <dt>Saved</dt>
                  <dd title={entry.created_at}>{formatStamp(entry.created_at)}</dd>
                </div>
                {entry.checked_at ? (
                  <div className="mem-detail-row">
                    <dt>Checked against code</dt>
                    <dd title={entry.checked_at}>{formatStamp(entry.checked_at)}</dd>
                  </div>
                ) : null}
              </dl>
            </section>
            {error ? (
              <p className="field-error" role="alert">
                {error}
              </p>
            ) : null}
          </>
        )}
      </div>

      {!readOnly && !editing ? (
        <footer className="mem-drawer-foot">
          {entry.status === "pending" && onApprove && onDiscard ? (
            <>
              <NativeButton size="sm" variant="secondary" onClick={() => void runAction(onDiscard)} disabled={busy}>
                Discard
              </NativeButton>
              <NativeButton size="sm" variant="primary" onClick={() => void runAction(onApprove)} busy={busy}>
                Save
              </NativeButton>
            </>
          ) : (
            <>
              {onUpdate ? (
                <NativeButton ref={editButtonRef} size="sm" variant="secondary" onClick={() => setEditing(true)} disabled={busy}>
                  Edit
                </NativeButton>
              ) : null}
              {onForget ? (
                <NativeButton size="sm" variant="danger" onClick={() => onForget(entry)} disabled={busy}>
                  Forget
                </NativeButton>
              ) : null}
            </>
          )}
        </footer>
      ) : null}
    </aside>
  );
}

/**
 * Thread top-bar button to open the Memory view.
 */
export function ThreadMemoryButton({
  projectId,
}: {
  projectId: string;
}) {
  return (
    <NativeButton
      size="sm"
      variant="ghost"
      className="mem-thread-btn"
      icon={<Brain size={15} strokeWidth={1.5} aria-hidden />}
      onClick={() => navigate({ name: "memory", projectId })}
    >
      Memory
    </NativeButton>
  );
}
