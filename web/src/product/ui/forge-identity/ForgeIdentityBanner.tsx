import { ShieldAlert, ShieldCheck } from "lucide-react";
import { useEffect, useState } from "react";
import { api } from "../../../api/client";
import type { JsonValue } from "../../../api/types";
import type { ForgeIdentityStatus } from "../../../generated/ForgeIdentityStatus";
import type { ResolvedForgeIdentity } from "../../../generated/ResolvedForgeIdentity";
import { toFailure } from "../../../lib/useAsync";
import { navigate } from "../../state/route";
import "./forgeIdentityBanner.css";

const VALID_STATUSES = new Set<ForgeIdentityStatus>([
  "ready",
  "missing_mapping",
  "account_unavailable",
  "remote_changed",
  "unsupported_transport",
]);

export function isForgeIdentityBlocked(identity: ResolvedForgeIdentity | null | undefined): boolean {
  return Boolean(identity && identity.status !== "ready");
}

/** Extracts a preloaded `ResolvedForgeIdentity` from `approval.detail.forge_identity` when present. */
export function parseApprovalForgeIdentity(detail: JsonValue): ResolvedForgeIdentity | null {
  if (typeof detail !== "object" || detail === null || Array.isArray(detail)) return null;
  const raw = detail.forge_identity;
  if (typeof raw !== "object" || raw === null || Array.isArray(raw)) return null;
  const status = raw.status;
  if (typeof status !== "string" || !VALID_STATUSES.has(status as ForgeIdentityStatus)) return null;
  const host = typeof raw.host === "string" ? raw.host : "";
  const repository = typeof raw.repository === "string" ? raw.repository : "";
  const ruleLabel = typeof raw.rule_label === "string" ? raw.rule_label : "";
  const account = typeof raw.account === "string" ? raw.account : null;
  const problem = typeof raw.problem === "string" ? raw.problem : null;
  const available = Array.isArray(raw.available_accounts)
    ? raw.available_accounts.filter((entry): entry is string => typeof entry === "string")
    : [];
  const provider =
    raw.provider === "github" || raw.provider === "gitlab" || raw.provider === "azure_devops" || raw.provider === "forgejo"
      ? raw.provider
      : "github";
  const ruleScope =
    raw.rule_scope === "repository" || raw.rule_scope === "owner" || raw.rule_scope === "host_default"
      ? raw.rule_scope
      : null;
  return {
    provider,
    host,
    repository,
    account,
    rule_scope: ruleScope,
    rule_target: typeof raw.rule_target === "string" ? raw.rule_target : null,
    rule_label: ruleLabel,
    status: status as ForgeIdentityStatus,
    available_accounts: available,
    problem,
    origin_id: typeof raw.origin_id === "string" ? raw.origin_id : null,
  };
}

function defaultProblem(identity: ResolvedForgeIdentity): string {
  switch (identity.status) {
    case "account_unavailable":
      return identity.account
        ? `Pinned account @${identity.account} is unavailable (logged out or revoked).`
        : "The mapped account is unavailable (logged out or revoked).";
    case "missing_mapping":
      return "No account rule matches this repository. Choose an account in Source Control settings.";
    case "remote_changed":
      return "The repository remote changed since it was last verified. Review account rules before writing.";
    case "unsupported_transport":
      return "This repository remote uses an unsupported transport for authenticated forge writes.";
    default:
      return "";
  }
}

function blockedHeadline(identity: ResolvedForgeIdentity, target: string): string {
  switch (identity.status) {
    case "account_unavailable":
      return `${target} · ${identity.account ? `@${identity.account} unavailable` : "account unavailable"}`;
    case "remote_changed":
      return `${target} · remote changed`;
    case "missing_mapping":
      return `${target} · no account mapped`;
    case "unsupported_transport":
      return `${target} · unsupported transport`;
    default:
      return target;
  }
}

export function formatIdentityTarget(identity: Pick<ResolvedForgeIdentity, "host" | "repository">): string {
  if (identity.host && identity.repository) return `${identity.host}/${identity.repository}`;
  return identity.repository || identity.host || "repository";
}

export interface ForgeIdentityBannerProps {
  projectId?: string;
  repoId?: string;
  /** Preloaded identity (e.g. from approval.detail.forge_identity). Skips network fetch when provided. */
  identity?: ResolvedForgeIdentity | null;
  /** Notifies the parent dialog/card whether the primary write or approve action must be disabled. */
  onBlockedChange?: (blocked: boolean) => void;
  /** Optional hook called when the user clicks "Manage accounts" (e.g. to close a modal). */
  onManageAccounts?: () => void;
  compact?: boolean;
}

export function ForgeIdentityBanner({
  projectId,
  repoId,
  identity: preloaded,
  onBlockedChange,
  onManageAccounts,
  compact = false,
}: ForgeIdentityBannerProps) {
  const [fetched, setFetched] = useState<ResolvedForgeIdentity | null>(null);
  const [fetchError, setFetchError] = useState<string | null>(null);
  const [notApplicable, setNotApplicable] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const [loading, setLoading] = useState(Boolean(preloaded === undefined && projectId));

  useEffect(() => {
    if (preloaded !== undefined || !projectId) {
      setLoading(false);
      setFetchError(null);
      setNotApplicable(false);
      return;
    }
    const controller = new AbortController();
    setLoading(true);
    setFetched(null);
    setFetchError(null);
    setNotApplicable(false);
    void api
      .projectForgeIdentity(projectId, repoId, controller.signal)
      .then((resolved) => {
        if (!controller.signal.aborted) {
          setFetched(resolved ?? null);
          setLoading(false);
        }
      })
      .catch((cause: unknown) => {
        if (!controller.signal.aborted) {
          const failure = toFailure(cause);
          setFetched(null);
          if (failure.code === "unsupported") {
            setNotApplicable(true);
            setFetchError(null);
          } else {
            setFetchError(failure.message);
          }
          setLoading(false);
        }
      });
    return () => controller.abort();
  }, [preloaded, projectId, repoId, attempt]);

  const resolved = preloaded !== undefined ? preloaded : fetched;
  // Fail-closed while checking or if the pre-write identity check fails on an authenticated write dialog.
  // Repositories where scoped forge identities do not apply (e.g. Bitbucket or no origin remote) do not block.
  const blocked = preloaded === undefined && projectId
    ? loading || (!notApplicable && (fetchError !== null || isForgeIdentityBlocked(resolved)))
    : isForgeIdentityBlocked(resolved);

  useEffect(() => {
    onBlockedChange?.(blocked);
  }, [blocked, onBlockedChange]);

  useEffect(() => () => onBlockedChange?.(false), [onBlockedChange]);

  const handleManage = () => {
    onManageAccounts?.();
    navigate({ name: "settings", section: "source-control", tab: "forges" });
  };

  if (loading && !resolved) {
    return (
      <div
        className={compact ? "fi-banner fi-banner-compact fi-banner-loading" : "fi-banner fi-banner-loading"}
        role="status"
        data-identity-status="loading"
      >
        Checking account…
      </div>
    );
  }

  if (fetchError && !resolved) {
    return (
      <div
        className={compact ? "fi-banner fi-banner-compact fi-banner-blocked" : "fi-banner fi-banner-blocked"}
        role="alert"
        data-identity-status="blocked"
      >
        <div className="fi-banner-head">
          <span className="fi-banner-summary">
            <ShieldAlert size={14} aria-hidden />
            <span>Couldn’t verify account</span>
          </span>
          <span className="fi-pill fi-pill-blocked" data-identity-badge="unavailable">
            Blocked
          </span>
        </div>
        <p className="fi-banner-problem">{fetchError}</p>
        <div className="fi-banner-actions">
          <button type="button" className="fi-manage-btn" onClick={() => setAttempt((n) => n + 1)}>
            Retry
          </button>
          <button type="button" className="fi-manage-btn" onClick={handleManage}>
            Manage accounts
          </button>
        </div>
      </div>
    );
  }

  if (!resolved) return null;

  const target = formatIdentityTarget(resolved);

  if (resolved.status === "ready") {
    const parts = [target, resolved.account ? `@${resolved.account}` : null, resolved.rule_label || null].filter(Boolean);
    return (
      <div
        className={compact ? "fi-banner fi-banner-compact fi-banner-ready" : "fi-banner fi-banner-ready"}
        role="region"
        aria-label="Pre-write identity preview"
        data-identity-status="ready"
      >
        <div className="fi-banner-head">
          <span className="fi-banner-summary">
            <ShieldCheck size={14} aria-hidden />
            <span>{parts.join(" · ")}</span>
          </span>
          <span className="fi-pill fi-pill-ready" data-identity-badge="verified">
            Verified
          </span>
        </div>
      </div>
    );
  }

  const problem = resolved.problem?.trim() || defaultProblem(resolved);
  const blockedLine = blockedHeadline(resolved, target);

  return (
    <div
      className={compact ? "fi-banner fi-banner-compact fi-banner-blocked" : "fi-banner fi-banner-blocked"}
      role="alert"
      data-identity-status="blocked"
    >
      <div className="fi-banner-head">
        <span className="fi-banner-summary">
          <ShieldAlert size={14} aria-hidden />
          <span>{blockedLine}</span>
        </span>
        <span className="fi-pill fi-pill-blocked" data-identity-badge="unavailable">
          Blocked
        </span>
      </div>
      {problem ? <p className="fi-banner-problem">{problem}</p> : null}
      <div className="fi-banner-actions">
        <button type="button" className="fi-manage-btn" onClick={handleManage}>
          Manage accounts
        </button>
      </div>
    </div>
  );
}
