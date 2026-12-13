import { useLayoutEffect, useMemo, useRef, useState } from "react";
import type { WireThreadEvent } from "../../../api/types";
import { fullTime } from "../../../lib/format";
import { withoutRewound } from "../../../product/timeline/projection";
import type { ThreadLog, ToolItem } from "../../../product/timeline/types";
import { Button } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { activityRows, type ActivityRow } from "./activityView";
import { CallEvidence } from "./FailedCall";
import "./ActivityPanel.css";

export interface CheckpointFailure { wire: WireThreadEvent; callId?: string }
interface Match { key: string; row: ActivityRow }
const BATCH = 8;

// Outcome records patch a tool start. A reused engine ID in the same run is ambiguous.
function matches(log: ThreadLog, reports: CheckpointFailure[], limit: number) {
  const starts = new Map<string, WireThreadEvent | null>();
  const callKey = (run: string | null, call: string) => JSON.stringify([run, call]);
  const wanted = new Set<string>();
  const sequences = new Set<number>();
  for (const { wire, callId } of reports) {
    if (callId) wanted.add(callKey(wire.run_id, callId));
    else sequences.add(wire.seq);
  }
  const events = withoutRewound(log.events);
  let contiguousFrom = events[0]?.seq ?? 0;
  let last = contiguousFrom - 1;
  for (const wire of events) {
    if (wire.seq !== last + 1) contiguousFrom = wire.seq;
    last = wire.seq;
    if (wire.event.type !== "TOOL_CALL_START") continue;
    const key = callKey(wire.run_id, wire.event.toolCallId);
    if (wanted.has(key)) starts.set(key, starts.has(key) ? null : wire);
  }
  // Keep the scan linear, but parse tool arguments and format labels only for the visible batch.
  for (const start of starts.values()) if (start) sequences.add(start.seq);
  const entries = new Map(log.timeline.filter((entry) => sequences.has(entry.seq)).map((entry) => [entry.seq, entry]));
  const tools = new Map<number, ToolItem>();
  for (const item of log.items) if (item.kind === "tool" && sequences.has(item.seq)) tools.set(item.seq, item);
  const result: Match[] = [];
  for (const { wire, callId } of reports) {
    const start = callId ? starts.get(callKey(wire.run_id, callId)) : wire;
    if (!start || !Number.isSafeInteger(start.seq) || start.seq < 1 || start.seq < contiguousFrom || (callId && start.seq >= wire.seq)) continue;
    const entry = entries.get(start.seq);
    if (!entry) continue;
    const tool = tools.get(start.seq);
    const [row] = activityRows({ events: [start], timeline: [entry], items: tool ? [tool] : [] });
    if (!row?.failed || row.runId !== wire.run_id || row.entry.ts !== start.ts) continue;
    if (callId && (row.tool?.callId !== callId || row.tool.runId !== wire.run_id)) continue;
    const key = JSON.stringify([wire.thread_id, wire.run_id, wire.seq, wire.ts, start.seq, start.ts, callId]);
    result.push({ key, row });
    if (result.length > limit) break;
  }
  return result;
}

export function CheckpointEvidence({ threadId, log, failures, reported = 0 }: {
  threadId: string; log?: ThreadLog; failures?: CheckpointFailure[]; reported?: number;
}) {
  const [limit, setLimit] = useState(BATCH);
  const available = useMemo(() => log && failures?.length ? matches(log, failures, limit) : [], [log, failures, limit]);
  const [selected, setSelected] = useState<Match | null>(null);
  const origin = useRef<{ button: HTMLElement; region: HTMLElement | null; body: HTMLElement | null; top: number } | null>(null);
  const row = selected && available.find((item) => item.key === selected.key &&
    item.row.entry.label === selected.row.entry.label && item.row.entry.detail === selected.row.entry.detail &&
    item.row.tool?.args === selected.row.tool?.args && item.row.tool?.result === selected.row.tool?.result &&
    item.row.tool?.output === selected.row.tool?.output && item.row.tool?.exitCode === selected.row.tool?.exitCode)?.row;
  useLayoutEffect(() => {
    const saved = origin.current;
    if (selected || !saved) return;
    origin.current = null;
    const target = saved.button.isConnected ? saved.button : saved.region;
    target?.focus({ preventScroll: true });
    if (saved.body) saved.body.scrollTop = saved.top;
  }, [selected]);
  const close = () => setSelected(null);
  return <>
    {available.length > 0 && <div className="sp-line">
      {available.slice(0, limit).map(({ key, row }) => <Button small key={key} onClick={(event) => {
        const button = event.currentTarget;
        const body = button.closest<HTMLElement>(".dialog-body");
        origin.current = { button, body, region: button.closest("section"), top: body?.scrollTop ?? 0 };
        setSelected({ key, row });
      }}>{row.tool ? "Review failed call" : "Review run error"} · Event {row.entry.seq}</Button>)}
      {available.length > limit && <Button small tone="quiet" onClick={() => setLimit(limit + BATCH)}>Show more failures</Button>}
    </div>}
    {available.length <= limit && available.length < reported &&
      <p className="sp-note">Some failures have no matching event in the loaded Activity history.</p>}
    {selected && <Dialog title="Activity evidence" className="session-plan" onClose={close}
      footer={<Button data-dialog-focus onClick={close}>Back to Session</Button>}>
      {!row ? <p role="alert">This event is no longer available in the loaded history.</p> : <>
        <strong>{row.label}</strong>
        <div className="activity-drawer">
          {row.tool ? <CallEvidence readOnly threadId={threadId} tool={row.tool} label={row.label} /> : <>
            <p>{fullTime(row.entry.ts)} · Event {row.entry.seq}</p>
            {row.entry.detail && <pre tabIndex={0}>{row.entry.detail}</pre>}
          </>}
        </div>
      </>}
    </Dialog>}
  </>;
}
