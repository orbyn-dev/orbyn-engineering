import { Lock } from "lucide-react";
import { readRedactionLedger } from "../../../api/redaction";
import type { RedactionLedger as RedactionLedgerData } from "../../../generated/RedactionLedger";
import { clockTime, fullTime } from "../../../lib/format";
import { useAsync, type AsyncState } from "../../../lib/useAsync";
import { hiddenValuesWords } from "../../../product/composer/hiddenValues";
import { useUi } from "../../../product/state/ui";
import { Empty, ErrorState } from "../../../product/ui/states";
import "./RedactionLedger.css";

/** Reads the read-only redaction ledger (optionally filtered to one thread). */
export function useRedactionLedger(threadId?: string) {
  const key = threadId ? `redaction-ledger:${threadId}` : "redaction-ledger:all";
  return useAsync(key, (signal) => readRedactionLedger({ threadId, limit: 50 }, signal));
}

/** True when a thread's Activity tab should render the Crew ledger section (entries present or HTTP error). */
export function hasThreadLedger(state: AsyncState<RedactionLedgerData>): boolean {
  if (state.status === "ready") return state.data.entries.length > 0;
  if (state.status === "error") return state.error.status >= 400;
  return false;
}

/**
 * Displays read-only redaction ledger entries: non-interactive "On, locked" badge, timestamps,
 * source/category context, masked summaries and muted "N values hidden" counts, with no reveal control.
 */
export function RedactionLedgerView({
  state,
  onRetry,
  threadId,
  title = "Crew ledger",
  showLockBadge = true,
  hideWhenEmpty = false,
}: {
  state: AsyncState<RedactionLedgerData>;
  onRetry(): void;
  threadId?: string;
  title?: string | null;
  showLockBadge?: boolean;
  hideWhenEmpty?: boolean;
}) {
  const timestampFormat = useUi((ui) => ui.timestampFormat);

  if (state.status === "loading") {
    return hideWhenEmpty ? null : <p className="muted" role="status">Loading…</p>;
  }

  if (state.status === "error") {
    if (hideWhenEmpty && state.error.status < 400) return null;
    return (
      <section className="redact-ledger" aria-label={title ?? "Redaction ledger"}>
        <ErrorState compact title="Can’t read redaction ledger" failure={state.error} onRetry={onRetry} />
      </section>
    );
  }

  const { entries } = state.data;
  if (entries.length === 0) {
    if (hideWhenEmpty) return null;
    return (
      <section className="redact-ledger" aria-label={title ?? "Redaction ledger"}>
        {title !== null || showLockBadge ? (
          <div className="redact-ledger-head">
            {title ? <span className="redact-ledger-title">{title}</span> : null}
            {showLockBadge ? <span className="redact-ledger-lock"><Lock size={12} aria-hidden />On, locked</span> : null}
          </div>
        ) : null}
        <Empty title="No redaction ledger entries yet" />
      </section>
    );
  }

  return (
    <section className="redact-ledger" aria-label={title ?? "Redaction ledger"}>
      {title !== null || showLockBadge ? (
        <div className="redact-ledger-head">
          {title ? <span className="redact-ledger-title">{title}</span> : null}
          {showLockBadge ? <span className="redact-ledger-lock"><Lock size={12} aria-hidden />On, locked</span> : null}
        </div>
      ) : null}
      <ol className="redact-ledger-list" aria-label="Redaction ledger entries">
        {entries.map((entry) => (
          <li key={entry.id} className="redact-ledger-item">
            <div className="redact-ledger-meta">
              <time dateTime={entry.at} title={fullTime(entry.at)}>
                {clockTime(entry.at, timestampFormat)}
              </time>
              <span>{entry.source === "crew" ? "Crew" : "Settings"}</span>
              {entry.category ? <span className="redact-ledger-cat">{entry.category}</span> : null}
              {!threadId && entry.thread_id ? <span>{entry.thread_id}</span> : null}
            </div>
            <p className="redact-ledger-summary">{entry.summary}</p>
            <span className="redact-ledger-count">
              {entry.hidden_count > 0 ? hiddenValuesWords(entry.hidden_count) : "Nothing hidden"}
            </span>
          </li>
        ))}
      </ol>
    </section>
  );
}

/** Self-loading redaction ledger view for Settings › Secrets and standalone tests. */
export function RedactionLedger({
  threadId,
  title = "Crew ledger",
  showLockBadge = true,
  hideWhenEmpty = false,
}: {
  threadId?: string;
  title?: string | null;
  showLockBadge?: boolean;
  hideWhenEmpty?: boolean;
}) {
  const read = useRedactionLedger(threadId);
  return (
    <RedactionLedgerView
      state={read}
      onRetry={() => void read.reloadNow()}
      threadId={threadId}
      title={title}
      showLockBadge={showLockBadge}
      hideWhenEmpty={hideWhenEmpty}
    />
  );
}
