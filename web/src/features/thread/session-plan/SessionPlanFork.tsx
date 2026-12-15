import { useState } from "react";
import type { SessionPlan } from "../../../generated/SessionPlan";
import { saveTextFile } from "../../../lib/download";
import { useAsync } from "../../../lib/useAsync";
import { Button } from "../../../ui/controls";
import { readSessionPlan } from "../api";
import { forkMarkdown, parseFork } from "./planForkFormat";

// A plan write can guard only one revision. Keep the fork portable until a write
// can also enforce source revision and project membership in the same transaction.
export function SessionPlanFork({ threadId, plan, revision, onCancel }: {
  threadId: string; plan: SessionPlan; revision: number; onCancel(): void;
}) {
  const read = useAsync(`fork:${threadId}:${revision}`, (signal) => readSessionPlan(threadId, signal));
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
      <p>This independent Markdown copy includes the source thread and plan IDs. All checklist steps start open. Acceptance checks are included. Private evidence notes stay in this session. Later changes stay separate.</p>
      {tooLarge ? <p role="alert">The fork exceeds 64 KiB with its source and checklist. Shorten the plan before forking.</p>
        : !valid ? <p role="alert">This plan can’t be represented as a fork. Export ordinary Markdown instead.</p> : <>
        <div className="sp-source" role="region" aria-label="Fork preview" tabIndex={0}>{markdown}</div>
        <p className="sp-note">To attach it, open a Solo session without a plan in this project. Choose Attach plan, then Import Markdown. In an empty draft, choose Use fork with checklist to copy the title, constraints and open steps. Review before saving.</p>
        <p className="sp-note">Downloading changes neither session and starts no work.</p>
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
