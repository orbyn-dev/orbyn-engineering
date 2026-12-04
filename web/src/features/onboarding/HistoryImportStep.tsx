import { useEffect, useRef, useState } from "react";
import { startHistoryImport, useHistoryImport } from "./historyImport";
import type { HistorySession } from "../../generated/HistorySession";
import { Button } from "../../ui/controls";

/**
 * The welcome flow's last step: bring the agent sessions the scan found in as threads,
 * one at a time, showing how far it has reached. Nothing is written until the person presses
 * Import: the step opens on a ready state that names what will be brought in, and only the
 * Import click starts the task. The task lives outside this component in the history-import
 * store, so going Back and returning observes the one running import rather than starting a
 * second. The import runs client-side off the same per-session API that Settings uses, so Run in
 * background simply closes the welcome and lets the loop finish on its own; there is no
 * server-side progress to subscribe to.
 */
export function HistoryImportStep({
  sessions,
  onBack,
  onFinish,
  onScanAgain,
  scanFailed = false,
}: {
  sessions: readonly HistorySession[];
  onBack(): void;
  onFinish(): void;
  /** Reads the scan again; the parent hands back whatever it finds as the next `sessions`. */
  onScanAgain(): Promise<void>;
  /** The last scan could not be read; that is not the same as finding nothing. */
  scanFailed?: boolean;
}) {
  const heading = useRef<HTMLHeadingElement>(null);
  const [scanning, setScanning] = useState(false);
  const task = useHistoryImport();
  // The ready state and the progress state carry different headings; focus moves to whichever is shown.
  const started = task !== null;

  // Focus the heading of whichever state is on screen, for screen-reader and keyboard users, and again
  // when pressing Import swaps the ready heading for the progress one.
  useEffect(() => heading.current?.focus(), [started]);

  // The scan found nothing and no import is running: say so plainly. Nothing here is an error, and Finish ends the welcome.
  if (task === null && sessions.length === 0) {
    return (
      <>
        <h2 id="welcome-title" ref={heading} tabIndex={-1}>
          Bring in your agent history
        </h2>
        <p className="welcome-quiet">
          {scanFailed
            ? "Orbyn couldn’t look for past sessions just now. Scan again, or finish and look later in Settings › Providers."
            : "Orbyn didn’t find past sessions from Claude Code or Codex on this computer. You can look again later in Settings › Providers."}
        </p>
        <div className="welcome-wizard-actions">
          <Button small disabled={scanning} onClick={onBack}>
            Back
          </Button>
          <span className="welcome-actions-end">
            <Button
              small
              busy={scanning}
              onClick={() => {
                setScanning(true);
                void onScanAgain().finally(() => setScanning(false));
              }}
            >
              Scan again
            </Button>
            <Button small tone="primary" onClick={onFinish}>
              Finish
            </Button>
          </span>
        </div>
      </>
    );
  }

  // Before the person presses Import, no task exists: show what will be brought in and start nothing.
  // A remount with no sessions while a task runs must observe that task, not show a ready state, so it
  // falls through to the progress view below.
  if (task === null && sessions.length > 0) {
    const engines = engineNames(sessions);
    return (
      <>
        <h2 id="welcome-title" ref={heading} tabIndex={-1}>
          Bring in your agent history
        </h2>
        <p className="welcome-quiet">
          {sessions.length} saved {sessions.length === 1 ? "session" : "sessions"} from {engines} will become threads in your trusted projects.
        </p>
        <div className="welcome-wizard-actions">
          <Button small onClick={onBack}>
            Back
          </Button>
          <span className="welcome-actions-end">
            <Button small onClick={onFinish}>
              Skip
            </Button>
            <Button small tone="primary" onClick={() => startHistoryImport(sessions)}>
              Import {sessions.length} {sessions.length === 1 ? "session" : "sessions"}
            </Button>
          </span>
        </div>
      </>
    );
  }

  // Render the running task's totals when one exists, so a remount with an empty prop still shows its
  // real progress; fall back to this mount's own sessions before any task has started.
  const total = task?.total ?? sessions.length;
  const done = task?.done ?? 0;
  const failed = task?.failed ?? 0;
  const settled = done + failed;
  const complete = task ? task.complete : settled >= total;
  const percent = total === 0 ? 100 : Math.round((settled / total) * 100);

  return (
    <>
      <h2 id="welcome-title" ref={heading} tabIndex={-1}>
        Bringing in your agent history
      </h2>
      <p className="welcome-quiet" aria-live="polite">
        Importing {total} {total === 1 ? "session" : "sessions"} as threads. You can keep using Orbyn while this runs.
      </p>
      <div className="welcome-import-prog">
        <span className="welcome-import-bar" role="progressbar" aria-label="Import progress" aria-valuemin={0} aria-valuemax={100} aria-valuenow={percent}>
          <i style={{ width: `${percent}%` }} />
        </span>
        <small>
          <span>{complete ? (failed > 0 ? "Done, with some left" : "Done") : "Importing…"}</span>
          <span>
            {settled} of {total}
          </span>
        </small>
      </div>
      {failed > 0 ? (
        <p className="welcome-import-failed" role="status">
          {failed} {failed === 1 ? "session" : "sessions"} couldn't be imported. You can try them again in Settings › Providers.
        </p>
      ) : null}
      <div className="welcome-wizard-actions">
        <Button small onClick={onBack}>
          Back
        </Button>
        <span className="welcome-actions-end">
          <Button small onClick={onFinish}>
            Run in background
          </Button>
          <Button small tone="primary" disabled={!complete} onClick={onFinish}>
            Finish
          </Button>
        </span>
      </div>
    </>
  );
}

/** The distinct engines these sessions came from, display-cased and joined as a plain English list. */
function engineNames(sessions: readonly HistorySession[]): string {
  const seen: string[] = [];
  for (const session of sessions) {
    const name = session.engine.charAt(0).toUpperCase() + session.engine.slice(1);
    if (!seen.includes(name)) seen.push(name);
  }
  if (seen.length <= 1) return seen[0] ?? "";
  return `${seen.slice(0, -1).join(", ")} and ${seen[seen.length - 1]}`;
}
