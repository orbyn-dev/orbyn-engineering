import { useLayoutEffect, useRef, useState } from "react";
import type { SessionPlan } from "../../../generated/SessionPlan";
import { saveTextFile } from "../../../lib/download";
import { useAsync } from "../../../lib/useAsync";
import { Button } from "../../../ui/controls";
import { readSessionPlan } from "../api";
import { forkMarkdown, parseFork } from "./planForkFormat";

// A plan write can guard only one revision. Keep the fork portable until a write
// can also enforce source revision and project membership in the same transaction.
export function SessionPlanFork({ threadId, plan, revision, onCancel, onStatusChange }: {
  threadId: string; plan: SessionPlan; revision: number; onCancel(): void; onStatusChange?: () => void;
}) {
  const read = useAsync(`fork:${threadId}:${revision}`, (signal) => readSessionPlan(threadId, signal));
  const prevStatus = useRef(read.status);
  useLayoutEffect(() => {
    if (prevStatus.current === read.status) return;
    prevStatus.current = read.status;
    onStatusChange?.();
  }, [read.status, onStatusChange]);
  const [result, setResult] = useState<"failed" | "requested" | null>(null);
  const markdown = forkMarkdown(threadId, plan, revision);
  const tooLarge = new TextEncoder().encode(markdown).length > 65536;
  const valid = Boolean(parseFork(markdown));
  const current = read.status === "ready" && read.data.revision === revision && read.data.plan?.id === plan.id;
  function download() {
    try {
      saveTextFile(`plan-fork-r${revision}.md`, markdown, "text/markdown;charset=utf-8");
      setResult("requested");
    } catch {
      setResult("failed");
    }
  }
  return <>
    {read.status === "loading" && <p role="status">Checking the source revision…</p>}
    {read.status === "error" && <p role="alert">{read.error.message} <Button onClick={read.reload}>Retry</Button></p>}
    {read.status === "ready" && !current && <p role="alert">The source plan changed. Reopen Session to review the latest revision.</p>}
    {current && <>
      <p>Independent Markdown copy with open steps and acceptance checks (excludes private notes).</p>
      {tooLarge ? <p role="alert">The fork exceeds 64 KiB with its source and checklist. Shorten the plan before forking.</p>
        : !valid ? <p role="alert">This plan can’t be represented as a fork. Export ordinary Markdown instead.</p> : <>
        <div className="sp-source" role="region" aria-label="Fork preview" tabIndex={0}>{markdown}</div>
        <p className="sp-note">Import this file into another session via Attach plan → Import Markdown.</p>
        {result === "failed" && <p role="alert">Couldn’t download the draft. Try again.</p>}
        {result === "requested" && <p role="status">Download requested. No plan was attached.</p>}
      </>}
    </>}
    <div className="sp-line">
      <Button onClick={onCancel}>Back to plan</Button>
      {current && valid && <Button tone="primary" onClick={download}>Download fork draft</Button>}
    </div>
  </>;
}
