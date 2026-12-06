import { useEffect, useId, useRef, useState } from "react";
import { canSendPersonKey } from "../../../../api/personKey";
import type { FlowFinding } from "../../../../generated/FlowFinding";
import { toFailure } from "../../../../lib/useAsync";
import { useConnection } from "../../../../product/state/connection";
import { Button } from "../../../../ui/controls";
import { Dialog } from "../../../../ui/Dialog";
import { findingLifecycleBadge, findingStatusWord } from "../../map/model";
import { flowApi } from "./api";
import { FindingDismissalNote } from "./FindingExtras";
import { shortCommit } from "./model";

const DISMISS_REASON_MAX = 200;

/** Client-side check for an optional single-line finding dismissal reason (at most 200 codepoints). */
export function validateDismissReason(reason: string): string | null {
  if (/[\r\n]/.test(reason)) return "Reason must be a single line.";
  if ([...reason.trim()].length > DISMISS_REASON_MAX) return "Keep the reason to 200 characters or fewer.";
  return null;
}

function lifecycleNote(finding: Pick<FlowFinding, "check" | "status" | "blocks">): string | null {
  if (finding.status === "dismissed") return "Resolved";
  if (finding.check === "confirmed") {
    return finding.blocks ? "Blocks · loops back to Build" : "Blocks";
  }
  if (finding.check === "unconfirmed") return "Does not block";
  return null;
}

/** One finding inside `LaneDetail`: severity, path/line, copyable commit SHA, dismissal metadata, and person dismiss dialog. */
export function LaneFindingRow({ finding, onDismissed }: { finding: FlowFinding; onDismissed(): Promise<void> }) {
  const isDismissed = Boolean(finding.dismissed) || finding.status === "dismissed";
  const effectiveStatus = isDismissed ? "dismissed" : finding.status;
  const badge = isDismissed ? { text: "Dismissed", tone: "neutral" as const } : findingLifecycleBadge(finding);
  const note = lifecycleNote({ ...finding, status: effectiveStatus });

  const remote = useConnection((state) => state.remote);
  const desktopReady = canSendPersonKey();
  const isFindingCheck = finding.lane === "finding_check" || finding.check === "finding_check";

  const [copyState, setCopyState] = useState<"idle" | "copied" | "failed">("idle");
  const copyTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  useEffect(() => () => {
    if (copyTimer.current) clearTimeout(copyTimer.current);
  }, []);

  const [open, setOpen] = useState(false);
  const [reason, setReason] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const submitting = useRef(false);
  const inputRef = useRef<HTMLInputElement>(null);
  const inputId = useId();

  const disabledWhy = remote
    ? "Not available from another computer"
    : !desktopReady
      ? "Desktop required"
      : isFindingCheck
        ? "Finding check findings cannot be dismissed."
        : busy
          ? "Dismissing finding…"
          : undefined;

  const copyCommit = async () => {
    if (!finding.commit) return;
    const writeText = navigator.clipboard?.writeText;
    if (typeof writeText !== "function") {
      setCopyState("failed");
      return;
    }
    try {
      await writeText.call(navigator.clipboard, finding.commit);
      setCopyState("copied");
      if (copyTimer.current) clearTimeout(copyTimer.current);
      copyTimer.current = setTimeout(() => setCopyState("idle"), 1500);
    } catch {
      setCopyState("failed");
    }
  };

  const closeDialog = () => {
    if (busy || submitting.current) return;
    setOpen(false);
    setError(null);
    setReason("");
  };

  const submit = async () => {
    if (submitting.current || busy || remote || !desktopReady || isFindingCheck) return;
    const validationError = validateDismissReason(reason);
    if (validationError) {
      setError(validationError);
      inputRef.current?.focus();
      return;
    }
    const trimmed = reason.trim();
    submitting.current = true;
    setBusy(true);
    setError(null);
    try {
      await flowApi.dismissFinding(finding.id, trimmed);
      setOpen(false);
      setReason("");
      setError(null);
      await onDismissed();
    } catch (failure) {
      setError(toFailure(failure).message);
    } finally {
      submitting.current = false;
      setBusy(false);
    }
  };

  return (
    <li className="fv-find">
      <div className="fv-find-top">
        <span className="fv-badge">{finding.severity}</span>
        <b>{finding.claim}</b>
        <span className={badge.tone === "err" ? "fv-st fv-st-err" : "fv-st"}>{badge.text}</span>
      </div>
      <code className="fv-path">
        {finding.path}
        {finding.line > 0 ? `:${finding.line}` : ""}
      </code>
      {finding.commit ? (
        <div className="fv-find-commit">
          <code className="fv-path" title={finding.commit}>{shortCommit(finding.commit)}</code>
          <Button
            small
            tone="quiet"
            aria-label={copyState === "copied" ? `Copied commit ${shortCommit(finding.commit)}` : `Copy commit ${shortCommit(finding.commit)}`}
            onClick={() => void copyCommit()}
          >
            {copyState === "copied" ? "Copied" : "Copy"}
          </Button>
          {copyState === "failed" ? (
            <span className="fv-find-copy-err" role="alert">Couldn’t copy. The clipboard is unavailable.</span>
          ) : null}
        </div>
      ) : null}
      {finding.evidence ? <p className="fv-find-evidence">{finding.evidence}</p> : null}
      <FindingDismissalNote dismissal={finding.dismissed} />
      <small className="fv-muted">
        round {finding.round} · {findingStatusWord(effectiveStatus)}
        {note ? ` · ${note}` : ""}
      </small>
      {!isDismissed ? (
        <div className="fv-find-actions">
          <Button
            small
            tone="secondary"
            disabled={Boolean(disabledWhy)}
            title={disabledWhy}
            onClick={() => {
              setError(null);
              setOpen(true);
            }}
          >
            Mark as not a problem
          </Button>
        </div>
      ) : null}
      {open && !isDismissed ? (
        <Dialog
          title="Mark as not a problem?"
          className="fv-dismiss-dialog"
          busy={busy}
          onClose={closeDialog}
          footer={
            <>
              <Button small disabled={busy} onClick={closeDialog}>
                Cancel
              </Button>
              <Button
                small
                tone="primary"
                busy={busy}
                disabled={busy || remote || !desktopReady || isFindingCheck}
                onClick={() => void submit()}
              >
                Mark as not a problem
              </Button>
            </>
          }
        >
          <p className="fv-muted">
            “Mark as not a problem” is yours to use; it takes the finding off the gate and records that you did.
          </p>
          <div className="fv-dismiss-field">
            <label htmlFor={inputId}>Reason (optional)</label>
            <input
              ref={inputRef}
              data-dialog-focus
              id={inputId}
              type="text"
              value={reason}
              maxLength={DISMISS_REASON_MAX}
              disabled={busy}
              aria-invalid={error ? true : undefined}
              onChange={(event) => {
                setReason(event.target.value);
                if (error) setError(null);
              }}
            />
            <small className="fv-muted">Single line, up to 200 characters.</small>
          </div>
          {error ? (
            <p className="field-error" role="alert">
              {error}
            </p>
          ) : null}
        </Dialog>
      ) : null}
    </li>
  );
}
