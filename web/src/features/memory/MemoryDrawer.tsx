import { Brain, X } from "lucide-react";
import { useEffect, useId, useState } from "react";
import type { ApiFailure } from "../../api/client";
import type { MemoryEntry } from "../../generated/MemoryEntry";
import type { MemoryStatus } from "../../generated/MemoryStatus";
import type { UpdateMemoryInput } from "../../generated/UpdateMemoryInput";
import { relativeTime } from "../../lib/format";
import { toFailure } from "../../lib/useAsync";
import { routeHref } from "../../product/state/route";
import { Empty, ErrorState, Loading } from "../../product/ui/states";
import { Button, Field, IconButton, Pill, type PillTone } from "../../ui/controls";
import { useEscapeClose } from "../../ui/useEscapeClose";
import { listMemories } from "./api";

export const statusLabel: Record<MemoryStatus, string> = {
  approved: "Approved",
  pending: "Needs you",
  stale: "Stale",
};

export const statusTone: Record<MemoryStatus, PillTone> = {
  approved: "accent",
  pending: "warn",
  stale: "info",
};

export function formatStamp(iso: string | null | undefined): string {
  if (!iso) return "Not yet";
  const rel = relativeTime(iso);
  return rel || iso;
}

export function MemoryDrawer({
  entry,
  projectName,
  readOnly,
  onClose,
  onUpdate,
  onApprove,
  onDiscard,
  onForget,
}: {
  entry: MemoryEntry;
  projectName?: string | null;
  readOnly?: boolean;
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

  useEffect(() => {
    setEditing(false);
    setTitle(entry.title);
    setLesson(entry.lesson);
    setWhy(entry.why);
    setError(null);
  }, [entry.id, entry.title, entry.lesson, entry.why]);

  useEscapeClose(true, () => {
    if (!busy) onClose();
  }, () => null);

  const saveEdit = async (event: React.FormEvent) => {
    event.preventDefault();
    if (!onUpdate || busy) return;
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
    try {
      await onUpdate(entry.id, {
        title: title.trim(),
        lesson: lesson.trim(),
        why: why.trim(),
      });
      setEditing(false);
    } catch (failure) {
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

  return (
    <aside className="mem-drawer" aria-label={entry.title}>
      <header className="mem-drawer-head">
        <div className="mem-drawer-title-wrap">
          <h2 className="mem-drawer-title">{entry.title}</h2>
          <Pill tone={statusTone[entry.status]}>{statusLabel[entry.status]}</Pill>
        </div>
        <IconButton label="Close memory details" onClick={onClose} disabled={busy}>
          <X size={16} aria-hidden />
        </IconButton>
      </header>

      <div className="mem-drawer-body">
        {editing ? (
          <form className="mem-form" onSubmit={(event) => void saveEdit(event)}>
            <Field label="Title">
              {(props) => (
                <input
                  {...props}
                  className="input"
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
                  className="input mem-textarea"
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
                  className="input mem-textarea"
                  rows={2}
                  maxLength={2000}
                  value={why}
                  onChange={(event) => setWhy(event.target.value)}
                />
              )}
            </Field>
            {error ? (
              <p className="field-error" role="alert">
                {error}
              </p>
            ) : null}
            <div className="mem-drawer-actions">
              <Button small onClick={() => setEditing(false)} disabled={busy}>
                Cancel
              </Button>
              <Button small type="submit" tone="primary" busy={busy}>
                Save changes
              </Button>
            </div>
          </form>
        ) : (
          <>
            <section className="mem-detail-section">
              <h3>Lesson</h3>
              <p className="mem-detail-text">{entry.lesson}</p>
            </section>
            <section className="mem-detail-section">
              <h3>Why</h3>
              <p className={entry.why ? "mem-detail-text" : "mem-detail-muted"}>
                {entry.why || "No reason recorded."}
              </p>
            </section>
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
                <div className="mem-detail-row">
                  <dt>Checked against code</dt>
                  <dd title={entry.checked_at ?? undefined}>{formatStamp(entry.checked_at)}</dd>
                </div>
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
              <Button small onClick={() => void runAction(onDiscard)} disabled={busy}>
                Discard
              </Button>
              <Button small tone="primary" onClick={() => void runAction(onApprove)} busy={busy}>
                Save
              </Button>
            </>
          ) : (
            <>
              {onUpdate ? (
                <Button small onClick={() => setEditing(true)} disabled={busy}>
                  Edit
                </Button>
              ) : null}
              {onForget ? (
                <Button small tone="danger" onClick={() => onForget(entry)} disabled={busy}>
                  Forget
                </Button>
              ) : null}
            </>
          )}
        </footer>
      ) : null}
    </aside>
  );
}

/**
 * Read-only drawer opened from a thread's top bar showing project-scoped remembered facts.
 * Fetches only when opened so thread views stay free of extra requests at rest.
 */
export function ThreadMemoryButton({
  projectId,
  projectName,
}: {
  projectId: string;
  projectName?: string | null;
}) {
  const [open, setOpen] = useState(false);
  const [entries, setEntries] = useState<MemoryEntry[] | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<ApiFailure | null>(null);
  const [selected, setSelected] = useState<MemoryEntry | null>(null);
  const triggerId = useId();

  const load = () => {
    const abort = new AbortController();
    setLoading(true);
    setError(null);
    listMemories({ scope: "project", project_id: projectId }, abort.signal).then(
      (data) => {
        setEntries(data.entries.filter((item) => item.status !== "pending"));
        setLoading(false);
      },
      (failure) => {
        if (abort.signal.aborted) return;
        setError(toFailure(failure));
        setLoading(false);
      },
    );
    return () => abort.abort();
  };

  useEffect(() => {
    if (!open) {
      setSelected(null);
      return;
    }
    return load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, projectId]);

  useEscapeClose(open && !selected, () => setOpen(false), () => document.getElementById(triggerId));

  return (
    <>
      <Button
        id={triggerId}
        small
        tone="quiet"
        className="mem-thread-btn"
        icon={<Brain size={15} aria-hidden />}
        aria-pressed={open}
        aria-haspopup="dialog"
        onClick={() => setOpen((was) => !was)}
      >
        Memory
      </Button>
      {open ? (
        <aside className="mem-thread-drawer" role="dialog" aria-label="Project memory">
          {selected ? (
            <MemoryDrawer
              entry={selected}
              projectName={projectName}
              readOnly
              onClose={() => setSelected(null)}
            />
          ) : (
            <div className="mem-drawer">
              <header className="mem-drawer-head">
                <div className="mem-drawer-title-wrap">
                  <h2 className="mem-drawer-title">Project memory</h2>
                  {projectName ? <span className="mem-muted">{projectName}</span> : null}
                </div>
                <IconButton label="Close project memory" onClick={() => setOpen(false)}>
                  <X size={16} aria-hidden />
                </IconButton>
              </header>
              <div className="mem-drawer-body">
                {loading && !entries ? (
                  <Loading label="Loading project memory" rows={3} />
                ) : error ? (
                  <ErrorState title="Couldn't load memory" failure={error} onRetry={load} compact />
                ) : !entries || entries.length === 0 ? (
                  <Empty title="No project memories yet">
                    <p className="mem-muted">
                      Remembered facts for this project show here for reference during this thread.
                    </p>
                  </Empty>
                ) : (
                  <ul className="mem-list" aria-label="Project memories">
                    {entries.map((item) => (
                      <li key={item.id}>
                        <button
                          type="button"
                          className="mem-row"
                          onClick={() => setSelected(item)}
                        >
                          <div className="mem-row-top">
                            <span className="mem-row-title">{item.title}</span>
                            <Pill tone={statusTone[item.status]}>{statusLabel[item.status]}</Pill>
                          </div>
                          <p className="mem-row-lesson">{item.lesson}</p>
                        </button>
                      </li>
                    ))}
                  </ul>
                )}
              </div>
              <footer className="mem-drawer-foot">
                <a className="btn btn-secondary btn-small" href={routeHref({ name: "memory" })}>
                  Manage memory
                </a>
              </footer>
            </div>
          )}
        </aside>
      ) : null}
    </>
  );
}
