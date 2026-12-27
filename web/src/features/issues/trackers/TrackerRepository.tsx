import { useCallback, useEffect, useId, useRef, useState } from "react";
import { Button } from "../../../ui/controls";
import { issuesApi } from "../api";
import { TRACKER_NAMES, type ProjectIssueBinding, type TrackerKind, type TrackerScopes } from "../contract";
import { reasonOf } from "../model/model";

/**
 * The Repository row under a connected tracker in Settings › Source control › Issue trackers (issue-tracker-repository-empty,
 * -set, -choose, -refused, -type-empty, -type-typed, -type-refused). It says which repository (or team) New issue files into for
 * the open project: one binding per project, so the row of the tracker the project is bound to shows the scope and the other
 * connected trackers offer Choose…, which moves the binding there. Where the service lists the connection's scopes the person picks
 * one; where it cannot (`can_list: false`) the person types it. A refusal keeps the editor open on what was picked or typed.
 */

const REFUSED = " Nothing changed.";
const words = (failure: unknown): string => {
  const said = reasonOf(failure);
  return said.endsWith(REFUSED) ? said : `${said}${REFUSED}`;
};

interface Read { status: "loading" | "error" | "ready"; data: TrackerScopes | null; message: string }

function Editor({ tracker, projectId, bound, onDone }: { tracker: TrackerKind; projectId: string; bound: string | null; onDone(changed: boolean): void }) {
  const name = TRACKER_NAMES[tracker];
  const field = useId();
  const [filter, setFilter] = useState("");
  const [read, setRead] = useState<Read>({ status: "loading", data: null, message: "" });
  const [picked, setPicked] = useState<string | null>(bound);
  const [typed, setTyped] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const pending = useRef(false);
  const alive = useRef(true);
  const formRef = useRef<HTMLFormElement>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  const focusedInput = useRef(false);
  // Set on every mount: StrictMode runs mount, cleanup, mount, and a guard only cleared on cleanup would stay false.
  useEffect(() => { alive.current = true; return () => { alive.current = false; }; }, []);
  useEffect(() => {
    const active = document.activeElement;
    if (read.status === "ready" && !focusedInput.current) {
      focusedInput.current = true;
      if (!active || active === document.body || active === formRef.current) inputRef.current?.focus();
    } else if (read.status !== "ready" && !focusedInput.current) {
      if (!active || active === document.body) formRef.current?.focus();
    }
  }, [read.status]);
  const asked = useRef<AbortController | null>(null);
  const load = useCallback((search: string) => {
    asked.current?.abort();
    const one = new AbortController();
    asked.current = one;
    setRead((now) => ({ ...now, status: now.data ? "ready" : "loading" }));
    issuesApi().scopesOf(tracker, search, one.signal).then(
      (data) => { if (!one.signal.aborted) setRead({ status: "ready", data, message: "" }); },
      (failure: unknown) => { if (!one.signal.aborted) setRead({ status: "error", data: null, message: reasonOf(failure) }); },
    );
  }, [tracker]);
  useEffect(() => { load(filter.trim()); return () => asked.current?.abort(); }, [filter, load]);

  const listing = read.data?.can_list === true;
  const value = listing ? picked : typed.trim();
  const changed = value !== null && value !== "" && value !== bound;
  const save = async () => {
    if (!changed || busy || pending.current || value === null) return;
    pending.current = true;
    setBusy(true);
    setError(null);
    try {
      await issuesApi().bind(projectId, tracker, value);
      if (alive.current) onDone(true);
    } catch (failure) {
      if (alive.current) setError(words(failure));
    } finally {
      pending.current = false;
      if (alive.current) setBusy(false);
    }
  };
  const cancel = () => { if (!busy) onDone(false); };
  return (
    <form ref={formRef} tabIndex={-1} className="trk-repo-editor" onSubmit={(event) => { event.preventDefault(); void save(); }} onKeyDown={(event) => { if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); cancel(); } }}>
      {read.status === "loading" ? <p className="setting-line-desc" role="status">Loading repositories…</p> : null}
      {read.status === "error" ? (
        <div className="trk-repo-fail" role="alert">
          <span>Couldn’t read the repositories. {read.message}</span>
          <Button small onClick={() => load(filter.trim())}>Retry</Button>
        </div>
      ) : null}
      {read.status === "ready" && listing ? (
        <>
          <input ref={inputRef} type="search" aria-label="Filter repositories" placeholder="Filter repositories" maxLength={64} value={filter} onChange={(event) => setFilter(event.target.value)} disabled={busy} />
          <ul className="trk-repo-list" role="radiogroup" aria-label="Repository">
            {read.data!.scopes.length === 0 ? <li className="setting-line-desc">{filter.trim() ? "No repository matches." : "No repository to choose from."}</li> : read.data!.scopes.map((scope) => (
              <li key={scope}>
                <label>
                  <input type="radio" name={field} checked={picked === scope} disabled={busy} onChange={() => setPicked(scope)} />
                  <span>{scope}</span>
                </label>
              </li>
            ))}
          </ul>
          {read.data!.truncated ? <p className="setting-line-desc">Showing the first 100. Type to narrow the list.</p> : null}
        </>
      ) : null}
      {read.status === "ready" && !listing ? (
        <>
          <input ref={inputRef} type="text" aria-label="Repository" aria-describedby={`${field}-hint`} placeholder="owner/repo" value={typed} maxLength={200} autoCapitalize="off" autoCorrect="off" spellCheck={false} disabled={busy} onChange={(event) => setTyped(event.target.value)} />
          <p id={`${field}-hint`} className="setting-line-desc">{name} cannot list its repositories, so type it as owner/repo.</p>
        </>
      ) : null}
      {error ? <p className="field-error" role="alert">{error}</p> : null}
      <div className="trk-repo-foot">
        <Button small onClick={cancel} disabled={busy}>Cancel</Button>
        <Button small tone="primary" type="submit" busy={busy} disabled={read.status !== "ready" || !changed}>Save</Button>
      </div>
    </form>
  );
}

/** The Repository row of one connected tracker for the open project. `binding` is the project's one binding, or `null`; `projectName` names the target when a project picker chooses it. */
export function RepositoryRow({ tracker, projectId, projectName = null, binding, onChanged }: { tracker: TrackerKind; projectId: string; projectName?: string | null; binding: ProjectIssueBinding | null; onChanged(): void }) {
  const name = TRACKER_NAMES[tracker];
  const mine = binding !== null && binding.tracker === tracker ? binding.scope : null;
  const [editing, setEditing] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const pending = useRef(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const wasEditing = useRef(false);
  useEffect(() => {
    if (editing) { wasEditing.current = true; }
    else if (wasEditing.current) {
      wasEditing.current = false;
      if (!document.activeElement || document.activeElement === document.body) trigger.current?.focus();
    }
  }, [editing]);
  const remove = async () => {
    if (pending.current) return;
    pending.current = true;
    setBusy(true);
    setError(null);
    try {
      await issuesApi().bind(projectId, null);
      onChanged();
    } catch (failure) {
      setError(words(failure));
    } finally {
      pending.current = false;
      setBusy(false);
    }
  };
  return (
    <div role="row" className="set-tr trk-row trk-repo" data-tracker={tracker}>
      <span role="cell" />
      <span role="cell" className="trk-repo-body">
        <span className="sub">Repository{projectName ? ` for ${projectName}` : ""}</span>
        {editing ? null : <span className={mine === null ? "trk-repo-none" : "trk-repo-value"}>{mine ?? "None chosen"}</span>}
        {mine === null && !editing ? <span className="sub">New issue stays off until a repository is chosen.</span> : null}
        {editing ? <Editor tracker={tracker} projectId={projectId} bound={mine} onDone={(changed) => { setEditing(false); if (changed) onChanged(); }} /> : null}
        {error ? <span className="field-error" role="alert">{error}</span> : null}
      </span>
      <span role="cell" />
      <span role="cell" className="trk-acts">
        {!editing ? <Button ref={trigger} small tone={mine === null ? undefined : "quiet"} disabled={busy} aria-label={`${mine === null ? "Choose…" : "Change…"} ${name} repository`} onClick={() => setEditing(true)}>{mine === null ? "Choose…" : "Change…"}</Button> : null}
        {!editing && mine !== null ? <Button small tone="quiet" busy={busy} aria-label={`Remove ${name} repository`} onClick={() => void remove()}>Remove</Button> : null}
      </span>
    </div>
  );
}
