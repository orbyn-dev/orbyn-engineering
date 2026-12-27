import { Clock } from "lucide-react";
import { useLayoutEffect, useMemo, useRef, useState } from "react";
import { serviceUrl } from "../../../api/origin";
import type { WireThreadEvent } from "../../../api/types";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { outcomeType } from "../../../product/timeline/snapshots";
import type { ThreadLog } from "../../../product/timeline/types";
import { CheckpointEvidence, type CheckpointFailure } from "../../panels";
import { Button } from "../../../ui/controls";
import { findThreadFallback, focusIfDropped } from "../focus/focusRestore";
import "./sessionFollow.css";

interface Marker { seq: number; timestamp: number }

function markerOf(event: WireThreadEvent | undefined): Marker | null {
  if (!event || !Number.isSafeInteger(event.seq) || event.seq < 1) return null;
  const timestamp = Date.parse(event.ts);
  return Number.isFinite(timestamp) ? { seq: event.seq, timestamp } : null;
}

function readMarker(key: string) {
  try {
    const raw = localStorage.getItem(key);
    if (raw === null) return { marker: null, error: "" };
    const parsed = JSON.parse(raw) as Marker;
    if (Number.isSafeInteger(parsed.seq) && parsed.seq > 0 && typeof parsed.timestamp === "number" && Number.isFinite(new Date(parsed.timestamp).getTime())) {
      return { marker: parsed, error: "" };
    }
  } catch { /* Continue with an explicit recovery action. */ }
  return { marker: null, error: "Couldn’t read the checkpoint on this device." };
}

/** Count reported outcomes, never infer success from a tool ending or from the absence of a failure. */
function recap(log: ThreadLog, marker: Marker) {
  const index = log.events.findIndex((event) => event.seq === marker.seq);
  const anchor = log.events[index];
  if (index < 0 || markerOf(anchor)?.timestamp !== marker.timestamp) return null;
  const updates = log.events.slice(index + 1);
  const failures = new Set<string>();
  const evidence: CheckpointFailure[] = [];
  let runErrors = 0;
  let lastResult = "";
  for (const [offset, wire] of updates.entries()) {
    if (wire.seq !== marker.seq + offset + 1) return null;
    const event = wire.event;
    if (event.type === "RUN_ERROR") {
      runErrors++;
      if (wire.run_id) evidence.push({ wire });
      lastResult = "Run failed";
    } else if (event.type === "RUN_FINISHED") {
      const result = outcomeType(event.outcome);
      lastResult = result === "success" ? "Run finished successfully" : result === "cancelled" ? "Run cancelled" : "";
    } else if (event.type === "CUSTOM") {
      if (event.name === "thread.rewound") return null;
      const value = event.value;
      if (!value || typeof value !== "object" || Array.isArray(value) || typeof value.toolCallId !== "string") continue;
      if ((event.name === "tool.outcome" && value.outcome === "failure")
        || (event.name === "tool.finished" && typeof value.exitCode === "number" && value.exitCode !== 0)) {
        const key = JSON.stringify([wire.run_id, value.toolCallId]);
        if (wire.run_id && value.toolCallId && !failures.has(key)) evidence.push({ wire, callId: value.toolCallId });
        failures.add(key);
      }
    }
  }
  const files = new Set<string>();
  let reports = 0;
  let pending = 0, decisions = 0;
  for (const item of log.items) {
    if (item.seq <= marker.seq || item.seq > log.lastSeq) continue;
    if (item.kind === "diff") for (const file of item.files) files.add(file.path);
    if (item.kind === "bot_result") reports++;
    if (item.kind === "approval") {
      if (item.approval.state === "pending") pending++;
      else if (item.approval.state === "allowed" || item.approval.state === "denied") decisions++;
    }
  }
  const rows = [
    lastResult,
    runErrors && `Run errors · ${runErrors}`,
    failures.size && `Failed calls · ${failures.size}`,
    files.size && `Files reported changed · ${files.size}`,
    decisions && `Approval decisions · ${decisions}`,
    pending && `Approvals reported pending · ${pending}`,
    reports && `Crew reports · ${reports}`,
  ].filter(Boolean);
  return { count: updates.length, rows, evidence, reported: runErrors + failures.size };
}

export function SessionCheckpoint({ threadId }: { threadId: string }) {
  const key = "orbyn.session-checkpoint.v1:" + JSON.stringify([new URL(serviceUrl("/"), window.location.href).origin, threadId]);
  return <Checkpoint key={key} storageKey={key} threadId={threadId} />;
}

function Checkpoint({ threadId, storageKey }: { threadId: string; storageKey: string }) {
  const log = useThreadLogs((state) => state.logs[threadId]);
  const [{ marker, error }, setStored] = useState(() => readMarker(storageKey));
  const sectionRef = useRef<HTMLElement>(null);
  const saveBtnRef = useRef<HTMLButtonElement>(null);
  const clearBtnRef = useRef<HTMLButtonElement>(null);
  const pendingFocusRef = useRef<"clear" | "save" | null>(null);
  const { latest, changes } = useMemo(() => {
    const end = log?.events.at(-1);
    if (!log || !end || end.seq !== log.lastSeq || log.events.some((event) => event.thread_id !== threadId)) {
      return { latest: null, changes: null };
    }
    return { latest: markerOf(end), changes: marker && recap(log, marker) };
  }, [log, marker, threadId]);
  useLayoutEffect(() => {
    const target = pendingFocusRef.current;
    if (!target || (target === "clear" ? !marker : Boolean(marker))) return;
    pendingFocusRef.current = null;
    focusIfDropped(target === "clear" ? clearBtnRef.current ?? findThreadFallback(sectionRef.current) : saveBtnRef.current ?? findThreadFallback(sectionRef.current));
  }, [marker, latest, changes?.count]);
  function save(next: Marker | null) {
    const hadFocus = Boolean(sectionRef.current?.contains(document.activeElement));
    try {
      if (next) localStorage.setItem(storageKey, JSON.stringify(next));
      else localStorage.removeItem(storageKey);
      if (hadFocus) pendingFocusRef.current = next ? "clear" : "save";
      setStored({ marker: next, error: "" });
    } catch {
      pendingFocusRef.current = null;
      setStored({ marker, error: next ? "Couldn’t save a checkpoint on this device." : "Couldn’t clear the checkpoint on this device." });
    }
  }
  const summaryText = !latest
    ? "Session history isn’t available here yet."
    : !marker
      ? "Mark the latest loaded event to compare activity when you return."
      : !changes
        ? "History is incomplete or has changed. Review the session before setting a new checkpoint."
        : !changes.count
          ? "No newer events in the loaded history."
          : `${changes.count} new ${changes.count === 1 ? "event" : "events"} in loaded history`;
  return <section ref={sectionRef} aria-label="Since you left" tabIndex={-1} className="sp-chk-strip">
    <div className="sp-chk-top">
      <div className="sp-chk-lead">
        <Clock size={14} aria-hidden="true" />
        <strong className="sp-chk-title">Since you left</strong>
        <span className="sp-chk-text">{summaryText}</span>
      </div>
      <div className="sp-chk-actions">
        {latest && (!marker || !changes || changes.count > 0) && <Button ref={saveBtnRef} small onClick={() => save(latest)}>
          {marker ? "Update checkpoint" : "Set checkpoint"}
        </Button>}
        {marker && <Button ref={clearBtnRef} small tone="quiet" onClick={() => save(null)}>Clear checkpoint</Button>}
      </div>
    </div>
    {marker && <p className="sp-chk-meta">Last marked event · {new Date(marker.timestamp).toLocaleString()}</p>}
    {changes && changes.count > 0 && changes.rows.length > 0 && (
      <ul className="sp-chk-rows">{changes.rows.map((row, i) => <li key={i}>{row}</li>)}</ul>
    )}
    <CheckpointEvidence threadId={threadId} log={log} failures={changes?.evidence} reported={changes?.reported} />
    {error && <p role="alert" className="field-error">{error}</p>}
  </section>;
}
