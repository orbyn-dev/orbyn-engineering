import { useMemo } from "react";
import type { SessionDeliverable } from "../../../../generated/SessionDeliverable";
import type { SessionTask } from "../../../../generated/SessionTask";
import { changedFileThreads, deliverableOutlineOf, presentableScopePaths } from "./deliverablesModel";
import { useDeliverableActions } from "./useDeliverableActions";
import { useTaskChangedFiles } from "./useTaskChangedFiles";
import "./deliverables.css";

function fileErrors(
  path: string,
  errors: Readonly<Record<string, string | null>>,
): { present: string | null; remove: string | null } {
  return {
    present: errors["present:" + path] ?? null,
    remove: errors["remove:" + path] ?? null,
  };
}

function ErrorLines({ path, errors }: { path: string; errors: { present: string | null; remove: string | null } }) {
  return (
    <>
      {errors.present ? <p className="crew-dl-error" role="alert">Couldn't present {path} · {errors.present}</p> : null}
      {errors.remove ? <p className="crew-dl-error" role="alert">Couldn't remove {path} · {errors.remove}</p> : null}
    </>
  );
}

/**
 * Task-detail deliverable affordance: present an observed changed file (or a concrete file in the
 * declared write scope) with this task id, or remove an already-presented path. Presenting and
 * removal are Person routes; nothing is shown as presented until the session view reports it.
 */
export function TaskDeliverables({
  threadId,
  task,
  deliverables,
  onRefresh,
}: {
  threadId: string;
  task: SessionTask;
  deliverables: readonly SessionDeliverable[] | null | undefined;
  onRefresh: () => void;
}) {
  const threads = changedFileThreads(task);
  const changed = useTaskChangedFiles(threads.join("|"));
  const actions = useDeliverableActions(threadId, onRefresh);
  const presented = useMemo(() => {
    const map = new Map<string, string>();
    for (const row of deliverableOutlineOf(deliverables).rows) map.set(row.path, row.stateLabel);
    return map;
  }, [deliverables]);
  const scopePaths = presentableScopePaths(task.write_scope).filter((path) => !changed.files.some((file) => file.path === path));

  const actionFor = (path: string) => {
    const presentedLabel = presented.get(path);
    if (presentedLabel) {
      const busy = Boolean(actions.busy["remove:" + path]);
      return (
        <span className="crew-dl-actions">
          <span className="crew-dl-presented">{presentedLabel === "Presented" ? "Presented" : "Presented · " + presentedLabel}</span>
          <button
            type="button"
            className="btn btn-secondary btn-small"
            aria-label={"Remove deliverable " + path}
            disabled={busy}
            onClick={() => actions.remove(path)}
          >
            {busy ? "Removing…" : "Remove"}
          </button>
        </span>
      );
    }
    const busy = Boolean(actions.busy["present:" + path]);
    return (
      <button
        type="button"
        className="btn btn-secondary btn-small"
        aria-label={"Present " + path}
        disabled={busy}
        onClick={() => actions.present(task.id, path)}
      >
        {busy ? "Presenting…" : "Present"}
      </button>
    );
  };

  return (
    <div className="crew-dl-task" aria-label="Task deliverables">
      <b>Deliverables</b>
      <p className="crew-dl-note">
        Present a final file from this task's observed changed files or declared write scope; only the selected file is recorded, never every touched file. Intermediate logs stay in Activity.
      </p>
      <div className="crew-dl-group">
        <small className="crew-dl-group-label">Observed changed files</small>
        {changed.status === "loading" ? <p className="crew-dl-note" role="status">Reading changed files…</p> : null}
        {changed.status === "error" ? (
          <p className="crew-dl-error" role="alert">
            Changed files unavailable · {changed.message ?? "the diff read failed"}. A file inside this task's write scope can still be presented.
          </p>
        ) : null}
        {changed.status === "ready" && changed.files.length === 0 ? (
          <p className="crew-dl-note">
            {threads.length === 0
              ? "No worker thread is linked to this task's attempts yet, so observed changed files are unavailable."
              : "No observed changed files were returned for this task's attempts yet."}
            {" "}A file inside this task's write scope can still be presented.
          </p>
        ) : null}
        {changed.status === "ready" && changed.files.length > 0 ? (
          <ul className="crew-dl-changed" aria-label="Observed changed files">
            {changed.files.map((file) => (
              <li key={file.path} className="crew-dl-changed-row">
                <div className="crew-dl-changed-main">
                  <code className="crew-dl-path">{file.path}</code>
                  <small className="crew-dl-detail">{file.statusLabel} · +{file.additions} −{file.deletions}</small>
                  <ErrorLines path={file.path} errors={fileErrors(file.path, actions.errors)} />
                </div>
                {actionFor(file.path)}
              </li>
            ))}
          </ul>
        ) : null}
        {changed.partial ? <p className="crew-dl-note" role="note">{changed.message}</p> : null}
      </div>
      {scopePaths.length > 0 ? (
        <div className="crew-dl-group">
          <small className="crew-dl-group-label">Declared write scope</small>
          <ul className="crew-dl-changed" aria-label="Write-scope files">
            {scopePaths.map((path) => (
              <li key={path} className="crew-dl-changed-row">
                <div className="crew-dl-changed-main">
                  <code className="crew-dl-path">{path}</code>
                  <small className="crew-dl-detail">Declared for this task; not listed as an observed change.</small>
                  <ErrorLines path={path} errors={fileErrors(path, actions.errors)} />
                </div>
                {actionFor(path)}
              </li>
            ))}
          </ul>
        </div>
      ) : null}
      <p className="crew-dl-note">
        The service checks the path against this task's observed changes and write scope; a refusal is shown with its reason. No file is shown as presented until the session view reports it.
      </p>
    </div>
  );
}
