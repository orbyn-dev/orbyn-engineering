import { checkLimitProblem } from "../../../lib/planChecks";
import { dependencyLabel } from "../../../lib/sessionPlanSteps";
import { Check, Circle } from "lucide-react";
import { useRef, useState } from "react";
import { serviceUrl } from "../../../api/origin";
import type { SessionPlan } from "../../../generated/SessionPlan";
import type { SessionPlanState } from "../../../generated/SessionPlanState";
import { saveTextFile } from "../../../lib/download";
import { useWorkspace } from "../../../product/state/workspace";
import { Button } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { SessionPlanComparison } from "../session-plan/SessionPlanComparison";
import { encodeDraft, parseDraft, readDraft, reconcileDraft, type DraftScope } from "./sessionDraftFile";

function scopeFor(threadId: string): DraftScope | null {
  const thread = useWorkspace.getState().threads[threadId];
  if (!thread?.project_id || thread.project_removed) return null;
  try {
    // The desktop asset URL can carry service configuration. Only bind the service origin.
    const origin = new URL(serviceUrl("/"), window.location.href).origin;
    return origin === "null" ? null : { origin, projectId: thread.project_id, threadId };
  } catch { return null; }
}

export function SessionDraftFiles({ threadId, current, draft, onChange }: {
  threadId: string;
  current: SessionPlanState;
  draft: SessionPlan;
  onChange(next: SessionPlan): void;
}) {
  const [scope] = useState(() => scopeFor(threadId));
  const title = useWorkspace((state) => state.threads[threadId]?.title);
  const picker = useRef<HTMLInputElement>(null);
  const [reading, setReading] = useState(false);
  const [error, setError] = useState("");
  const [confirming, setConfirming] = useState(false);
  const privateSteps = draft.steps.filter((step) => step.evidence);
  const [downloaded, setDownloaded] = useState(false);
  const [file, setFile] = useState<ReturnType<typeof parseDraft> | null>(null);
  const [includeExtra, setIncludeExtra] = useState(false);
  const boundScope = () => {
    const now = scopeFor(threadId);
    if (!scope || !now || scope.origin !== now.origin || scope.projectId !== now.projectId || scope.threadId !== threadId) {
      throw new Error("This session changed. Reopen Session before using a draft file.");
    }
    return scope;
  };
  const save = () => {
    setConfirming(false);
    setError("");
    setDownloaded(false);
    try {
      const json = encodeDraft(boundScope(), current.revision, draft);
      saveTextFile("session-plan-draft.json", json, "application/json;charset=utf-8");
      setDownloaded(true);
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : "Couldn’t download the draft. Try again.");
    }
  };
  const open = async (selected: File) => {
    setError("");
    setDownloaded(false);
    setReading(true);
    setIncludeExtra(false);
    try { setFile(parseDraft(await readDraft(selected), boundScope(), current)); }
    catch (cause) { setError(cause instanceof Error ? cause.message : "Couldn’t open the draft file."); }
    finally { setReading(false); }
  };
  const review = file && reconcileDraft(current, file, includeExtra);
  const limit = review && checkLimitProblem(review.plan.steps);
  const stale = file && file.revision < current.revision;
  const cancel = () => setFile(null);
  const replace = () => {
    if (!review || limit || review.plan.steps.length > 100) return;
    try {
      boundScope();
      onChange(review.plan);
    } catch { setError("This session changed. The editor was left unchanged."); }
    cancel();
  };
  return <>
    {privateSteps.length > 0 && <p><strong>Private evidence notes will be saved as plaintext.</strong> Keep this file in a private location.</p>}
    <div className="sp-line">
      <Button small disabled={reading} onClick={() => privateSteps.length ? setConfirming(true) : save()}>Save draft file</Button>
      <Button small disabled={reading} onClick={() => picker.current?.click()}>Open draft file</Button>
      <input hidden ref={picker} type="file" accept=".json" aria-label="Local draft file" onChange={(event) => {
        const selected = event.currentTarget.files?.[0];
        event.currentTarget.value = "";
        if (selected) void open(selected);
      }} />
    </div>
    <p className="sp-note">The JSON file contains plaintext and a session reference. Choose a private location. Drafts aren’t saved automatically.</p>
    {confirming && <Dialog title="Review private draft" className="session-plan" onClose={() => setConfirming(false)} footer={<>
      <Button data-dialog-focus onClick={() => setConfirming(false)}>Cancel</Button>
      <Button tone="primary" onClick={save}>Download plaintext draft</Button>
    </>}>
      <p><strong>This JSON file includes private evidence notes and a session reference in plaintext.</strong> Choose a private location.</p>
      {privateSteps.map((step) => <div key={step.id} className="sp-source"><strong>{step.title || "Untitled step"}</strong><br />{step.evidence}</div>)}
    </Dialog>}
    {reading && <p role="status">Reading draft file…</p>}
    {downloaded && <p role="status">Download requested. The saved plan stays unchanged.</p>}
    {error && <p role="alert">{error}</p>}
    {file && review && <Dialog title="Review draft file" className="session-plan" onClose={cancel} footer={<>
      <Button onClick={cancel} data-dialog-focus>Cancel</Button>
      <Button tone="primary" disabled={!!limit || review.plan.steps.length > 100} onClick={replace}>Replace editor contents</Button>
    </>}>
      {title && <p className="sp-note">{title}</p>}
      {file.plan.steps.some((step) => step.evidence) && <p><strong>This file contains private evidence notes in plaintext.</strong> Review the notes before replacing your edits.</p>}
      {limit && <p role="alert">{limit}</p>}
      {stale && <div role="status">
        <strong>This draft is based on revision {file.revision}. The saved plan is at revision {current.revision}.</strong>
        <p className="sp-note">Saved completed steps stay as-is. Open steps stay open. Steps missing from the draft will be kept.</p>
        <p className="sp-note">Saved prerequisites and acceptance checks stay as-is for existing steps. Evidence notes from older drafts are ignored.</p>
      </div>}
      <DraftComparison current={current} file={file} />
      {review.plan.steps.some((step) => step.evidence === "" && current.plan?.steps.find((item) => item.id === step.id)?.evidence &&
        (stale || file.plan.steps.find((item) => item.id === step.id)?.evidence)) &&
        <p role="status">An earlier evidence note will be cleared because the requirements changed. Review the step before saving.</p>}
      {review.extra.length > 0 && <>
        <p>These steps are only in the draft. They may have been deleted from the saved plan.</p>
        <ul>{review.extra.map((step) => <li key={step.id}>{step.title || "Untitled step"}</li>)}</ul>
        <label><input type="checkbox" checked={includeExtra} onChange={(event) => setIncludeExtra(event.target.checked)} /> Include draft-only steps as open</label>
        {review.plan.steps.length > 100 && <p role="alert">Including these steps exceeds the 100-step limit.</p>}
      </>}
      <p className="sp-note">Replacing the editor discards unsaved edits. The saved plan stays unchanged and no work starts.</p>
    </Dialog>}
  </>;
}

function DraftComparison({ current, file }: { current: SessionPlanState; file: ReturnType<typeof parseDraft> }) {
  const saved = current.plan;
  const draft = file.plan;
  const left = `Current revision ${current.revision}`;
  const right = `Draft · Revision ${file.revision}`;
  if (!saved || saved.title !== draft.title || saved.markdown !== draft.markdown || saved.constraints !== draft.constraints) {
    return <SessionPlanComparison left={saved} leftLabel={left} right={draft} rightLabel={right} />;
  }
  return <>
    <strong>{draft.title || "Untitled draft"}</strong>
    {draft.markdown && <div className="sp-source"><b>Markdown</b><br />{draft.markdown}</div>}
    {draft.constraints && <div className="sp-source"><b>Constraints</b><br />{draft.constraints}</div>}
    <div className="sp-pair">
      {[saved, draft].map((plan, index) => <div key={index}>
        <strong>{index ? right : left}</strong>
        <span className="sp-note">{plan.steps.filter((step) => step.completed).length} of {plan.steps.length} complete</span>
        {plan.steps.map((step) => {
          const Icon = step.completed ? Check : Circle;
          return <div key={step.id} className="sp-step">
            <Icon size={14} aria-label={step.completed ? "Complete" : "Open"} /><span>{step.title || "Untitled step"}{!!step.depends_on?.length && <small className="sp-note">{dependencyLabel(plan.steps, step)}</small>}
              {step.acceptance && <small className="sp-source">Acceptance check · {step.acceptance}</small>}
              {step.evidence && <small className="sp-source">Evidence note · {step.evidence}</small>}
            </span>
          </div>;
        })}
      </div>)}
    </div>
  </>;
}
