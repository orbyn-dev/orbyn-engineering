import { useEffect, useRef, useState } from "react";
import { importHistorySession } from "./api";
import type { HistorySession } from "../../generated/HistorySession";
import { useWorkspace } from "../../product/state/workspace";
import { Button } from "../../ui/controls";

/**
 * The welcome flow's last step: bring the agent sessions the scan found in as threads,
 * one at a time, showing how far it has reached. The import runs client-side off the same
 * per-session API that Settings uses, so Run in background simply closes the welcome and
 * lets the loop finish on its own; there is no server-side progress to subscribe to.
 */
export function HistoryImportStep({ sessions, onBack, onFinish }: { sessions: readonly HistorySession[]; onBack(): void; onFinish(): void }) {
  const total = sessions.length;
  const [done, setDone] = useState(0);
  const [failed, setFailed] = useState(0);
  const heading = useRef<HTMLHeadingElement>(null);
  // The loop runs once and keeps going after the welcome closes, so it is not tied to an effect cleanup.
  const started = useRef(false);

  useEffect(() => heading.current?.focus(), []);

  useEffect(() => {
    if (started.current) return;
    started.current = true;
    void (async () => {
      let ok = 0;
      let bad = 0;
      for (const session of sessions) {
        try {
          await importHistorySession(session.engine, session.session_id);
          ok += 1;
        } catch {
          bad += 1;
        }
        setDone(ok);
        setFailed(bad);
      }
      await useWorkspace.getState().refreshAll();
    })();
    // sessions is fixed for the life of this step; the loop is meant to run exactly once.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const settled = done + failed;
  const complete = settled >= total;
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
