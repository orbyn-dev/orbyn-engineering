import { ChevronRight, TriangleAlert } from "lucide-react";
import { useId, useState } from "react";
import { api } from "../../../api/client";
import type { LibraryStatus, WorkspaceSetup } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { FolderBrowser } from "../../../product/ui/FolderBrowser";
import { Collapsible } from "../../../ui/Collapsible";
import { Button } from "../../../ui/controls";
import { ConfirmDialog } from "../../../ui/Dialog";
import { StatusPill } from "../../../ui/native";

const short = (revision: string | null) => revision?.slice(0, 8) ?? "Unknown";
const UP_TO_DATE_REASON = "The library is up to date.";

const WINDOWS_SYMLINKS_ADVICE =
  /\s*On Windows, enable Developer Mode and set core\.symlinks to true, then clone again\./;

function libraryProblemText(problem: string): string {
  if (typeof navigator !== "undefined" && /windows/i.test(navigator.userAgent)) {
    return problem;
  }
  return problem.replace(WINDOWS_SYMLINKS_ADVICE, "").trim();
}

export function FallbackNotice() {
  return (
    <p className="banner banner-warn">
      <TriangleAlert size={16} aria-hidden />
      Skill links didn't materialize here, so skills are reaching engines through the fallback route.
    </p>
  );
}

export function Library({ library }: { library: LibraryStatus }) {
  const updates = useWorkspace((state) => state.updates.data);
  const putManaged = useWorkspace((state) => state.putManaged);
  const putUpdates = useWorkspace((state) => state.putUpdates);
  const refreshManaged = useWorkspace((state) => state.refreshManaged);
  const refreshUpdates = useWorkspace((state) => state.refreshUpdates);
  const offline = useConnection((state) => state.offline);
  const [dialog, setDialog] = useState<"update" | "rollback" | null>(null);
  const [checking, setChecking] = useState(false);
  const [checkError, setCheckError] = useState<string | null>(null);
  const updateBlocked =
    updates?.library.blocked_reason ??
    (library.dirty ? "The library has local changes. Commit or discard them first." : null);
  const rollbackBlocked =
    (updates?.library.blocked_reason && updates.library.blocked_reason !== UP_TO_DATE_REASON
      ? updates.library.blocked_reason
      : null) ??
    (library.dirty ? "The library has local changes. Commit or discard them first." : null);
  const canUpdate = updateBlocked === null && library.behind > 0;
  const canRollback = rollbackBlocked === null && !!library.previous_revision;
  const unbundled = library.snapshot && library.revision === "unbundled";
  const snapshotReason = unbundled
    ? null
    : "This is the bundled snapshot. Check for updates to replace it with a live library.";
  const snapshotFailure = unbundled
    ? "Couldn’t download the skill library."
    : "Couldn’t upgrade the bundled library.";
  const problem = library.problem ? libraryProblemText(library.problem) : null;
  // R31 reports the missing app channel here, even when the library check succeeded.
  const failed = library.snapshot
    ? [checkError, library.snapshot_error]
    : [checkError, updates?.error === "This build has no update channel." ? null : updates?.error];
  const error = failed.find(
    (value): value is string => typeof value === "string" && value.length > 0,
  ) ?? null;
  const statusReason = library.snapshot
    ? snapshotReason
    : (rollbackBlocked ?? updateBlocked ?? (library.behind === 0 ? UP_TO_DATE_REASON : null));
  const refresh = () => Promise.all([refreshManaged({ force: true }), refreshUpdates({ force: true })]).then(() => undefined);
  const check = async () => {
    if (checking) return;
    setChecking(true);
    setCheckError(null);
    try {
      if (library.snapshot) {
        putManaged(await api.setupWorkspace({}));
      } else {
        putUpdates(await api.checkUpdates());
      }
    } catch (failure) {
      setCheckError(toFailure(failure).message);
    } finally {
      await Promise.all([refreshManaged({ force: true }), refreshUpdates({ force: true })]);
      setChecking(false);
    }
  };

  return (
    <div className="set-library-block">
      {problem ? (
        <p className="banner banner-warn">
          <TriangleAlert size={16} aria-hidden />
          {problem}
        </p>
      ) : null}
      {error ? (
        <p className="banner banner-warn" role="alert">
          <TriangleAlert size={16} aria-hidden />
          <span>
            {library.snapshot ? snapshotFailure : "Couldn’t check for updates."}{" "}
            {error}
          </span>
          {!unbundled ? (
            <Button small busy={checking} disabled={offline || checking} onClick={() => void check()}>
              Retry
            </Button>
          ) : null}
        </p>
      ) : null}
      <dl className="facts facts-block">
        <div>
          <dt>Skills library</dt>
          <dd>
            <code>{library.path}</code>
          </dd>
        </div>
        <div>
          <dt>{unbundled ? "Status" : "Revision"}</dt>
          <dd>
            {unbundled ? "Not installed" : <code>{short(library.revision)}</code>}
          </dd>
        </div>
        {!unbundled ? (
          <div>
            <dt>Branch</dt>
            <dd>{library.branch ?? "Detached"}</dd>
          </div>
        ) : null}
        {!unbundled || library.dirty ? (
          <div>
            <dt>Changes</dt>
            <dd>
              {library.dirty ? (
                <StatusPill
                  tone="waiting"
                  label={library.dirty_files.length === 1 ? "1 modified file" : `${library.dirty_files.length} modified files`}
                />
              ) : (
                "None"
              )}
            </dd>
          </div>
        ) : null}
        {!unbundled ? (
          <div>
            <dt>Remote</dt>
            <dd>
              {library.ahead} ahead, {library.behind} behind
            </dd>
          </div>
        ) : null}
      </dl>
      <div className="form-actions">
        <Button
          tone={library.snapshot ? "primary" : "secondary"}
          small
          busy={checking}
          disabled={offline || checking}
          onClick={() => void check()}
        >
          {unbundled ? (error ? "Retry" : "Download library") : "Check for updates"}
        </Button>
        {!unbundled || canUpdate ? (
          <Button tone="primary" small disabled={!canUpdate} onClick={() => setDialog("update")}>
            Review update
          </Button>
        ) : null}
        {!unbundled || canRollback ? (
          <Button small disabled={!canRollback} onClick={() => setDialog("rollback")}>
            Roll back
          </Button>
        ) : null}
      </div>
      {statusReason ? <p className="update-reason">{statusReason}</p> : null}
      {dialog === "update" ? (
        <ConfirmDialog
          title="Update the library?"
          confirmLabel="Update"
          onClose={() => setDialog(null)}
          onConfirm={async () => {
            await api.updateLibrary(true);
            await refresh();
          }}
        >
          <p>
            {updates?.library.incoming.length === 1
              ? "1 incoming commit:"
              : `${updates?.library.incoming.length ?? library.behind} incoming commits:`}
          </p>
          <ul className="commit-list">
            {(updates?.library.incoming ?? []).map((commit) => (
              <li key={commit.sha}>
                <code>{short(commit.sha)}</code>
                <span>{commit.subject}</span>
              </li>
            ))}
          </ul>
        </ConfirmDialog>
      ) : null}
      {dialog === "rollback" ? (
        <ConfirmDialog
          title="Roll back the library?"
          confirmLabel="Roll back"
          onClose={() => setDialog(null)}
          onConfirm={async () => {
            await api.rollbackLibrary();
            await refresh();
          }}
        >
          <p>
            The library returns to <code>{short(library.previous_revision)}</code>. New runs use that
            revision.
          </p>
        </ConfirmDialog>
      ) : null}
    </div>
  );
}

/** A way back when skills are unavailable, and the choice of a library of your own. */
export function LibraryChoice() {
  const status = useWorkspace((state) => state.managed.data);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const choose = async (choice: WorkspaceSetup) => {
    setBusy(true);
    setError(null);
    try {
      const next = await api.setupWorkspace(choice);
      const { putManaged, refreshAll, refreshEngines } = useWorkspace.getState();
      putManaged(next);
      await Promise.all([refreshAll(), refreshEngines()]);
    } catch (failure) {
      setError(toFailure(failure).message);
    } finally {
      setBusy(false);
    }
  };

  if (!status) return null;
  return (
    <>
      {status.configured ? null : (
        <div className="skills-library-retry">
          <div>
            <strong>Skills aren't available right now</strong>
            <p className="skills-library-desc">Try again, or use a library of your own under Advanced.</p>
          </div>
          <Button small busy={busy} onClick={() => void choose({})}>
            Try again
          </Button>
        </div>
      )}
      <Collapsible
        summaryClassName="skills-library-advanced"
        summary={
          <>
            <ChevronRight size={14} className="chev" aria-hidden />
            <span>Advanced</span>
          </>
        }
      >
        <h3 className="skills-library-subhead">Use another skill library</h3>
        <FolderBrowser actionLabel="Use this folder" busy={busy} onChoose={(path) => void choose({ adopt_path: path })} />
      </Collapsible>
      {error ? (
        <p className="field-error" role="alert">
          {error}
        </p>
      ) : null}
    </>
  );
}

/** Collapsible Skills library source and update controls mounted inside `#/skills`. */
export function SkillsLibraryPanel() {
  const managed = useWorkspace((state) => state.managed.data);
  const [open, setOpen] = useState(false);
  const bodyId = useId();
  const summaryId = useId();
  if (!managed) return null;
  const library = managed.library;
  return (
    <section className="skills-library-panel" aria-label="Skills library">
      <button
        type="button"
        className="skills-library-toggle"
        aria-label="Skills library"
        aria-describedby={summaryId}
        aria-expanded={open}
        aria-controls={bodyId}
        onClick={() => setOpen((was) => !was)}
      >
        <ChevronRight size={14} aria-hidden className="skills-library-chevron" data-open={open || undefined} />
        <span className="skills-library-label">Skills library</span>
        <span id={summaryId} className="skills-library-summary">Bundled skills source and library updates</span>
      </button>
      <div id={bodyId} className="skills-library-body" hidden={!open}>
        {library?.native_skills === false && !library.problem ? <FallbackNotice /> : null}
        {library ? <Library library={library} /> : null}
        <LibraryChoice />
      </div>
    </section>
  );
}
