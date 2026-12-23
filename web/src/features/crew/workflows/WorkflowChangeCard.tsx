import { useEffect, useState } from "react";
import { ApiFailure } from "../../../api/client";
import {
  applyWorkflowChange,
  rejectWorkflowChange,
  undoWorkflowChange,
  workflowChangeErrorCopy,
  type AppliedChangeReceipt,
  type ChangeProposalState,
  type UndoneChangeReceipt,
  type WorkflowChangeFieldDiff,
  type WorkflowChangeProposal,
} from "./workflowChangesApi";
import "./workflows.css";

export interface WorkflowChangeCardProps {
  proposal: WorkflowChangeProposal;
  onApplied?: (receipt: AppliedChangeReceipt) => void;
  onRejected?: (proposal: WorkflowChangeProposal) => void;
  onUndone?: (receipt: UndoneChangeReceipt) => void;
  nowMs?: number;
}

const FIELD_LABELS: Record<string, string> = {
  max_concurrent_workers: "Max concurrent workers",
  max_active_computers: "Max active computers",
  max_cost_micros: "Max cost cap",
  permitted_models: "Permitted models",
  scope_summary: "Scope summary",
};

function formatFieldLabel(field: string): string {
  return FIELD_LABELS[field] ?? field.replace(/_/g, " ");
}

function formatFieldValue(field: string, value: string): string {
  if (field === "max_cost_micros" && /^\d+$/.test(value)) {
    const dollars = Number(value) / 1_000_000;
    return `$${Number.isInteger(dollars) ? dollars.toString() : dollars.toFixed(2)}`;
  }
  return value;
}

function formatExpiry(expiresAtUtcMs: number, timezone: string): string {
  const date = new Date(expiresAtUtcMs);
  if (Number.isNaN(date.getTime())) return `${expiresAtUtcMs} (${timezone})`;
  const utc = `${date.toISOString().replace("T", " ").slice(0, 16)} UTC`;
  return timezone.trim().toUpperCase() === "UTC" ? utc : `${utc} (${timezone})`;
}

function statusLabel(state: ChangeProposalState, expired: boolean): string {
  if (state.status === "pending" && expired) return "Expired";
  switch (state.status) {
    case "pending":
      return "Pending";
    case "applied":
      return "Applied";
    case "rejected":
      return "Rejected";
    case "undone":
      return "Undone";
    case "expired":
      return "Expired";
  }
}

function activeRevision(proposal: WorkflowChangeProposal, state: ChangeProposalState): number {
  if (state.status === "applied") return state.applied_revision;
  if (state.status === "undone") return state.undo_revision;
  return proposal.base_revision;
}

export function WorkflowChangeCard({
  proposal,
  onApplied,
  onRejected,
  onUndone,
  nowMs,
}: WorkflowChangeCardProps) {
  const [state, setState] = useState<ChangeProposalState>(proposal.state);
  const [busy, setBusy] = useState<"apply" | "reject" | "undo" | null>(null);
  const [errorMessage, setErrorMessage] = useState<string | null>(null);

  const proposalStatus = proposal.state.status;
  const appliedRev = proposal.state.status === "applied" ? proposal.state.applied_revision : null;
  const appliedToken = proposal.state.status === "applied" ? proposal.state.undo_token : null;
  const undoneRev = proposal.state.status === "undone" ? proposal.state.undo_revision : null;

  useEffect(() => {
    if (proposalStatus === "applied" && appliedRev !== null && appliedToken !== null) {
      setState({ status: "applied", applied_revision: appliedRev, undo_token: appliedToken });
    } else if (proposalStatus === "undone" && undoneRev !== null) {
      setState({ status: "undone", undo_revision: undoneRev });
    } else if (proposalStatus === "rejected" || proposalStatus === "expired" || proposalStatus === "pending") {
      setState({ status: proposalStatus });
    }
    setErrorMessage(null);
  }, [proposal.proposal_id, proposalStatus, appliedRev, appliedToken, undoneRev]);

  const expired =
    state.status === "expired" ||
    (state.status === "pending" && (nowMs ?? Date.now()) >= proposal.expires_at_utc_ms);
  const revision = activeRevision(proposal, state);
  const label = statusLabel(state, expired);

  const handleApply = async () => {
    setBusy("apply");
    setErrorMessage(null);
    try {
      const receipt = await applyWorkflowChange(
        proposal.project_id,
        proposal.proposal_id,
        proposal.base_revision,
      );
      setState({
        status: "applied",
        applied_revision: receipt.applied_revision,
        undo_token: receipt.undo_token,
      });
      onApplied?.(receipt);
    } catch (error) {
      if (error instanceof ApiFailure && error.code === "proposal_expired") {
        setState({ status: "expired" });
      }
      setErrorMessage(workflowChangeErrorCopy(error));
    } finally {
      setBusy(null);
    }
  };

  const handleReject = async () => {
    setBusy("reject");
    setErrorMessage(null);
    try {
      const updated = await rejectWorkflowChange(proposal.project_id, proposal.proposal_id);
      setState(updated.state);
      onRejected?.(updated);
    } catch (error) {
      if (error instanceof ApiFailure && error.code === "proposal_expired") {
        setState({ status: "expired" });
      }
      setErrorMessage(workflowChangeErrorCopy(error));
    } finally {
      setBusy(null);
    }
  };

  const handleUndo = async () => {
    if (state.status !== "applied") return;
    setBusy("undo");
    setErrorMessage(null);
    try {
      const receipt = await undoWorkflowChange(
        proposal.project_id,
        proposal.proposal_id,
        state.applied_revision,
        state.undo_token,
      );
      setState({ status: "undone", undo_revision: receipt.undo_revision });
      onUndone?.(receipt);
    } catch (error) {
      setErrorMessage(workflowChangeErrorCopy(error));
    } finally {
      setBusy(null);
    }
  };

  return (
    <section
      className="crew-wf-change-card"
      aria-label="Workflow change proposal"
      data-proposal-id={proposal.proposal_id}
      data-status={expired ? "expired" : state.status}
    >
      <header className="crew-wf-change-head">
        <div className="crew-wf-change-title-row">
          <strong className="crew-wf-change-title">Workflow change preview</strong>
          <span className="crew-wf-change-badge" data-testid="workflow-change-revision">
            Rev r{revision}
          </span>
          <span
            className={`crew-wf-change-status is-${expired ? "expired" : state.status}`}
            data-testid="workflow-change-status"
          >
            {label}
          </span>
        </div>
        <p className="crew-wf-change-meta">
          Expires {formatExpiry(proposal.expires_at_utc_ms, proposal.timezone)}
          {proposal.affected_runs.length > 0
            ? ` · ${proposal.affected_runs.length} affected run${proposal.affected_runs.length === 1 ? "" : "s"}`
            : ""}
        </p>
      </header>

      {proposal.reason && <p className="crew-wf-change-reason">{proposal.reason}</p>}

      <div className="crew-wf-change-diff" role="list" aria-label="Proposed changes">
        {proposal.diff.map((row: WorkflowChangeFieldDiff) => (
          <div className="crew-wf-change-diff-row" role="listitem" key={row.field}>
            <span className="crew-wf-change-field">{formatFieldLabel(row.field)}</span>
            <span className="crew-wf-change-values">
              <span className="sr-only">from </span>
              <span className="crew-wf-change-before">
                {formatFieldValue(row.field, row.current_value)}
              </span>
              <span className="crew-wf-change-arrow" aria-hidden="true">
                →
              </span>
              <span className="sr-only"> to </span>
              <span className="crew-wf-change-after">
                {formatFieldValue(row.field, row.proposed_value)}
              </span>
            </span>
          </div>
        ))}
      </div>

      {errorMessage && (
        <p className="crew-wf-change-error" role="alert">
          {errorMessage}
        </p>
      )}

      <footer className="crew-wf-change-actions">
        {state.status === "pending" && !expired && (
          <>
            <button
              type="button"
              className="btn btn-primary"
              disabled={busy !== null}
              onClick={handleApply}
            >
              {busy === "apply" ? "Applying…" : "Confirm change"}
            </button>
            <button
              type="button"
              className="btn"
              disabled={busy !== null}
              onClick={handleReject}
            >
              {busy === "reject" ? "Rejecting…" : "Reject"}
            </button>
          </>
        )}
        {state.status === "applied" && (
          <button
            type="button"
            className="btn"
            disabled={busy !== null}
            onClick={handleUndo}
          >
            {busy === "undo" ? "Undoing…" : "Undo"}
          </button>
        )}
        {state.status === "rejected" && (
          <span className="crew-wf-change-terminal">Change rejected. Live settings were not modified.</span>
        )}
        {state.status === "undone" && (
          <span className="crew-wf-change-terminal">Change undone at revision r{state.undo_revision}.</span>
        )}
        {expired && (
          <span className="crew-wf-change-terminal">Proposal expired. Request a new preview to apply.</span>
        )}
      </footer>
    </section>
  );
}
