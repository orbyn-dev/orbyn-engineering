import { useEffect, useRef, useState } from "react";
import { fullTime, workDuration } from "../../../lib/format";
import { useAsync } from "../../../lib/useAsync";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useWorkspace } from "../../../product/state/workspace";
import { useUi } from "../../../product/state/ui";
import { copyText } from "../../../product/ui/copyText";
import { callOutcome, parsed, paths } from "../../../product/timeline/toolTrace";
import type { ToolItem } from "../../../product/timeline/types";
import { Button } from "../../../ui/controls";
import { api } from "../api";
import { addTerminalChip } from "../terminal/terminalChip";
import { evidenceFor, storedEvidence } from "./evidence";

function StoredItem({ threadId, tool }: { threadId: string; tool: ToolItem }) {
  const read = useAsync(JSON.stringify(["activity-item", threadId, tool.runId, tool.callId, tool.seq]),
    (signal) => api.threadItem(threadId, tool.callId, signal), { fresh: true });
  if (read.status === "loading") return <p role="status">Loading stored item…</p>;
  if (read.status === "error") {
    const { status } = read.error;
    const transient = status === 0 || status === 408 || status === 429 || status >= 500;
    return <div role="alert">
      {status === 403 || status === 401 ? "You don’t have access to this item." : status === 404 ? "No stored item is available." : "Couldn’t read the stored item."}
      {transient ? <Button small onClick={() => void read.reloadNow()}>Retry read</Button> : null}
    </div>;
  }
  return <pre tabIndex={0} className="activity-failed-log">{storedEvidence(read.data, tool)}</pre>;
}

export function CallEvidence({ tool, threadId, label, readOnly = false }: { tool: ToolItem; threadId: string; label: string; readOnly?: boolean }) {
  const [inspect, setInspect] = useState(false);
  const storedRef = useRef<HTMLDivElement>(null);
  const pendingInspectFocus = useRef(false);
  useEffect(() => {
    if (!inspect || !pendingInspectFocus.current) return;
    pendingInspectFocus.current = false;
    const active = document.activeElement;
    if (active === null || active === document.body || active === document.documentElement) {
      storedRef.current?.focus({ preventScroll: true });
    }
  }, [inspect]);
  const evidence = evidenceFor(tool);
  const elapsed = Date.parse(tool.endedAt ?? "") - Date.parse(tool.ts);
  const exit = tool.exitCode ?? (evidence.kind === "summary" ? evidence.exitCode : null);
  const run = useThreadLogs((state) => tool.runId ? state.logs[threadId]?.runs[tool.runId] : undefined);
  const active = useWorkspace((state) => state.threads[threadId]?.active_run?.id);
  const outcome = callOutcome(tool, run?.outcome === "cancelled");
  const running = !tool.done && !!tool.runId && tool.runId === active && outcome !== "failed";
  const path = paths(parsed(tool.args))[0];
  const status = [
    running ? "Running" : outcome === "failed" ? "Failed" : outcome === "success" ? "Succeeded" : outcome === "no-result" ? "No result reported" : "Outcome unknown",
    Number.isFinite(elapsed) && elapsed >= 0 ? workDuration(elapsed) : null,
    exit === null ? null : `exit ${exit}`,
  ].filter(Boolean).join(" · ");
  const draft = () => {
    if (evidence.kind !== "log") return;
    const fields = {
      title: "Activity output", output: evidence.text, lineStart: 1, lineEnd: evidence.text.split("\n").length,
      command: label, exitCode: exit,
    };
    if (addTerminalChip(threadId, fields, "This output is too long for one message. Filter it first.")) {
      useUi.getState().pushToast("Output added to your draft");
    }
  };
  return (
    <section className="activity-evidence" aria-label="Call evidence">
      <p>{tool.name}</p>
      {path ? <p>{path}</p> : null}
      <p>{status}</p>
      <p>{fullTime(tool.ts) || "Time unavailable"} · Event {tool.seq}</p>
      {evidence.kind === "log" ? (
        <>
          <pre tabIndex={0} className="activity-failed-log">{evidence.text}</pre>
          {evidence.truncated ? <p>Showing part of the output.</p> : null}
          {!readOnly && <div className="activity-failed-acts">
            <Button small tone="quiet" onClick={() => void copyText(evidence.text, "Visible log copied")}>Copy visible log</Button>
            {outcome === "failed" ? <Button small onClick={draft}>Draft follow-up</Button> : null}
          </div>}
        </>
      ) : evidence.kind === "summary" ? (
        <>
          <p>Full output unavailable</p>
          <pre className="activity-failed-log">{evidence.text}</pre>
          {!readOnly && <Button small onClick={() => void copyText(evidence.text, "Summary copied")}>Copy summary</Button>}
        </>
      ) : <p>{evidence.kind === "redacted" ? "Output redacted." : evidence.kind === "missing"
        ? "Output wasn’t kept for this call. Cause unknown." : "No output recorded for this call."}</p>}
      {!readOnly && tool.runId && tool.callId && evidence.kind !== "redacted" ? (
        inspect ? (
          <div ref={storedRef} tabIndex={-1} role="region" aria-label="Stored item">
            <StoredItem threadId={threadId} tool={tool} />
          </div>
        ) : (
          <Button small tone="quiet" onClick={() => { pendingInspectFocus.current = true; setInspect(true); }}>Inspect stored item</Button>
        )
      ) : null}
    </section>
  );
}
