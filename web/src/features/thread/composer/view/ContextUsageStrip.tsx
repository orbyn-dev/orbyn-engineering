import { useEffect, useId, useRef, useState } from "react";
import type { UsageSessionRow } from "../../../../api/types";
import { useAsync } from "../../../../lib/useAsync";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import { openUsageSession } from "../../../usage";
import { api } from "../../api";
import { usageShare } from "./ComposerExtras";

const count = (value: number) => Math.round(value).toLocaleString("en-US");

const percentText = (share: number | null): string => {
  if (share === null) return "Unknown";
  return share < 10 ? `${share.toFixed(1).replace(/\.0$/, "")}%` : `${Math.round(share)}%`;
};

const cacheHitText = (share: number): string => {
  const percent = share * 100;
  return Number.isInteger(percent) ? `${percent}%` : `${percent.toFixed(2)}%`;
};

function sessionStats(row: UsageSessionRow | null, loading: boolean): string {
  if (!row) return loading ? "Session · reading…" : "Session usage · not recorded";
  if (row.unknown) return "Session Unknown · provider reported no usage";
  if (row.measured_zero) return "Session 0 tokens · not started";
  const parts: string[] = [`Session ${row.cumulative_tokens === null ? "Unknown" : `${count(row.cumulative_tokens)} tokens`}`];
  if (row.cache_hit !== null) parts.push(`${cacheHitText(row.cache_hit)} cache hit`);
  if (row.speed_tokens_per_second !== null) parts.push(`~${Math.round(row.speed_tokens_per_second)} tok/s`);
  if (row.turns !== null) parts.push(`${row.turns} turn${row.turns === 1 ? "" : "s"}`);
  if (row.steps !== null) parts.push(`${row.steps} steps`);
  return parts.join(" · ");
}

/**
 * The composer's two readings (chat-context-usage): current context occupancy for the next
 * request and cumulative session usage across every model call so far. The popover explains
 * why they are different; neither is spend, and neither replaces the Usage page.
 */
export function ContextUsageStrip({ threadId }: { threadId: string }) {
  const usage = useThreadLogs((state) => state.logs[threadId]?.usage);
  const share = usageShare(usage);
  const session = useAsync(
    `usage-session:${threadId}:${share ? `${share.used}:${share.window}` : "none"}`,
    (signal) => api.usageSessions(undefined, threadId, signal),
    { enabled: share !== null },
  );
  const [open, setOpen] = useState(false);
  const [pinned, setPinned] = useState(false);
  const popId = useId();
  const root = useRef<HTMLDivElement>(null);
  useEffect(() => {
    setOpen(false);
    setPinned(false);
  }, [threadId]);
  useEffect(() => {
    if (!open) return;
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      root.current?.querySelector<HTMLButtonElement>(".context-strip-meter")?.focus();
      // Focus first: the meter's focus handler opens the popover, so closing after it keeps
      // Escape reliable while the button holds focus.
      setOpen(false);
      setPinned(false);
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [open]);
  if (!share) return null;
  const percent = Math.min((share.used / share.window) * 100, 100);
  const shown = percentText(percent);
  // A wrong-shaped answer stays an honest empty reading rather than throwing in the strip.
  const sessions = session.data && Array.isArray(session.data.sessions) ? session.data.sessions : [];
  const row = sessions.find((entry) => entry && typeof entry === "object" && typeof entry.thread_id === "string") ?? null;
  const loading = session.status === "loading";
  const stats = sessionStats(row, loading);
  const tokensText = row
    ? row.unknown || row.cumulative_tokens === null
      ? "Unknown"
      : count(row.cumulative_tokens)
    : loading
      ? "…"
      : "—";
  const sessionNote = row
    ? row.unknown
      ? "The provider reported no usage; Unknown is not zero."
      : row.measured_zero
        ? "No call has run in this session yet: a measured zero."
        : "Cumulative across every model call in this session, including cache reads and output. It never estimates a remaining allowance."
    : loading
      ? "Reading session usage…"
      : "No request-level usage is recorded for this session yet.";
  const close = () => {
    setOpen(false);
    setPinned(false);
  };
  return (
    <div
      className="context-strip"
      ref={root}
      onMouseEnter={() => setOpen(true)}
      onMouseLeave={() => {
        if (!pinned) setOpen(false);
      }}
      onBlur={(event) => {
        if (!root.current?.contains(event.relatedTarget as Node | null)) close();
      }}
    >
      <button
        type="button"
        className="context-strip-meter"
        aria-expanded={open}
        aria-controls={popId}
        aria-label={`Two readings: context ${shown} used, session ${tokensText} tokens`}
        onClick={() => {
          if (open && pinned) close();
          else {
            setPinned(true);
            setOpen(true);
          }
        }}
        onFocus={() => setOpen(true)}
      >
        Context <b>{shown}</b>
        <span className="context-strip-bar" aria-hidden>
          <i style={{ width: `${percent}%` }} />
        </span>
      </button>
      <span className="context-strip-stats">{stats}</span>
      <button type="button" className="context-strip-link" onClick={openUsageSession}>
        Usage
      </button>
      {open ? (
        <div className="context-pop" id={popId} role="note">
          <b>Two different readings</b>
          <div className="context-pop-row">
            <span>
              Context occupancy — current prompt and conversation: {count(share.used)} of {count(share.window)} tokens. Not cumulative and not spending.
            </span>
            <strong>{shown}</strong>
          </div>
          <div className="context-pop-row">
            <span>
              Session usage — cumulative across every model call in this session, including cache reads and output. It never estimates a remaining allowance.
            </span>
            <strong>{tokensText}</strong>
          </div>
          <small>{sessionNote}</small>
          <small>
            Opens on hover or keyboard focus; Escape closes. The compact meter stays in the composer; the full breakdown is in Usage.
          </small>
        </div>
      ) : null}
    </div>
  );
}
