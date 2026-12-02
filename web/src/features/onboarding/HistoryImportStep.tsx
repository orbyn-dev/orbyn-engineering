import { useEffect, useRef } from "react";
import { startHistoryImport, useHistoryImport } from "./historyImport";
import type { HistorySession } from "../../generated/HistorySession";
import { Button } from "../../ui/controls";

/**
 * The welcome flow's last step: bring the agent sessions the scan found in as threads,
 * one at a time, showing how far it has reached. The task lives outside this component in the
 * history-import store, so going Back and returning observes the one running import rather than
 * starting a second. The import runs client-side off the same per-session API that Settings uses,
 * so Run in background simply closes the welcome and lets the loop finish on its own; there is no
 * server-side progress to subscribe to.
 */
export function HistoryImportStep({ sessions, onBack, onFinish }: { sessions: readonly HistorySession[]; onBack(): void; onFinish(): void }) {
  const heading = useRef<HTMLHeadingElement>(null);
  const task = useHistoryImport();

  useEffect(() => heading.current?.focus(), []);

  // Start on mount, or observe the task a previous mount left running over the same scan. An empty
  // sessions prop starts nothing, so a remount with no sessions observes the running task.
  useEffect(() => {
    startHistoryImport(sessions);
  }, [sessions]);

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
