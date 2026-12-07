import { useEffect, useRef, useState } from "react";
import { startHistoryImport, useHistoryImport } from "./historyImport";
import type { HistorySession } from "../../generated/HistorySession";
import { historyKey, SessionPickTable } from "../../product/ui/SessionPickTable";
import { Button } from "../../ui/controls";

/** How many of the newest sessions start out chosen. */
const CHOSEN_BY_DEFAULT = 3;

const plural = (count: number, one: string, many: string) => `${count} ${count === 1 ? one : many}`;

/**
 * The ready state's choice: the sessions as a table, newest first, with the three most recent chosen. Import
 * takes only the chosen ones. Select all and Scan again are not here; they live in Settings › Providers.
 */
function HistoryChoice({ sessions, onBack, onFinish }: { sessions: readonly HistorySession[]; onBack(): void; onFinish(): void }) {
  const rows = [...sessions].sort((a, b) => Date.parse(b.updated_at) - Date.parse(a.updated_at));
  const [picked, setPicked] = useState<ReadonlySet<string>>(() => new Set(rows.slice(0, CHOSEN_BY_DEFAULT).map(historyKey)));
  const chosen = rows.filter((session) => picked.has(historyKey(session)));
  const projects = new Set(rows.map((session) => session.cwd)).size;
  return (
    <>
      <div className="welcome-history-scroll">
        <SessionPickTable
          label="Sessions to import"
          sessions={rows}
          picked={picked}
          columns="22px minmax(0, 1fr) 150px 70px"
          boldTitle
          onToggle={(session, checked) => {
            const next = new Set(picked);
            if (checked) next.add(historyKey(session));
            else next.delete(historyKey(session));
            setPicked(next);
          }}
        />
      </div>
      <p className="welcome-quiet" aria-live="polite">
        Found {plural(rows.length, "session", "sessions")} in {plural(projects, "project", "projects")}. {chosen.length} chosen. You can import more later in Settings › Providers.
      </p>
      <div className="welcome-wizard-actions">
        <Button small onClick={onBack}>
          Back
        </Button>
        <span className="welcome-actions-end">
          <Button small onClick={onFinish}>
            Skip
          </Button>
          <Button small tone="primary" disabled={chosen.length === 0} onClick={() => startHistoryImport(chosen)}>
            Import {plural(chosen.length, "session", "sessions")}
          </Button>
        </span>
      </div>
    </>
  );
}

/**
 * The welcome flow's last step: bring the agent sessions the scan found in as threads,
 * one at a time, showing how far it has reached. Nothing is written until the person presses
 * Import: the step opens on a ready state that lists the sessions with the newest three chosen, and only the
 * Import click starts the task, with just the chosen ones. The task lives outside this component in the history-import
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
            : "Orbyn didn’t find past sessions from your coding agents on this computer. You can look again later in Settings › Providers."}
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
    return (
      <>
        <h2 id="welcome-title" ref={heading} tabIndex={-1}>
          Bring in your agent history
        </h2>
        <p className="welcome-quiet">
          Orbyn found sessions your coding agents kept on this computer from before Orbyn. Choose the ones to import as threads. Nothing in the agents’ own history is changed.
        </p>
        {/* Keyed by the scan, so a different set of sessions starts from its own default choice. */}
        <HistoryChoice key={sessions.map(historyKey).join("\n")} sessions={sessions} onBack={onBack} onFinish={onFinish} />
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
          <i style={{ transform: `scaleX(${percent / 100})` }} />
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
