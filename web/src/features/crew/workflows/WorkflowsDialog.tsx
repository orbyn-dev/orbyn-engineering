/** Project-level saved workflows: list, expandable safe steps, delete with confirm, and use-workflow handoff. */
import { ChevronDown, ChevronRight } from "lucide-react";
import { useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { ApiFailure } from "../../../api/client";
import { useAsync } from "../../../lib/useAsync";
import { Button } from "../../../ui/controls";
import { ConfirmDialog, Dialog } from "../../../ui/Dialog";
import { tabbables } from "../../../ui/focusReturn";
import { deleteWorkflow, readWorkflows } from "./workflowApi";
import {
  listFailureCopy,
  workflowCountsLine,
  workflowUpdatedLabel,
  type WorkflowView,
} from "./workflowContract";
import { WorkflowSteps } from "./WorkflowSteps";

export function WorkflowsDialog({ projectId, pendingSaveName, onClose, onUse, onSaveConfirmed }: {
  projectId: string;
  /** A save request placed in the Chief composer; confirmed only when a fresh list contains the name. */
  pendingSaveName?: string | null;
  onClose(): void;
  onUse(workflow: WorkflowView): void;
  onSaveConfirmed?(name: string): void;
}) {
  const read = useAsync("crew-workflows:" + projectId, (signal) => readWorkflows(projectId, signal));
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [deleting, setDeleting] = useState<WorkflowView | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const [confirmedSave, setConfirmedSave] = useState<string | null>(null);
  const confirmedRef = useRef<string | null>(null);
  const pendingDeleteIndexRef = useRef<number | null>(null);
  const dialogId = useId();
  const listId = useId();
  const workflows = useMemo(() => (read.status === "ready" ? read.data.workflows : []), [read.status, read.data]);
  const { reloadNow } = read;
  useEffect(() => {
    if (!pendingSaveName || read.status !== "ready" || confirmedRef.current === pendingSaveName) return;
    const wanted = pendingSaveName.trim().toLocaleLowerCase();
    const match = workflows.find((workflow) => workflow.name.trim().toLocaleLowerCase() === wanted);
    if (!match) return;
    confirmedRef.current = pendingSaveName;
    setConfirmedSave(match.name);
    onSaveConfirmed?.(match.name);
  }, [pendingSaveName, read.status, workflows, onSaveConfirmed]);
  const waitingForSave = Boolean(pendingSaveName && !confirmedSave && read.status === "ready"
    && !workflows.some((workflow) => workflow.name.trim().toLocaleLowerCase() === pendingSaveName!.trim().toLocaleLowerCase()));
  const toggle = (id: string) => {
    setExpanded((current) => {
      const next = new Set(current);
      if (next.has(id)) next.delete(id); else next.add(id);
      return next;
    });
  };
  const handleDelete = async (workflow: WorkflowView) => {
    const deletedIndex = workflows.findIndex((item) => item.id === workflow.id);
    try {
      await deleteWorkflow(projectId, workflow.id);
      setNotice(`Deleted workflow “${workflow.name}”.`);
      setExpanded((current) => { const next = new Set(current); next.delete(workflow.id); return next; });
      pendingDeleteIndexRef.current = deletedIndex >= 0 ? deletedIndex : 0;
      await reloadNow();
    } catch (failure) {
      if (failure instanceof ApiFailure && failure.status === 404) {
        pendingDeleteIndexRef.current = deletedIndex >= 0 ? deletedIndex : 0;
        await reloadNow();
      }
      throw failure;
    }
  };
  useLayoutEffect(() => {
    if (deleting !== null || pendingDeleteIndexRef.current === null) return;
    const index = pendingDeleteIndexRef.current;
    pendingDeleteIndexRef.current = null;
    const dialog = document.getElementById(dialogId);
    if (!dialog) return;
    const active = document.activeElement;
    if (active && active !== document.body && active !== document.documentElement && active !== dialog && dialog.contains(active)) return;
    const toggles = dialog.querySelectorAll<HTMLButtonElement>(".crew-workflow-row-toggle");
    const target = toggles.length > 0
      ? toggles[Math.min(index, toggles.length - 1)]
      : tabbables(dialog)[0];
    target?.focus();
  }, [deleting, workflows, dialogId]);
  const renderBody = () => {
    if (read.status === "loading") {
      return <p className="crew-workflow-state" role="status">Loading workflows…</p>;
    }
    if (read.status === "error") {
      const copy = listFailureCopy(read.error);
      const retryable = copy.kind === "error";
      return (
        <div className="crew-workflow-state" role={copy.kind === "error" ? "alert" : undefined}>
          <h3>{copy.title}</h3>
          <p>{copy.body}</p>
          {retryable ? <Button small onClick={() => void reloadNow()}>Try again</Button> : null}
        </div>
      );
    }
    if (workflows.length === 0) {
      return (
        <div className="crew-workflow-empty">
          <h3>No saved workflows yet</h3>
          <p>Save a plan as a workflow from a Chief to-do list to reuse it in this project.</p>
        </div>
      );
    }
    return (
      <ul className="crew-workflow-list" aria-label="Saved workflows">
        {workflows.map((workflow) => {
          const open = expanded.has(workflow.id);
          const updated = workflowUpdatedLabel(workflow.updated_at);
          const stepsId = listId + "-" + workflow.id;
          return (
            <li key={workflow.id} className="crew-workflow-row">
              <button
                type="button"
                className="crew-workflow-row-toggle"
                aria-expanded={open}
                aria-controls={stepsId}
                onClick={() => toggle(workflow.id)}
              >
                <span className="crew-workflow-row-main">
                  <span className="crew-workflow-name">{workflow.name}</span>
                  <span className="crew-workflow-counts">{workflowCountsLine(workflow)}</span>
                </span>
                <span className="crew-workflow-chev" aria-hidden="true">{open ? <ChevronDown size={14} /> : <ChevronRight size={14} />}</span>
              </button>
              <div className="crew-workflow-row-meta">
                {updated ? <span>{updated}</span> : null}
                {workflow.has_prompts ? <span className="crew-workflow-badge">Prompts included</span> : null}
              </div>
              <div className="crew-workflow-row-actions">
                <Button small onClick={() => onUse(workflow)} aria-label={`Use workflow “${workflow.name}”`}>Use workflow</Button>
                <Button small tone="quiet" onClick={() => setDeleting(workflow)} aria-label={`Delete workflow “${workflow.name}”`}>Delete</Button>
              </div>
              {open ? <div id={stepsId} className="crew-workflow-row-steps"><WorkflowSteps steps={workflow.steps} /></div> : null}
            </li>
          );
        })}
      </ul>
    );
  };
  return (
    <>
      <Dialog id={dialogId} title="Workflows" onClose={onClose} className="crew-workflow-dialog">
        <p className="crew-workflow-dialog-sub">Reusable plans saved in this project.</p>
        {confirmedSave ? <p className="crew-workflow-notice" role="status">Saved workflow “{confirmedSave}”.</p> : null}
        {notice ? <p className="crew-workflow-notice" role="status">{notice}</p> : null}
        {waitingForSave && pendingSaveName ? (
          <div className="crew-workflow-waiting" role="status">
            <p>Save request for “{pendingSaveName}” is waiting for Chief. Send it in the Chief conversation, then refresh.</p>
            <Button small onClick={() => void reloadNow()}>Refresh</Button>
          </div>
        ) : null}
        {renderBody()}
      </Dialog>
      {deleting ? (
        <ConfirmDialog
          title={`Delete workflow “${deleting.name}”?`}
          confirmLabel="Delete workflow"
          tone="danger"
          cancelFocus
          className="crew-workflow-dialog crew-workflow-delete-dialog"
          onClose={() => setDeleting(null)}
          onConfirm={() => handleDelete(deleting)}
        >
          <p>This removes it for everyone in this project. Existing goals keep their plan.</p>
        </ConfirmDialog>
      ) : null}
    </>
  );
}
