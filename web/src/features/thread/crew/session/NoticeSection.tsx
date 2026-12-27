import { shortClock } from "./sessionFormat";
import type { SessionMonitoringRecord, SessionWakeSuppressed } from "./sessionTypes";
import type { NoticeCopy, RecoveryRow } from "./sessionNotices";

const NOTICE_SYMBOL: Record<string, string> = {
  wait: "?",
  bad: "!",
  info: "·",
  good: "✓",
  muted: "·",
};

/** Coalesced Chief monitoring notices from the session view; resolved notices disappear with the server state. */
export function NoticeSection({ notices, onOpenBot }: { notices: readonly NoticeCopy[]; onOpenBot: (botId: string) => void }) {
  if (notices.length === 0) return null;
  return (
    <div className="crew-sp-notices" role="list" aria-label="Monitoring notices">
      {notices.map((notice, index) => (
        <div key={notice.code + ":" + (notice.taskId ?? "") + ":" + (notice.botId ?? "") + ":" + index} role="listitem" className={"crew-sp-notice " + notice.tone}>
          <span className="crew-sp-notice-icon" aria-hidden="true">{NOTICE_SYMBOL[notice.tone] ?? "·"}</span>
          <div className="crew-sp-notice-body">
            <b>{notice.title}</b>
            <small>{notice.body}</small>
            {notice.botId ? (
              <button type="button" className="crew-sp-link" aria-label={`Open conversation: ${notice.title}`} onClick={() => onOpenBot(notice.botId ?? "")}>
                Open conversation
              </button>
            ) : null}
          </div>
        </div>
      ))}
    </div>
  );
}

/** Interrupted or failed work: last-known state only; nothing here implies an automatic resume or completion. */
export function RecoverySection({
  rows,
  goalState,
  onOpenBot,
}: {
  rows: readonly RecoveryRow[];
  goalState: string | null | undefined;
  onOpenBot: (botId: string) => void;
}) {
  if (rows.length === 0 && goalState !== "paused") return null;
  const crashLoop = rows.some((row) => row.crashLoop);
  return (
    <div className="crew-sp-recovery" role="group" aria-label="Recovery">
      {crashLoop ? (
        <p className="crew-sp-note">
          <b>Recovery.</b> Automatic resume paused after repeated interruptions. Resume is manual: the lead or Chief resumes the same attempt, and nothing resumes on its own. Last durable progress is the attempt's recorded evidence or checkpoint; unknown writes must be reconciled before resuming. No page action here starts a replacement attempt or resumes automatically.
        </p>
      ) : (
        <p className="crew-sp-note">
          <b>Recovery.</b> Interrupted or failed work keeps its last-known state. Unknown writes should be reconciled before resuming; resuming is explicit and a replacement attempt is never started automatically. The session view reports durable progress only when a resume or hold audit row recorded it; otherwise it stays Unknown.
        </p>
      )}
      {rows.length > 0 ? (
        <ul className="crew-sp-recovery-list">
          {rows.map((row) => (
            <li key={row.botId ?? row.name}>
              <span className="crew-sp-recovery-name">{row.name}</span>
              <span>{row.status}{row.taskTitle ? " · " + row.taskTitle : ""}{row.lastProgress ? " · last durable progress: " + row.lastProgress : crashLoop ? " · last durable progress: not recorded" : ""}{row.lastActivity ? " · last activity " + row.lastActivity : " · last activity not recorded"}</span>
              {row.botId ? (
                <button type="button" className="crew-sp-link" aria-label={`Open conversation: ${row.name}`} onClick={() => onOpenBot(row.botId ?? "")}>
                  Open conversation
                </button>
              ) : null}
            </li>
          ))}
        </ul>
      ) : null}
      {goalState === "paused" ? (
        <p className="crew-sp-note">The goal is paused. Resume it explicitly from the goal controls on the thread; nothing resumes on its own.</p>
      ) : null}
    </div>
  );
}

/**
 * Chief-visible monitoring delivery/clear record (W5 crew.monitoring): what was handed to the
 * Chief's run context as data and what resolved. Copy never claims the model acted on it and
 * never claims work was cancelled, stopped or retried.
 */
export function MonitoringRecordSection({ records }: { records: readonly SessionMonitoringRecord[] }) {
  const rows = records.flatMap((record, recordIndex) => {
    const clock = shortClock(record.at) ?? "Unknown";
    const safe = record.no_side_effects === true;
    return [
      ...record.delivered.map((entry, index) => ({
        key: "delivered:" + recordIndex + ":" + index,
        kind: "delivered" as const,
        title: "Monitoring notice delivered to Chief · " + entry.title,
        body: (entry.reason ? entry.reason + " " : "") + "Delivered to the Chief's run context at " + clock + " as data." + (safe ? " Nothing was cancelled, stopped or retried; no auto-cancel." : ""),
        pill: "Delivered",
        tone: "info",
      })),
      ...record.cleared.map((entry, index) => ({
        key: "cleared:" + recordIndex + ":" + index,
        kind: "cleared" as const,
        title: "Monitoring notice cleared · " + entry.title,
        body: safe ? "No longer active; Orbyn did not cancel, stop or retry anything. It resolved on its own or through the worker's progress." : "No longer active.",
        pill: "Cleared",
        tone: "muted",
      })),
    ];
  });
  const note = [...records].reverse().map((record) => record.note.trim()).find(Boolean) ?? "";
  if (rows.length === 0 && !note) return null;
  return (
    <div className="crew-sp-monitoring-record">
      {rows.length > 0 ? (
        <ul className="crew-sp-mlist" aria-label="Monitoring record">
          {rows.map((row) => (
            <li key={row.key} className="crew-sp-mrow" data-state={row.kind}>
              <div className="crew-sp-mrow-head">
                <b>{row.title}</b>
                <span className={"crew-sp-pill " + row.tone}>{row.pill}</span>
              </div>
              <p>{row.body}</p>
            </li>
          ))}
        </ul>
      ) : null}
      {note ? <p className="crew-sp-note">{note}</p> : null}
    </div>
  );
}

/** Skipped automatic CI-recheck wake records; closed fields only, no budget was consumed. */
export function WakeSuppressedSection({ records }: { records: readonly SessionWakeSuppressed[] }) {
  if (records.length === 0) return null;
  return (
    <div className="crew-sp-monitoring-record">
      <ul className="crew-sp-mlist" aria-label="Wake suppression record">
        {records.map((record, index) => (
          <li key={"wake:" + index} className="crew-sp-mrow" data-state="skipped">
            <div className="crew-sp-mrow-head">
              <b>{"CI recheck wake skipped · " + (shortClock(record.at) ?? "Unknown")}</b>
              <span className="crew-sp-pill muted">Skipped</span>
            </div>
            <p>{"Recheck " + record.recheck + " · redundant state · next check in " + record.next_check_secs + " s · useful work active · authority rechecked. No wake was consumed."}</p>
          </li>
        ))}
      </ul>
      <p className="crew-sp-note">Skipped only after the live goal, useful work, lease and authority checks passed. Nothing was cancelled or stopped.</p>
    </div>
  );
}
