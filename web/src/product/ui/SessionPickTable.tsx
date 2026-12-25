import type { ReactNode } from "react";
import type { HistorySession } from "../../generated/HistorySession";
import "./SessionPickTable.css";

/** The one identity of a saved agent session: engines can reuse an id, so the engine is part of it. */
export const historyKey = (session: HistorySession): string => `${session.engine}:${session.session_id}`;

/** The last folder of a path, in either separator style, or the path itself when it has none. */
export const folderName = (path: string): string => path.split(/[\\/]/).filter(Boolean).pop() ?? path;

/** A session's last-used day as the history tables show it, for example "6 Nov". */
export const historyDay = (iso: string): string => new Date(iso).toLocaleDateString([], { day: "numeric", month: "short" });

/**
 * The table the history pickers share: one row per saved session with a real checkbox, then the session's
 * title, its project and when it was last used. Settings and the welcome step both draw it, so a row reads
 * and behaves the same in either. A row's checkbox is named "Import <title>"; the caller owns which rows
 * are ticked and what a tick means.
 */
export function SessionPickTable({
  label,
  sessions,
  picked,
  onToggle,
  canPick = () => true,
  disabled = false,
  project = (session) => folderName(session.cwd),
  columns = "24px minmax(0, 1fr) 150px 110px",
  boldTitle = false,
}: {
  /** Names the table for assistive technology. */
  label: string;
  sessions: readonly HistorySession[];
  picked: ReadonlySet<string>;
  onToggle(session: HistorySession, checked: boolean): void;
  /** Whether a row can be ticked at all; an unticked, unavailable row shows its checkbox disabled. */
  canPick?(session: HistorySession): boolean;
  /** Turns every checkbox off, for example while an import runs. */
  disabled?: boolean;
  /** What the Project cell holds; the folder name unless the caller offers an action there. */
  project?(session: HistorySession): ReactNode;
  /** The grid template shared by the header and every row. */
  columns?: string;
  boldTitle?: boolean;
}) {
  return (
    <div className="pick-table" role="table" aria-label={label}>
      <div className="pick-row pick-head" role="row" style={{ gridTemplateColumns: columns }}>
        <span role="columnheader" aria-label="Import" />
        <span role="columnheader">Session</span>
        <span role="columnheader">Project</span>
        <span role="columnheader">Last used</span>
      </div>
      {sessions.map((session) => {
        const key = historyKey(session);
        return (
          <div key={key} role="row" className="pick-row" style={{ gridTemplateColumns: columns }}>
            <span role="cell">
              <input
                type="checkbox"
                aria-label={`Import ${session.title}`}
                disabled={!canPick(session) || disabled}
                checked={picked.has(key)}
                onChange={(event) => onToggle(session, event.target.checked)}
              />
            </span>
            <span role="cell" className={boldTitle ? "pick-title pick-bold" : "pick-title"}>
              {session.title}
            </span>
            <span role="cell" className="pick-muted" title={session.cwd}>
              {project(session)}
            </span>
            <span role="cell" className="pick-muted">
              {historyDay(session.updated_at)}
            </span>
          </div>
        );
      })}
    </div>
  );
}
