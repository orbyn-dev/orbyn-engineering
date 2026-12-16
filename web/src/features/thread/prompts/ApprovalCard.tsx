import { CircleCheck, CircleSlash, Clock, FileDiff, SquareTerminal, TriangleAlert, Wrench } from "lucide-react";
import { useState } from "react";
import { api } from "../api";
import type { Approval, JsonValue } from "../../../api/types";
import { clockTime } from "../../../lib/format";
import { toFailure } from "../../../lib/useAsync";
import { useConnectionKind } from "../../../product/state/connection";
import { useApprovalQueue } from "./ApprovalQueue";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { ConfirmDialog } from "../../../ui/Dialog";
import { Menu } from "../../../ui/Menu";
import { Presence } from "../../../ui/Presence";
import { touchesOf } from "./approvalDetail";
import { approvalFromContent } from "../../../product/timeline/projection";
import { ViaAlways, ViaClosed, ViaContext, ViaDone, ViaFacts, useViaQueue, viaOf } from "../../codemode";
import { ComputerConsentCard } from "../../computer";

const outcome = {
  allowed: { icon: CircleCheck, label: "Approved" },
  denied: { icon: CircleSlash, label: "Declined" },
  expired: { icon: Clock, label: "Expired" },
} as const;

const kindIcon = (kind: Approval["kind"]) =>
  kind === "command" ? SquareTerminal : kind === "file_change" ? FileDiff : Wrench;

const kindLabel: Partial<Record<Approval["kind"], string>> = { command: "command", file_change: "file change" };

function securityWarningOf(detail: JsonValue): string | null {
  if (typeof detail !== "object" || detail === null || Array.isArray(detail)) return null;
  const raw = detail.security_warning;
  if (typeof raw !== "string") return null;
  const trimmed = raw.trim();
  return trimmed.length > 0 ? trimmed : null;
}

/** An approval as a work row: what it would do, then More, Always allow this command, Deny and Allow. */
export function ApprovalCard({ approval, minimapKey }: { approval: Approval; minimapKey?: string }) {
  const connection = useConnectionKind();
  const pending = useApprovalQueue();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [confirming, setConfirming] = useState(false);
  const [more, setMore] = useState<{ x: number; y: number } | null>(null);
  const timestampFormat = useUi((state) => state.timestampFormat);
  const putReceipt = useWorkspace((state) => state.putReceipt);
  const refreshApprovals = useWorkspace((state) => state.refreshApprovals);
  const touches = touchesOf(approval.detail)
    .filter((touch) => touch.label !== "Address" && touch.label !== "Folder")
    .flatMap((touch) => touch.values);
  const targets = touches.length > 0 ? touches : [approval.summary];
  const commandText = targets[0] ?? approval.summary;
  const engine = useWorkspace((state) => state.threads[approval.thread_id]?.engine ?? "this engine");
  const foreverText = `Allow ${commandText} for ${engine} in every project from now on`;
  const Icon = kindIcon(approval.kind);
  // Set when an inner call of a Code Mode script asked. Display only: no decision below reads it.
  const via = viaOf(approval);
  const queue = useViaQueue(approval, via);

  const decide = async (allow: boolean, remember: boolean) => {
    if (connection || busy || approval.state !== "pending") return;
    setBusy(true);
    setError(null);
    try {
      putReceipt(await api.decideApproval(approval.id, allow, remember));
    } catch (failure) {
      const known = toFailure(failure);
      // The first decision won. The server returns that outcome with the refusal.
      if (known.code === "already_decided") {
        const existing = approvalFromContent(
          (known.detail ?? null) as JsonValue,
          approval.thread_id,
          approval.run_id,
          approval.created_at,
        );
        if (existing) putReceipt(existing);
        setError("Already decided.");
        void refreshApprovals();
      } else {
        setError(`${known.message} Try again.`);
      }
    } finally {
      setBusy(false);
    }
  };

  const cancelRun = () => {
    void api.cancelRun(approval.run_id).catch((failure: unknown) => setError(toFailure(failure).message));
  };

  const decided = approval.state === "pending" ? null : outcome[approval.state];
  const reaches = touchesOf(approval.detail).filter((touch) => touch.label === "Address" || touch.label === "Folder");
  const why = approval.summary && !targets.includes(approval.summary) ? approval.summary : null;
  const securityWarning = securityWarningOf(approval.detail);
  if (approval.kind === "computer") {
    const isQueued = Boolean(!decided && pending && pending.current !== approval.id);
    return (
      <ComputerConsentCard
        approval={approval}
        minimapKey={minimapKey}
        queued={isQueued}
        onShowQueued={pending ? () => pending.show(approval.id) : undefined}
      />
    );
  }
  if (!decided && pending && pending.current !== approval.id) {
    return (
      <button type="button" className="approval-queued" data-minimap={minimapKey} onClick={() => pending.show(approval.id)}>
        <Icon size={14} aria-hidden /> Review · {approval.summary}
      </button>
    );
  }
  if (via && approval.state !== "pending") {
    if (approval.state === "expired") return <ViaClosed approval={approval} via={via} />;
    return <ViaDone approval={approval} via={via} />;
  }
  return (
    <article className={via ? "approval cm-apr" : "approval"} data-minimap={minimapKey} data-pending={decided ? undefined : ""} aria-label={approval.summary} tabIndex={decided ? undefined : -1}>
      {decided ? null : (
        <div className="approval-top">
          <p className="ask-label">
            <span className="status-dot" aria-hidden />
            Needs you · {kindLabel[approval.kind] ?? "tool"}
            {via && queue.total > 1 ? ` · ${queue.index + 1} of ${queue.total}` : ""}
          </p>
          {pending ? (
            <button type="button" className="text-action approval-wait" disabled={busy} onClick={pending.next}>
              Next request · {pending.total} pending
            </button>
          ) : <span className="approval-wait">Waiting for approval</span>}
        </div>
      )}
      {via ? (
        <ViaFacts approval={approval} via={via} />
      ) : (
        <div className="approval-targets">
          {targets.map((value, at) => (
            <p key={value} className={at === 0 ? "approval-target" : "approval-target approval-more-target"}>
              {at === 0 ? <Icon size={14} aria-hidden /> : null}
              <code>{value}</code>
            </p>
          ))}
        </div>
      )}
      {/* Only the first of several calls of one run carries the script: the rest are quieter, never without their buttons. */}
      {via && queue.index === 0 ? <ViaContext via={via} /> : null}
      {securityWarning ? (
        <div className="approval-security-warning" role="note">
          <TriangleAlert size={14} aria-hidden />
          <span>{securityWarning}</span>
        </div>
      ) : null}
      {decided || via ? null : (
        <>
          {why ? (
            <p className="approval-kv">
              <span>Why</span>
              <b>{why}</b>
            </p>
          ) : null}
          {reaches.map((touch) => (
            <p key={touch.label} className="approval-kv">
              <span>{touch.label === "Address" ? "Reaches" : "Runs in"}</span>
              <b className="mono">{touch.values.join(", ")}</b>
            </p>
          ))}
        </>
      )}
      {decided ? (
        <p className="approval-line">
          <decided.icon size={12} aria-hidden />
          {decided.label}
          {approval.decided_at && clockTime(approval.decided_at, timestampFormat) ? <span className="approval-time"> · {clockTime(approval.decided_at, timestampFormat)}</span> : null}
        </p>
      ) : (
        <div className="approval-line">
          <button
            type="button"
            aria-haspopup="menu"
            disabled={busy || !!connection}
            onClick={(event) => {
              const rect = event.currentTarget.getBoundingClientRect();
              setMore({ x: rect.left, y: rect.bottom + 4 });
            }}
          >
            More
          </button>
          <button
            type="button"
            className="approval-always"
            disabled={busy || !!connection}
            title={foreverText}
            aria-description={foreverText}
            onClick={() => setConfirming(true)}
          >
            Always allow this command
          </button>
          <button type="button" disabled={busy || !!connection} onClick={() => void decide(false, false)}>
            Deny
          </button>
          <button type="button" className="approval-primary" title="Allow once" aria-description="Only for this request" disabled={busy || !!connection} onClick={() => void decide(true, false)}>
            Allow
          </button>
        </div>
      )}
      {!decided && !via ? <p className="approval-scope">Allow applies only to this request.</p> : null}
      {via ? <ViaAlways approval={approval} /> : null}
      {!decided && connection ? (
        <p className="field-error" role="status">Reconnect to decide this request.</p>
      ) : null}
      {confirming && !connection && !decided ? (
        <ConfirmDialog
          title={`Always allow ${commandText}?`}
          confirmLabel="Always allow"
          cancelFocus
          onConfirm={() => decide(true, true)}
          onClose={() => setConfirming(false)}
        >
          <p>Applies in every project.</p>
        </ConfirmDialog>
      ) : null}
      <Presence>{more && !connection && !decided ? (
        <Menu
          {...more}
          label="More approval options"
          onClose={() => setMore(null)}
          items={[
            { label: "Cancel", onSelect: cancelRun },
          ]}
        />
      ) : null}</Presence>
      {error ? (
        <p className="field-error" role="alert">
          {error}
        </p>
      ) : null}
    </article>
  );
}

/** Pending list wins, then this client's receipt, then the logged snapshot. */
export function useResolvedApproval(logged: Approval): Approval {
  const receipt = useWorkspace((state) => state.receipts[logged.id]);
  const live = useWorkspace((state) => state.approvals.data?.find((a) => a.id === logged.id));
  return live ?? receipt ?? logged;
}
