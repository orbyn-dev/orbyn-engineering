import { useState } from "react";
import { safeHref } from "../../../lib/links";
import { useAsync } from "../../../lib/useAsync";
import { Button } from "../../../ui/controls";
import { pullsIn } from "../api";
import type { PullRowEntry } from "../model/pullModel";
import { pullChanged } from "../model/pullTopics";

function LatestFailures({ entry }: { entry: PullRowEntry }) {
  const { project_id, repo_id, pull } = entry;
  const read = useAsync(`failed-checks:${project_id}:${repo_id ?? ""}:${pull.number}:${pull.updated_at}`,
    (signal) => pullsIn(repo_id).checks(project_id, pull.number, signal, undefined, true),
    { fresh: true, refreshOn: pullChanged(project_id, pull.number) });
  if (read.status === "loading") return <span role="status">Loading checks…</span>;
  if (read.status === "error") {
    return (
      <span role="alert">
        Couldn’t load checks.{" "}
        <Button small aria-label={`Retry loading failed checks for #${pull.number}`} onClick={() => void read.reload()}>
          Retry
        </Button>
      </span>
    );
  }
  const failed = read.data.filter((check) => check.state === "fail");
  if (!failed.length) return <span role="status">No failed checks in the latest result.</span>;
  return (
    <span className="pull-failed-results">
      {failed.map((check, index) => {
        const href = check.url ? safeHref(check.url) : null;
        return (
          <span key={index}>
            <strong>{check.name}</strong> · Failed{check.description ? ` · ${check.description}` : ""}
            {href ? <> · <a href={href} target="_blank" rel="noopener noreferrer" aria-label={`Open check: ${check.name}`}>Open check</a></> : null}
          </span>
        );
      })}
    </span>
  );
}

/** Only an explicit expansion reads a check list. The queue already has aggregate counts. */
export function FailedChecks({ entry }: { entry: PullRowEntry }) {
  const [open, setOpen] = useState(false);
  const label = open ? "Hide failed checks" : (entry.pull.checks?.failing ?? 1) > 1 ? "View failed checks" : "View failed check";
  return (
    <span className="pull-failed">
      <button type="button" aria-expanded={open} aria-label={`${label} for #${entry.pull.number}`} onClick={() => setOpen(!open)}>
        {label}
      </button>
      {open ? <LatestFailures entry={entry} /> : null}
    </span>
  );
}
