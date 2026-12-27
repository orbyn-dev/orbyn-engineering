import { useLayoutEffect, useRef, useState } from "react";
import type { RecentRequest } from "../../../generated/RecentRequest";
import { Button } from "../../../ui/controls";
import { readRecentRequests } from "../api";
import { SettingsBanner } from "../rows/SettingsBanner";
import { SettingRow } from "../rows/SettingRow";

const DAY_MS = 86_400_000;

/** Today by the clock, yesterday named, anything older by date: Recent problems and Recent requests share it. */
export function problemTime(iso: string, now = new Date()): string {
  return timeInDay(iso, (at) => at.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false }), now);
}

/** A request's end time: the same day words as Recent problems, with seconds. */
function requestTime(iso: string, now = new Date()): string {
  return timeInDay(iso, (at) => at.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit", hour12: false }), now);
}

function timeInDay(iso: string, clock: (at: Date) => string, now: Date): string {
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return iso;
  const time = clock(at);
  const days = Math.round((new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime() - new Date(at.getFullYear(), at.getMonth(), at.getDate()).getTime()) / DAY_MS);
  return days <= 0 ? time : days === 1 ? `Yesterday ${time}` : `${at.toLocaleDateString([], { day: "numeric", month: "short" })} ${time}`;
}

/** Milliseconds as the requests frame writes them: whole, with thousands separators. */
const requestDuration = (ms: number) => `${Math.round(ms).toLocaleString("en-US")} ms`;

/** The outcome as the requests frame writes it; anything else is shown as the service sent it. */
const outcomeWord = (outcome: string) =>
  outcome === "succeeded" ? "Succeeded" : outcome === "failed" ? "Failed" : outcome === "interrupted" ? "Interrupted" : outcome;

type RequestsState =
  | { status: "idle" }
  | { status: "loading" }
  | { status: "ready"; requests: RecentRequest[] }
  | { status: "error" };

/** Recent requests: closed by default, read from the service only when opened. */
export function RecentRequestsGroup() {
  const [open, setOpen] = useState(false);
  const [state, setState] = useState<RequestsState>({ status: "idle" });
  const request = useRef<{ id: number; controller: AbortController } | null>(null);
  const mounted = useRef(true);
  useLayoutEffect(() => { mounted.current = true; return () => { mounted.current = false; request.current?.controller.abort(); }; }, []);
  const load = () => {
    request.current?.controller.abort();
    const controller = new AbortController();
    const id = (request.current?.id ?? 0) + 1;
    request.current = { id, controller };
    setState({ status: "loading" });
    readRecentRequests(controller.signal).then(
      (data) => { if (mounted.current && request.current?.id === id) setState({ status: "ready", requests: data.requests }); },
      (error: unknown) => {
        if (!mounted.current || request.current?.id !== id) return;
        if (error instanceof DOMException && error.name === "AbortError") return;
        setState({ status: "error" });
      },
    );
  };
  const toggle = () => {
    if (open) {
      request.current?.controller.abort();
      setOpen(false);
    } else {
      setOpen(true);
      load();
    }
  };
  const rows = state.status === "ready" ? state.requests : [];
  return <>
    <SettingRow title="Recent requests" description={rows.length > 0 ? "100 most recent" : undefined}>
      <Button small aria-expanded={open} aria-label={open ? "Hide recent requests" : "Show recent requests"} onClick={toggle}>{open ? "Hide" : "Show"}</Button>
    </SettingRow>
    {open && state.status === "loading" ? <p className="t3" role="status" style={{ fontSize: 12, padding: "6px 0" }}>Loading recent requests…</p> : null}
    {open && state.status === "error" ? <SettingsBanner tone="err" actions={<Button small onClick={load}>Try again</Button>}>
      Couldn’t read recent requests.
    </SettingsBanner> : null}
    {open && state.status === "ready" ? (rows.length === 0
      ? <p className="t3" style={{ fontSize: 12, padding: "6px 0" }}>No requests yet.</p>
      : <div className="set-tbl-scroll">
        <div className="set-tbl set-requests-tbl" role="table" aria-label="Recent requests">
          {rows.map((entry, at) => <div key={`${entry.ended_at}:${at}`} role="row" className="set-tr">
            <span role="cell">{entry.name}</span>
            <span role="cell" className="t3">{requestDuration(entry.duration_ms)}</span>
            <span role="cell" className="t3">{requestTime(entry.ended_at)}</span>
            <span role="cell" className={entry.outcome === "failed" ? "fail" : "t3"}>{outcomeWord(entry.outcome)}</span>
          </div>)}
        </div>
      </div>) : null}
  </>;
}
