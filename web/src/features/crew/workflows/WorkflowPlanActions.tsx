/** Chief plan dock workflow affordances: save the current plan (as a Chief request) and open the project list. */
import { useCallback, useLayoutEffect, useRef, useState } from "react";
import type { SessionPlan } from "../../../generated/SessionPlan";
import { useUi } from "../../../product/state/ui";
import { Button } from "../../../ui/controls";
import { SaveWorkflowDialog, type SaveWorkflowRequest } from "./SaveWorkflowDialog";
import { UseWorkflowDialog } from "./UseWorkflowDialog";
import {
  appendInstruction,
  saveWorkflowInstruction,
  workflowUseInstruction,
  type WorkflowView,
} from "./workflowContract";
import { WorkflowsDialog } from "./WorkflowsDialog";
import "./workflows.css";

type Notice = { kind: "pending" | "saved" | "request"; text: string };

export function WorkflowPlanActions({ threadId, projectId, plan, showingLiveSteps = false }: {
  threadId: string;
  projectId: string;
  plan: SessionPlan;
  showingLiveSteps?: boolean;
}) {
  const [open, setOpen] = useState<"none" | "save" | "list">("none");
  const [useTarget, setUseTarget] = useState<WorkflowView | null>(null);
  const [pendingSave, setPendingSave] = useState<string | null>(null);
  const [notice, setNotice] = useState<Notice | null>(null);
  // Switching between the list and Use replaces the dialog and loses its original opener.
  const listTrigger = useRef<HTMLButtonElement | null>(null);
  const listOpener = useRef<HTMLButtonElement | null>(null);
  const showList = (event: React.MouseEvent<HTMLButtonElement>) => {
    listOpener.current = event.currentTarget;
    setOpen("list");
  };
  useLayoutEffect(() => {
    if (open !== "none" || useTarget || !listOpener.current) return;
    (listOpener.current.isConnected ? listOpener.current : listTrigger.current)?.focus();
    listOpener.current = null;
  }, [open, useTarget]);
  const placeInstruction = (instruction: string) => {
    const state = useUi.getState();
    const existing = state.drafts[threadId] ?? "";
    state.setDraft(threadId, appendInstruction(existing, instruction));
  };
  const requestSave = (request: SaveWorkflowRequest) => {
    placeInstruction(saveWorkflowInstruction(request.name, request.includePrompts, showingLiveSteps));
    setPendingSave(request.name);
    setNotice({ kind: "pending", text: `Save request for “${request.name}” is in the Chief composer. Send it to save ${showingLiveSteps ? "the attached plan" : "this plan"}.` });
    setOpen("none");
  };
  const requestUse = (workflow: WorkflowView, objective: string) => {
    placeInstruction(workflowUseInstruction(workflow, objective));
    setNotice({ kind: "request", text: "Workflow request is in the Chief composer. Review and send it to start the plan." });
    setUseTarget(null);
  };
  const saveConfirmed = useCallback((name: string) => {
    setPendingSave(null);
    setNotice({ kind: "saved", text: `Saved workflow “${name}”.` });
  }, []);
  return (
    <div className="crew-workflow-actions">
      <div className="crew-workflow-links" role="group" aria-label="Reusable workflows">
        <button type="button" className="crew-workflow-link" onClick={() => setOpen("save")}>
          {showingLiveSteps ? "Save attached plan as workflow" : "Save as workflow"}
        </button>
        <button ref={listTrigger} type="button" className="crew-workflow-link" onClick={showList}>Workflows</button>
      </div>
      {notice ? (
        <div className={notice.kind === "saved" ? "crew-workflow-plan-notice is-saved" : "crew-workflow-plan-notice"} role="status">
          <span>{notice.text}</span>
          {notice.kind === "pending" ? (
            <Button small tone="quiet" onClick={showList}>View workflows</Button>
          ) : null}
        </div>
      ) : null}
      {open === "save" ? (
        <SaveWorkflowDialog projectId={projectId} plan={plan} showingLiveSteps={showingLiveSteps} onRequest={requestSave} onClose={() => setOpen("none")} />
      ) : null}
      {open === "list" ? (
        <WorkflowsDialog
          projectId={projectId}
          pendingSaveName={pendingSave}
          onClose={() => setOpen("none")}
          onUse={(workflow) => { setOpen("none"); setUseTarget(workflow); }}
          onSaveConfirmed={saveConfirmed}
        />
      ) : null}
      {useTarget ? (
        <UseWorkflowDialog
          workflow={useTarget}
          onPlace={(objective) => requestUse(useTarget, objective)}
          onClose={() => { setUseTarget(null); setOpen("list"); }}
        />
      ) : null}
    </div>
  );
}
