import { useLayoutEffect, useMemo, useRef, useState, type RefObject } from "react";
import type { ApiFailure } from "../../../../api/client";
import { toFailure, useAsync } from "../../../../lib/useAsync";
import { isCrewTaskId, routeHref } from "../../../../product/state/route";
import { ReadError, useReadRetryFocus } from "../LessonParts";
import {
  ruleProposalsApi,
  type ProjectRuleProposal,
  type ProposedRuleState,
} from "./ruleProposalsApi";

const READ_ERROR_TITLE = "Can’t read project rules";

const STATE_LABEL: Record<ProposedRuleState, string> = {
  pending_review: "Pending review",
  approved: "Active",
  retired: "Disabled",
  rejected: "Rejected",
};

function formatDay(ms: number): string {
  if (!Number.isFinite(ms) || ms <= 0) return "—";
  return new Date(ms).toLocaleDateString("en-US", { month: "short", day: "numeric", year: "numeric" });
}

function evidenceHref(ref: string): string | null {
  const trimmed = ref.trim();
  if (trimmed.startsWith("task:")) {
    const taskId = trimmed.slice("task:".length).split("#")[0]?.trim() ?? "";
    return isCrewTaskId(taskId) ? routeHref({ name: "crew", tab: "activity", task: taskId }) : null;
  }
  try {
    const parsed = new URL(trimmed);
    if (parsed.protocol === "http:" || parsed.protocol === "https:") {
      return parsed.href;
    }
  } catch {
    // Non-URL evidence ref stays plain text.
  }
  return null;
}

/**
 * Reviewable project-scoped rule proposals inbox (#4578).
 * Displays pending, active, and disabled/rejected rules with source-evidence links and
 * human-only Approve / Reject / Disable actions. Returns null when the service does not expose
 * the route (404 not_found) or when `hideWhenEmpty` is set and the project has no rules yet.
 */
export function RuleProposalsInbox({
  project,
  name,
  hideWhenEmpty = false,
  onEmptyRecovery,
}: {
  project: string;
  name: string;
  hideWhenEmpty?: boolean;
  onEmptyRecovery?: () => void;
}) {
  const read = useAsync(`crew-rule-proposals:${project}`, (signal) => ruleProposalsApi.list(project, signal));
  const [overrides, setOverrides] = useState<Record<string, ProjectRuleProposal>>({});
  const [busyIds, setBusyIds] = useState<ReadonlySet<string>>(() => new Set());
  const [actionError, setActionError] = useState<ApiFailure | null>(null);
  const sectionHeadingRef = useRef<HTMLHeadingElement>(null);
  const rowRefs = useRef(new Map<string, HTMLDivElement>());
  const pendingFocusRef = useRef<{ ruleId: string; fromState: ProposedRuleState; fallbackId: string | null } | null>(null);
  const retryFocus = useReadRetryFocus({
    isError: read.status === "error" && read.error.status !== 404,
    refreshing: read.refreshing,
    error: read.status === "error" ? read.error : null,
    onRetry: () => void read.reload(),
    onRecover: () => {
      const heading = sectionHeadingRef.current;
      if (heading && !heading.closest("[hidden], [inert]")) heading.focus({ preventScroll: true });
      else onEmptyRecovery?.();
    },
  });

  const proposals = useMemo(
    () => (read.status === "ready" ? read.data.proposals.map((item) => overrides[item.id] ?? item) : []),
    [read.status, read.data, overrides],
  );

  useLayoutEffect(() => {
    const pendingFocus = pendingFocusRef.current;
    if (!pendingFocus) return;
    if (read.status === "error") {
      pendingFocusRef.current = null;
      return;
    }
    if (read.status !== "ready") return;
    const current = proposals.find((item) => item.id === pendingFocus.ruleId);
    if (current && current.state === pendingFocus.fromState) return;
    pendingFocusRef.current = null;
    const activeEl = document.activeElement;
    if (activeEl !== null && activeEl !== document.body) return;
    const sameGroup = proposals.filter((item) => item.state === pendingFocus.fromState);
    const orderedIds = pendingFocus.fallbackId
      ? [pendingFocus.fallbackId, ...sameGroup.map((item) => item.id).filter((id) => id !== pendingFocus.fallbackId)]
      : sameGroup.map((item) => item.id);
    const fallbackBtn = orderedIds
      .filter((id) => sameGroup.some((item) => item.id === id))
      .map((id) => rowRefs.current.get(id)?.querySelector<HTMLElement>("button:not(:disabled)") ?? null)
      .find((btn): btn is HTMLElement => btn !== null);
    (fallbackBtn ?? sectionHeadingRef.current)?.focus({ preventScroll: true });
  }, [proposals, read.status]);

  if (read.status === "error") {
    if (read.error.status === 404) return null;
    return <ReadError failure={read.error} onRetry={retryFocus.handleRetry} title={READ_ERROR_TITLE} bannerRef={retryFocus.bannerRef} retryRef={retryFocus.retryRef} retrying={read.refreshing} />;
  }
  if (read.status !== "ready") return null;

  if (hideWhenEmpty && proposals.length === 0) return null;

  const pending = proposals.filter((item) => item.state === "pending_review");
  const active = proposals.filter((item) => item.state === "approved");
  const inactive = proposals.filter((item) => item.state === "retired" || item.state === "rejected");

  const runAction = async (
    proposal: ProjectRuleProposal,
    action: () => Promise<ProjectRuleProposal>,
  ) => {
    const group = proposal.state === "pending_review" ? pending : active;
    const idx = group.findIndex((item) => item.id === proposal.id);
    const fallbackId = idx >= 0 ? (group[idx + 1]?.id ?? group[idx - 1]?.id ?? null) : null;
    setBusyIds((prev) => new Set(prev).add(proposal.id));
    setActionError(null);
    try {
      const updated = await action();
      if (updated.state !== proposal.state) {
        pendingFocusRef.current = { ruleId: proposal.id, fromState: proposal.state, fallbackId };
      }
      setOverrides((prev) => ({ ...prev, [updated.id]: updated }));
      await read.reload();
      setOverrides((prev) => {
        if (!(updated.id in prev)) return prev;
        const next = { ...prev };
        delete next[updated.id];
        return next;
      });
    } catch (error) {
      setActionError(toFailure(error));
    } finally {
      setBusyIds((prev) => {
        const next = new Set(prev);
        next.delete(proposal.id);
        return next;
      });
    }
  };

  return (
    <section className="cx-lsgroup" aria-label={`Project rules for ${name}`}>
      <h5 ref={sectionHeadingRef} tabIndex={-1} className="cx-t10h5">
        Project rules · {name}
        <span className="cx-lscount">
          {pending.length} pending · {active.length} active · {inactive.length} disabled/rejected
        </span>
      </h5>
      <p className="cx-lssub">
        Project-scoped rules proposed from verified failures and human corrections. Every approval, rejection, or disable requires your explicit action.
      </p>
      {actionError ? (
        <div role="alert" className="cx-lsnote" style={{ color: "var(--color-danger)" }}>
          Can’t update rule: {actionError.message}
        </div>
      ) : null}
      {proposals.length === 0 ? (
        <div className="cx-lsnote">No project rules proposed yet.</div>
      ) : (
        <>
          {pending.length > 0 ? (
            <RuleGroup
              heading="Pending review"
              rules={pending}
              busyIds={busyIds}
              rowRefs={rowRefs}
              onApprove={(rule) => void runAction(rule, () => ruleProposalsApi.approve(project, rule.id, rule.rev))}
              onReject={(rule) => void runAction(rule, () => ruleProposalsApi.reject(project, rule.id, rule.rev))}
            />
          ) : null}
          {active.length > 0 ? (
            <RuleGroup
              heading="Active rules"
              rules={active}
              busyIds={busyIds}
              rowRefs={rowRefs}
              onDisable={(rule) => void runAction(rule, () => ruleProposalsApi.disable(project, rule.id, rule.rev))}
            />
          ) : null}
          {inactive.length > 0 ? (
            <RuleGroup heading="Disabled & rejected" rules={inactive} busyIds={busyIds} rowRefs={rowRefs} />
          ) : null}
        </>
      )}
    </section>
  );
}

function RuleGroup({
  heading,
  rules,
  busyIds,
  rowRefs,
  onApprove,
  onReject,
  onDisable,
}: {
  heading: string;
  rules: readonly ProjectRuleProposal[];
  busyIds: ReadonlySet<string>;
  rowRefs: RefObject<Map<string, HTMLDivElement>>;
  onApprove?: (rule: ProjectRuleProposal) => void;
  onReject?: (rule: ProjectRuleProposal) => void;
  onDisable?: (rule: ProjectRuleProposal) => void;
}) {
  return (
    <div className="cx-lsgroup">
      <h6 className="cx-t10h5">
        {heading}
        <span className="cx-lscount">{rules.length}</span>
      </h6>
      <div className="cx-lsrows">
        {rules.map((rule) => {
          const busy = busyIds.has(rule.id);
          const href = evidenceHref(rule.source_evidence_ref);
          const isExternal = href !== null && /^https?:\/\//i.test(href);
          return (
            <div
              key={rule.id}
              ref={(node) => {
                if (node) rowRefs.current.set(rule.id, node);
                else rowRefs.current.delete(rule.id);
              }}
              className="cx-lsrow"
            >
              <div className="cx-lsmain">
                <b>{rule.rule_text}</b>
                <div className="cx-lsmeta">
                  <span>Failure {rule.source_failure_id}</span>
                  <span>·</span>
                  <span>Correction {rule.human_correction_id}</span>
                  <span>·</span>
                  {href ? (
                    <a
                      href={href}
                      className="cx-lsskillname"
                      target={isExternal ? "_blank" : undefined}
                      rel={isExternal ? "noopener noreferrer" : undefined}
                    >
                      Evidence: {rule.source_evidence_ref}
                    </a>
                  ) : (
                    <span>Evidence: {rule.source_evidence_ref}</span>
                  )}
                  <span>·</span>
                  <span>Expires {formatDay(rule.expires_at_ms)}</span>
                </div>
                <div className="cx-lstags">
                  <span className="cx-apchip">{STATE_LABEL[rule.state]}</span>
                  <span className="cx-apchip">{rule.scope_pattern}</span>
                  {rule.resolution_note ? <small className="cx-lsnote">{rule.resolution_note}</small> : null}
                </div>
              </div>
              <div className="cx-lstags">
                {onApprove ? (
                  <button
                    type="button"
                    className="btn btn-primary btn-small"
                    aria-label={`${busy ? "Saving…" : "Approve"} rule: ${rule.rule_text}`}
                    disabled={busy}
                    onClick={() => onApprove(rule)}
                  >
                    {busy ? "Saving…" : "Approve"}
                  </button>
                ) : null}
                {onReject ? (
                  <button
                    type="button"
                    className="cx-lschip"
                    aria-label={`Reject rule: ${rule.rule_text}`}
                    disabled={busy}
                    onClick={() => onReject(rule)}
                  >
                    Reject
                  </button>
                ) : null}
                {onDisable ? (
                  <button
                    type="button"
                    className="cx-lschip"
                    style={{ color: "var(--color-danger)" }}
                    aria-label={`${busy ? "Disabling…" : "Disable"} rule: ${rule.rule_text}`}
                    disabled={busy}
                    onClick={() => onDisable(rule)}
                  >
                    {busy ? "Disabling…" : "Disable"}
                  </button>
                ) : null}
              </div>
            </div>
          );
        })}
      </div>
    </div>
  );
}
