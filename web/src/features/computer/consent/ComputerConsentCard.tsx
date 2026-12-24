import { AlertTriangle, CircleCheck, CircleSlash, Clock, Monitor } from "lucide-react";
import { useEffect, useState } from "react";
import { api } from "../../../api/client";
import { canSendPersonKey } from "../../../api/personKey";
import type { AppConsentDecision, AppConsentGrant, Approval, JsonValue } from "../../../api/types";
import { clockTime } from "../../../lib/format";
import { toFailure } from "../../../lib/useAsync";
import { useConnectionKind } from "../../../product/state/connection";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { approvalFromContent } from "../../../product/timeline/projection";
import "./consent.css";

export interface ComputerConsentCardProps {
  approval: Approval;
  minimapKey?: string;
  /** Optional queued button/collapse wrapper supplied by ApprovalCard when another approval is focused. */
  queued?: boolean;
  onShowQueued?: () => void;
}

interface ParsedConsentDetail {
  appId: string | null;
  bundleOrAumid: string | null;
  displayName: string | null;
  iconDataUrl: string | null;
  action: string | null;
  target: string | null;
  riskTier: string | null;
  riskReason: string | null;
}

const OUTCOMES = {
  allowed: { icon: CircleCheck, label: "Approved" },
  denied: { icon: CircleSlash, label: "Declined" },
  expired: { icon: Clock, label: "Expired" },
} as const;

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

function readString(value: unknown): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return trimmed.length > 0 ? trimmed : null;
}

function safeImageDataUrl(value: string | null | undefined): string | null {
  if (typeof value !== "string") return null;
  const trimmed = value.trim();
  return trimmed.startsWith("data:image/") ? trimmed : null;
}

function parseConsentDetail(detail: JsonValue): ParsedConsentDetail {
  if (!isRecord(detail)) {
    return {
      appId: null,
      bundleOrAumid: null,
      displayName: null,
      iconDataUrl: null,
      action: null,
      target: null,
      riskTier: null,
      riskReason: null,
    };
  }
  const nestedArgs = isRecord(detail.args) ? detail.args : null;
  const targetAppObj = isRecord(detail.target_app)
    ? detail.target_app
    : isRecord(nestedArgs?.target_app)
      ? nestedArgs.target_app
      : null;
  const targetAppStr = readString(detail.target_app) ?? readString(nestedArgs?.target_app);
  return {
    appId:
      readString(detail.app_id) ??
      readString(nestedArgs?.app_id) ??
      readString(targetAppObj?.app_id) ??
      targetAppStr,
    bundleOrAumid:
      readString(detail.bundle_or_aumid) ?? readString(targetAppObj?.bundle_or_aumid),
    displayName: readString(detail.display_name) ?? readString(targetAppObj?.display_name),
    iconDataUrl: readString(detail.icon_data_url) ?? readString(targetAppObj?.icon_data_url),
    action: readString(detail.action),
    target: readString(detail.target) ?? readString(nestedArgs?.target) ?? targetAppStr,
    riskTier: readString(detail.risk_tier)?.toLowerCase() ?? null,
    riskReason: readString(detail.risk_reason),
  };
}

/**
 * Per-app Computer Use approval card rendered inside thread timelines or standalone.
 * Displays the target application's identity, redacted action preview, and explicit consent choices.
 */
export function ComputerConsentCard({
  approval,
  minimapKey,
  queued = false,
  onShowQueued,
}: ComputerConsentCardProps) {
  const connection = useConnectionKind();
  const timestampFormat = useUi((state) => state.timestampFormat);
  const receipt = useWorkspace((state) => state.receipts[approval.id]);
  const putReceipt = useWorkspace((state) => state.putReceipt);
  const refreshApprovals = useWorkspace((state) => state.refreshApprovals);

  const resolved = approval.state === "pending" && receipt ? receipt : approval;
  const parsed = parseConsentDetail(resolved.detail);
  const needsGrantFallback =
    parsed.appId !== null && (!parsed.iconDataUrl || !parsed.displayName || !parsed.bundleOrAumid);

  const [fallbackGrant, setFallbackGrant] = useState<AppConsentGrant | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!needsGrantFallback || !parsed.appId) {
      setFallbackGrant(null);
      return;
    }
    const controller = new AbortController();
    void api
      .listComputerGrants(controller.signal)
      .then((grants) => {
        if (controller.signal.aborted) return;
        const match = grants.find((grant) => grant.app_id === parsed.appId) ?? null;
        setFallbackGrant(match);
      })
      .catch(() => {
        if (!controller.signal.aborted) setFallbackGrant(null);
      });
    return () => {
      controller.abort();
    };
  }, [needsGrantFallback, parsed.appId]);

  const appId = parsed.appId;
  const displayName = parsed.displayName ?? fallbackGrant?.display_name ?? appId ?? "Desktop app";
  const bundleOrAumid = parsed.bundleOrAumid ?? fallbackGrant?.bundle_or_aumid ?? appId;
  const safeIconSrc =
    safeImageDataUrl(parsed.iconDataUrl) ?? safeImageDataUrl(fallbackGrant?.icon_data_url);
  const previewText =
    [parsed.action, parsed.target].filter(Boolean).join(" · ") || resolved.summary;
  const isRisky = parsed.riskTier === "risky" || parsed.riskTier === "forbidden";
  const riskNote =
    parsed.riskReason ?? (isRisky ? "High-impact action — confirm before continuing." : null);

  const decided = resolved.state === "pending" ? null : OUTCOMES[resolved.state];
  const personAllowed = canSendPersonKey();
  const canDecide = !connection && personAllowed;

  if (!decided && queued) {
    return (
      <button
        type="button"
        className="approval-queued cc-queued"
        data-minimap={minimapKey}
        onClick={onShowQueued}
      >
        <Monitor size={14} aria-hidden /> Queued · {resolved.summary}
      </button>
    );
  }

  const handleDecision = async (
    allow: boolean,
    grantDecision?: Extract<AppConsentDecision, "allow_once" | "always_allow">,
  ) => {
    if (!canDecide || busy || resolved.state !== "pending") return;
    setBusy(true);
    setError(null);
    let grantSaved = false;
    let priorGrant: AppConsentGrant | null | undefined = fallbackGrant ?? undefined;
    try {
      if (allow && grantDecision && appId) {
        try {
          const grants = await api.listComputerGrants();
          priorGrant = grants.find((grant) => grant.app_id === appId) ?? null;
        } catch {
          priorGrant = fallbackGrant ?? undefined;
        }
        await api.upsertComputerGrant({
          app_id: appId,
          bundle_or_aumid: bundleOrAumid ?? appId,
          display_name: displayName,
          ...(safeIconSrc ? { icon_data_url: safeIconSrc } : {}),
          decision: grantDecision,
        });
        grantSaved = true;
      }
      // Per-app consent lives in computer app grants; never write a global `=pointer` policy rule.
      const decidedApproval = await api.decideApproval(resolved.id, allow, false);
      putReceipt(decidedApproval);
    } catch (failure) {
      const known = toFailure(failure);
      if (known.code === "already_decided") {
        const existing = approvalFromContent(
          (known.detail ?? null) as JsonValue,
          resolved.thread_id,
          resolved.run_id,
          resolved.created_at,
        );
        if (existing) putReceipt(existing);
        setError("Already decided.");
        void refreshApprovals();
        return;
      }
      let rolledBack = false;
      if (grantSaved && appId && priorGrant !== undefined) {
        try {
          if (priorGrant) {
            await api.upsertComputerGrant({
              app_id: priorGrant.app_id,
              bundle_or_aumid: priorGrant.bundle_or_aumid,
              display_name: priorGrant.display_name,
              ...(priorGrant.icon_data_url ? { icon_data_url: priorGrant.icon_data_url } : {}),
              decision: priorGrant.decision,
            });
          } else {
            await api.deleteComputerGrant(appId);
          }
          rolledBack = true;
        } catch {
          rolledBack = false;
        }
      }
      if (grantSaved && rolledBack) {
        setError(
          `Could not submit approval (reverted app permission): ${known.message} Try again.`,
        );
      } else if (grantSaved) {
        setError(`Saved app permission, but could not submit approval: ${known.message} Try again.`);
      } else {
        setError(`${known.message} Try again.`);
      }
    } finally {
      setBusy(false);
    }
  };

  const formattedClock = resolved.decided_at
    ? clockTime(resolved.decided_at, timestampFormat)
    : "";

  return (
    <article
      className="approval cc-card"
      data-minimap={minimapKey}
      data-pending={decided ? undefined : ""}
      aria-label={resolved.summary}
      tabIndex={decided ? undefined : -1}
    >
      {decided ? (
        <>
          <div className="cc-action-strip">
            <code>{previewText}</code>
          </div>
          <p className="cc-receipt">
            <decided.icon size={12} aria-hidden />
            <span>{decided.label}</span>
            {formattedClock ? <span className="cc-receipt-time"> · {formattedClock}</span> : null}
          </p>
        </>
      ) : (
        <>
          <div className="cc-top">
            <p className="ask-label cc-label">
              <span className="status-dot tone-warn" aria-hidden />
              Needs you · Computer Use
            </p>
            {isRisky ? (
              <span className="cc-risk-badge">
                <AlertTriangle size={12} aria-hidden />
                Risky
              </span>
            ) : null}
          </div>

          <div className="cc-app-row">
            <span className="cc-app-icon" aria-hidden="true">
              {safeIconSrc ? (
                <img src={safeIconSrc} alt="" width={64} height={64} />
              ) : (
                <Monitor size={26} strokeWidth={1.6} aria-hidden="true" />
              )}
            </span>
            <div className="cc-app-meta">
              <strong className="cc-app-name" title={bundleOrAumid ?? undefined}>{displayName}</strong>
            </div>
          </div>

          <div className="cc-action-strip">
            <code>{previewText}</code>
          </div>

          {riskNote ? (
            <p className="cc-risk-note" role="note">
              <AlertTriangle size={13} aria-hidden />
              <span>{riskNote}</span>
            </p>
          ) : null}

          <div className="cc-actions">
            <button
              type="button"
              className="cc-btn"
              disabled={busy || !canDecide}
              onClick={() => void handleDecision(false)}
            >
              Reject
            </button>
            <button
              type="button"
              className="cc-btn"
              disabled={busy || !canDecide}
              onClick={() => void handleDecision(true, "allow_once")}
            >
              Allow once
            </button>
            <button
              type="button"
              className="cc-btn cc-btn-primary"
              disabled={busy || !canDecide}
              onClick={() => void handleDecision(true, "always_allow")}
            >
              Always allow for {displayName}
            </button>
          </div>

          {connection ? (
            <p className="field-error cc-notice" role="status">
              Reconnect to decide this request.
            </p>
          ) : !personAllowed ? (
            <p className="cc-notice" role="status">
              Open the desktop app to decide this request.
            </p>
          ) : null}
        </>
      )}

      {error ? (
        <p className="field-error" role="alert">
          {error}
        </p>
      ) : null}
    </article>
  );
}
