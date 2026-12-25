import { useEffect, useRef, useState, type ReactNode } from "react";
import { useConnection, useConnectionKind } from "../../../product/state/connection";
import { Button } from "../../../ui/controls";
import { Dialog } from "../../../ui/Dialog";
import { REASON_MAX } from "./api";
import { rerunBusy, runWrite, useWrites, type Op, type WriteKind } from "./store";
import "./writes.css";

/** `dismiss` is the cancel route under the words a task that could not start uses. */
export type Ask = WriteKind | "dismiss";

const COPY: Record<Ask, { title: string; body: string; confirm: string; tone: "danger" | "primary" }> = {
  cancel: { title: "Cancel this task?", body: "Its worker is stopped and the task ends as cancelled.", confirm: "Cancel task", tone: "danger" },
  dismiss: { title: "Dismiss this task?", body: "It never started. It ends as cancelled and leaves Needs you.", confirm: "Dismiss task", tone: "primary" },
  retry: { title: "Retry on another engine?", body: "This task is cancelled and its lead is asked to start it again on an engine that can run workers.", confirm: "Retry", tone: "primary" },
  reassign: { title: "Start this task on another engine?", body: "This task is cancelled and its lead is asked to start it again on the engine you chose.", confirm: "Reassign", tone: "primary" },
  rerun: { title: "Re-run this task’s checks?", body: "This runs the checks again on this computer and can take up to 30 minutes.", confirm: "Re-run checks", tone: "primary" },
  prove: {
    title: "Run the checks on the pull request’s latest commit?",
    body: "This gets the pull request’s current commit into a separate folder on this computer and runs the checks there. It can take up to 30 minutes. Your own files are not touched.",
    confirm: "Run the checks",
    tone: "primary",
  },
};

const ACTIVE_REASSIGN = {
  title: "Stop and reassign this task?",
  body: "Stops the active run without losing task history, and asks its lead to start it again on the chosen engine.",
  confirm: "Reassign",
  tone: "primary" as const,
};

/** Why an action is off, or null when it can be chosen. */
export interface Can {
  enabled: boolean;
  why: string | null;
}

/**
 * Cancel and Re-run checks for one task, shared by the Taskboard card and the Flow zoom. `allowCancel` and `allowRerun` come from the
 * card's advisory flags (the service decides, and refuses what it must). Choosing an action opens a confirm; nothing is sent before
 * its confirm button is pressed, and no path but that click sends anything.
 */
export function useTaskWrite({ id, name, proofHead, allowCancel, allowRerun, allowProve = false, allowReassign = false, onDone }: { id: string; name: string; proofHead?: string | null; allowCancel: boolean; allowRerun: boolean; allowProve?: boolean; allowReassign?: boolean; onDone?(): void }) {
  const op = useWrites((state) => state.ops[id]);
  const anyRerun = useWrites((state) => rerunBusy(state.ops));
  const remote = useConnection((state) => state.remote);
  const disconnected = useConnectionKind() !== null;
  const [asking, setAsking] = useState<{ id: string; proofHead?: string | null; kind: WriteKind; engine: string; active?: boolean } | null>(null);

  const can = (kind: WriteKind): Can => {
    if (remote) return { enabled: false, why: "Not available from another computer" };
    if (disconnected) return { enabled: false, why: "Reconnect to continue" };
    if (op?.phase === "busy") return { enabled: false, why: "Waiting for the answer" };
    if ((kind === "rerun" || kind === "prove") && anyRerun) return { enabled: false, why: kind === "prove" ? "Another check run is running" : "Another re-run is running" };
    const allowed = kind === "cancel" ? allowCancel : kind === "prove" ? allowProve : kind === "reassign" ? allowReassign : allowRerun;
    return allowed ? { enabled: true, why: null } : { enabled: false, why: null };
  };

  // A confirmation belongs to the task and full commit shown when it opened.
  const valid = asking && asking.id === id && asking.proofHead === proofHead && can(asking.kind).enabled;
  useEffect(() => {
    if (asking && !valid) setAsking(null);
  }, [asking, valid]);
  const dialog = valid && asking ? (
    <ConfirmWrite
      kind={asking.kind}
      active={asking.active}
      name={asking.engine ? `${name} · on ${asking.engine}` : name}
      onClose={() => setAsking(null)}
      onConfirm={(reason) => {
        setAsking(null);
        void runWrite(asking.kind, asking.id, reason, onDone, asking.engine);
      }}
    />
  ) : null;
  return {
    op, can, dialog,
    ask: (kind: WriteKind) => setAsking({ id, proofHead, kind, engine: "" }),
    reassign: (engine: string, active = false) => setAsking({ id, proofHead, kind: "reassign", engine, active }),
  };
}

export function ConfirmWrite({ kind, name, active = false, onClose, onConfirm }: { kind: Ask; name: string; active?: boolean; onClose(): void; onConfirm(reason: string): void }) {
  const copy = kind === "reassign" && active ? ACTIVE_REASSIGN : COPY[kind];
  const [reason, setReason] = useState("");
  // A second press while the first is being handled sends nothing.
  const sent = useRef(false);
  return (
    <Dialog
      title={copy.title}
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose} data-dialog-focus>
            Not now
          </Button>
          <Button
            tone={copy.tone}
            onClick={() => {
              if (sent.current) return;
              sent.current = true;
              onConfirm(reason);
            }}
          >
            {copy.confirm}
          </Button>
        </>
      }
    >
      {name ? <p className="tw-name">{name}</p> : null}
      <p>{copy.body}</p>
      {kind === "retry" || kind === "reassign" || kind === "prove" ? null : (
        <label className="tw-reason">
          Reason (optional)
          <textarea value={reason} maxLength={REASON_MAX} rows={2} onChange={(event) => setReason(event.target.value)} />
        </label>
      )}
    </Dialog>
  );
}

/** The one line a task's last write leaves: busy, answered with counts, or refused with the service's own words. Plain text. */
export function WriteStatus({ id, op, children }: { id: string; op: Op | undefined; children?: ReactNode }) {
  const dismiss = useWrites((state) => state.dismiss);
  if (!op) return null;
  if (op.phase === "busy") {
    return (
      <p className="tw-status" role="status">
        {op.kind === "cancel" ? "Cancelling…" : op.kind === "retry" ? "Retrying…" : op.kind === "reassign" ? (op.engine ? `Reassigning to ${op.engine}…` : "Reassigning…") : op.kind === "prove" ? "Running the checks on the pull request’s latest commit. This can take up to 30 minutes." : "Re-running the checks. This can take up to 30 minutes."}
        {children}
      </p>
    );
  }
  const close = (
    <button type="button" className="tw-dismiss" onClick={() => dismiss(id)}>
      Dismiss
    </button>
  );
  if (op.phase === "failed") {
    return (
      <div className="tw-status tw-bad" role="alert">
        <span>{op.message}</span>
        {close}
      </div>
    );
  }
  if (op.kind === "cancel") {
    return (
      <p className="tw-status" role="status">
        {op.answer.already ? "Already cancelled." : "Cancelled."} {close}
      </p>
    );
  }
  if (op.kind === "retry" || op.kind === "reassign") {
    return (
      <p className="tw-status" role="status">
        {op.answer.lead_told ? "Cancelled. Its lead is asked to start it again." : "Cancelled. Its lead could not be asked: start it again yourself."} {close}
      </p>
    );
  }
  if (op.kind === "prove") {
    const a = op.answer;
    const head = a.head.slice(0, 7);
    return (
      <div className="tw-status" role="status">
        <span>
          {a.gate === "pass" ? `Passed on ${head}` : a.gate === "fail" ? `Did not pass on ${head}` : `No check could be run on ${head}`} · {a.ran} of {a.total} ran · {a.passed} passed
          {a.refused > 0 ? ` · ${a.refused} refused` : ""}
          {a.skipped > 0 ? ` · ${a.skipped} skipped` : ""}
        </span>
        {a.refused_checks && a.refused_checks.length > 0 ? <span>Refused: {a.refused_checks.join(", ")}</span> : null}
        {close}
      </div>
    );
  }
  const a = op.answer;
  return (
    <div className="tw-status" role="status">
      <span>
        Checks: {a.ran} of {a.total} ran · {a.passed} passed{a.refused > 0 ? ` · ${a.refused} refused` : ""}{a.skipped > 0 ? ` · ${a.skipped} skipped` : ""} · {a.gate === "pass" ? "verdict pass" : a.gate === "fail" ? "verdict fail" : "no verdict"}
      </span>
      {a.refused_checks && a.refused_checks.length > 0 ? <span>Refused: {a.refused_checks.join(", ")}</span> : null}
      {close}
    </div>
  );
}
