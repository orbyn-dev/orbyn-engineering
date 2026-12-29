import { CircleCheck, CircleSlash, Clock, FileDiff, SquareTerminal, TriangleAlert, Wrench } from "lucide-react";
import { useState } from "react";
import { api } from "../api";
import type { Approval, JsonValue } from "../../../api/types";
import { clockTime } from "../../../lib/format";
import { sameJson, toFailure } from "../../../lib/useAsync";
import { useConnectionKind } from "../../../product/state/connection";
import { useApprovalQueue } from "./ApprovalQueue";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { ForgeIdentityBanner, isForgeIdentityBlocked, parseApprovalForgeIdentity } from "../../../product/ui/forge-identity/ForgeIdentityBanner";
import { ConfirmDialog } from "../../../ui/Dialog";
import { touchesOf } from "./approvalDetail";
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

function explicitRuleTargetOf(detail: JsonValue): string | null {
  if (typeof detail !== "object" || detail === null || Array.isArray(detail)) return null;
  const raw = detail.target;
  if (typeof raw !== "string") return null;
  const trimmed = raw.trim();
  return trimmed.length > 0 ? trimmed : null;
}

/** An approval as a work row: what it would do, then Stop run, Always allow, Deny and Allow. */
export function ApprovalCard({ approval, minimapKey }: { approval: Approval; minimapKey?: string }) {
  const connection = useConnectionKind();
  const pending = useApprovalQueue();
  const decision = useWorkspace((state) => state.decisions[approval.id]);
  const busy = decision !== undefined;
  const uncertain = decision?.phase === "unknown";
  const [checking, setChecking] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const timestampFormat = useUi((state) => state.timestampFormat);
  const allTouches = touchesOf(approval.detail);
  const explicitRuleTarget = explicitRuleTargetOf(approval.detail);
  const scopeTouches = [
    ...new Set(
      allTouches
        .filter((touch) => touch.label !== "Address" && touch.label !== "Folder" && !(explicitRuleTarget && touch.label === "Target"))
        .flatMap((touch) => touch.values),
    ),
  ];
  const targets = scopeTouches.length > 0 ? scopeTouches : explicitRuleTarget ? [explicitRuleTarget] : [approval.summary];
  const multiTarget = targets.length > 1;
  const savedRuleTarget = multiTarget ? explicitRuleTarget : (explicitRuleTarget ?? targets[0] ?? approval.summary);
  const thread = useWorkspace((state) => state.threads[approval.thread_id]);
  const engine = thread?.engine ?? "this engine";
  const scope = { approval: { ...approval, via: null }, engine, project: thread?.project_id, cwd: thread?.cwd, worktree: thread?.worktree };
  const [confirming, setConfirming] = useState<typeof scope | null>(null);
  const Icon = kindIcon(approval.kind);
  const noun = kindLabel[approval.kind] ?? "tool";
  const itemUnit = approval.kind === "file_change" ? "files" : "targets";
  const foreverText = multiTarget
    ? savedRuleTarget
      ? `Allow these ${targets.length} ${itemUnit} now and save a rule for ${savedRuleTarget} (${engine}, every project)`
      : `Allow these ${targets.length} ${itemUnit} now and save a matching rule for ${engine} in every project`
    : `Allow ${savedRuleTarget} for ${engine} in every project from now on`;
  const confirmTitle = multiTarget ? `Always allow this ${noun}?` : `Always allow ${savedRuleTarget}?`;
  // Set when an inner call of a Code Mode script asked. Display only: no decision below reads it.
  const via = viaOf(approval);
  const queue = useViaQueue(approval, via);

  const forgeIdentity = parseApprovalForgeIdentity(approval.detail);
  const identityBlocked = isForgeIdentityBlocked(forgeIdentity);
  // A refresh may replace the scope without changing the visible command. Never revive that confirmation.
  if (confirming && (busy || connection || identityBlocked || (pending && pending.current !== approval.id)
    || !sameJson(confirming, scope))) {
    setConfirming(null);
  }

  const decide = async (allow: boolean, remember: boolean) => {
    if (connection || busy || approval.state !== "pending" || (allow && identityBlocked)) return;
    setError(null);
    try {
      const result = await useWorkspace.getState().decideRequest(approval, allow, remember);
      if (result === "already") setError("Already decided.");
    } catch (failure) {
      setError(`${toFailure(failure).message} Try again.`);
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
            <button type="button" className="text-action approval-wait" disabled={busy && !uncertain} onClick={pending.next}>
              Next request · {pending.total} pending
            </button>
          ) : uncertain ? null : <span className="approval-wait">Waiting for approval</span>}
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
      {forgeIdentity ? <ForgeIdentityBanner identity={forgeIdentity} compact /> : null}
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
      ) : uncertain ? (
        <div className="approval-line approval-recovery">
          <span role="status">{checking ? "Checking status…" : "Decision not confirmed."}</span>
          <button type="button" disabled={checking || !!connection} onClick={() => {
            setChecking(true);
            void useWorkspace.getState().checkDecision(approval).finally(() => setChecking(false));
          }}>Check status</button>
        </div>
      ) : (
        <div className="approval-line">
          <button
            type="button"
            className="approval-cancel"
            title="Stop the entire run"
            disabled={busy || !!connection}
            onClick={cancelRun}
          >
            Stop run
          </button>
          <div className="approval-always-group">
            <button
              type="button"
              disabled={busy || !!connection || identityBlocked}
              title={foreverText}
              aria-description={foreverText}
              onClick={() => setConfirming(scope)}
            >
              Always allow this {noun}
            </button>
            {via ? <ViaAlways approval={approval} /> : null}
          </div>
          <button type="button" disabled={busy || !!connection} onClick={() => void decide(false, false)}>
            Deny
          </button>
          <button type="button" className="approval-primary" title="Allow once" aria-description="Only for this request" disabled={busy || !!connection || identityBlocked} onClick={() => void decide(true, false)}>
            Allow
          </button>
        </div>
      )}
      {!decided && connection ? (
        <p className="field-error" role="status">Reconnect to decide this request.</p>
      ) : null}
      {confirming && !connection && !decided ? (
        <ConfirmDialog
          title={confirmTitle}
          confirmLabel="Always allow"
          cancelFocus
          onConfirm={() => decide(true, true)}
          onClose={() => setConfirming(null)}
        >
          {multiTarget ? (
            <>
              <p>This request covers {targets.length} {itemUnit}:</p>
              <ul className="approval-confirm-targets">
                {targets.map((value) => (
                  <li key={value}><code>{value}</code></li>
                ))}
              </ul>
              <p>
                {savedRuleTarget ? (
                  <>Saved rule target: <code>{savedRuleTarget}</code>. Applies in every project for {engine}.</>
                ) : (
                  <>Applies in every project for {engine}. The saved rule matches {engine}’s stored target for this {noun}, not each path separately.</>
                )}
              </p>
            </>
          ) : (
            <p>Applies in every project.</p>
          )}
        </ConfirmDialog>
      ) : null}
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
