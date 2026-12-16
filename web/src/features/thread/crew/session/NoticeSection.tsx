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
              <button type="button" className="crew-sp-link" onClick={() => onOpenBot(notice.botId ?? "")}>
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
  return (
    <div className="crew-sp-recovery" role="group" aria-label="Recovery">
      <p className="crew-sp-note">
        <b>Recovery.</b> Interrupted or failed work keeps its last-known state. Unknown writes should be reconciled before resuming; resuming is explicit and a replacement attempt is never started automatically. The session view does not report durable progress yet, so progress stays Unknown.
      </p>
      {rows.length > 0 ? (
        <ul className="crew-sp-recovery-list">
          {rows.map((row) => (
            <li key={row.botId ?? row.name}>
              <span className="crew-sp-recovery-name">{row.name}</span>
              <span>{row.status}{row.taskTitle ? " · " + row.taskTitle : ""}{row.lastActivity ? " · last activity " + row.lastActivity : " · last activity Unknown"}</span>
              {row.botId ? (
                <button type="button" className="crew-sp-link" onClick={() => onOpenBot(row.botId ?? "")}>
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
