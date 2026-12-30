import { useEffect, useRef, useState } from "react";
import { ApiFailure } from "../../../api/client";
import { routeHref } from "../../../product/state/route";
import { useVisibleProjects, useWorkspace } from "../../../product/state/workspace";
import { Button } from "../../../ui/controls";
import { StatusPill, type StatusPillTone } from "../../../ui/native";
import { issuesApi, useApiVersion } from "../api";
import type { IssueDetail, IssueMatchCandidate, IssueMatchConfidence, IssueMatchResult } from "../contract";
import { reasonOf } from "../model/model";
import { useRelatedFocus } from "./useRelatedFocus";

const CONFIDENCE_TONE: Record<IssueMatchConfidence, StatusPillTone> = {
  high: "working",
  medium: "waiting",
  weak: "idle",
};

const CONFIDENCE_LABEL: Record<IssueMatchConfidence, string> = {
  high: "High match",
  medium: "Medium match",
  weak: "Weak match",
};

function isSameIssueSnapshot(
  a: { tracker: string; scope: string; key: string; updated_at: string },
  b: { tracker: string; scope: string; key: string; updated_at: string },
): boolean {
  return a.tracker === b.tracker && a.scope === b.scope && a.key === b.key && a.updated_at === b.updated_at;
}

function candidateKeyOf(issue: { tracker: string; scope: string; key: string }): string {
  return `${issue.tracker}\0${issue.scope}\0${issue.key}`;
}

function isFlagOff404(error: unknown): boolean {
  if (!(error instanceof ApiFailure) || error.status !== 404) return false;
  return error.message === "issue_matching not found" || error.message === "issues not found" || error.message === "No such route.";
}

type MatchState =
  | { kind: "idle" }
  | { kind: "loading" }
  | { kind: "not_offered" }
  | { kind: "error"; message: string }
  | { kind: "ready"; result: IssueMatchResult };

/**
 * On-demand related-investigation panel for an issue detail or Start Thread dialog.
 * Never fires automatically during list browsing, checks `(tracker, scope, key, updated_at)`
 * before applying async responses, and performs only local dismissals with zero tracker writes.
 */
export function RelatedIssuesSection({
  issue,
  compact = false,
  projectId,
  onOpenIssue,
}: {
  issue: IssueDetail;
  compact?: boolean;
  projectId?: string;
  onOpenIssue?(candidate: IssueMatchCandidate["issue"]): void;
}) {
  const version = useApiVersion();
  const projects = useVisibleProjects();
  const threads = useWorkspace((state) => state.threads);
  const [state, setState] = useState<MatchState>({ kind: "idle" });
  const [busyKey, setBusyKey] = useState<string | null>(null);
  const [dismissError, setDismissError] = useState<string | null>(null);

  const snapshot = {
    tracker: issue.tracker,
    scope: issue.scope,
    key: issue.key,
    updated_at: issue.updated_at,
  };
  const currentRef = useRef(snapshot);
  currentRef.current = snapshot;
  const genRef = useRef(0);
  const abortRef = useRef<AbortController | null>(null);
  const checkingRef = useRef(false);
  const busyKeyRef = useRef<string | null>(null);

  const allCandidates = state.kind === "ready" ? state.result.candidates : [];
  const shownCandidates = allCandidates.slice(0, 3);
  const focus = useRelatedFocus({
    phase: state.kind,
    dismissBusy: busyKey !== null,
    shownKeys: shownCandidates.map((cand) => candidateKeyOf(cand.issue)),
    allKeys: allCandidates.map((cand) => candidateKeyOf(cand.issue)),
  });
  const { cancel: cancelFocus } = focus;

  useEffect(() => {
    genRef.current += 1;
    abortRef.current?.abort();
    abortRef.current = null;
    checkingRef.current = false;
    busyKeyRef.current = null;
    cancelFocus();
    setState({ kind: "idle" });
    setBusyKey(null);
    setDismissError(null);
    return () => {
      genRef.current += 1;
      abortRef.current?.abort();
      checkingRef.current = false;
      busyKeyRef.current = null;
      cancelFocus();
    };
  }, [version, issue.tracker, issue.scope, issue.key, issue.updated_at, cancelFocus]);

  const checkMatches = async (source: "check" | "retry" = "check") => {
    if (checkingRef.current || busyKeyRef.current !== null) return;
    checkingRef.current = true;
    focus.beginCheck(source);
    const gen = ++genRef.current;
    abortRef.current?.abort();
    const controller = new AbortController();
    abortRef.current = controller;
    const expected = {
      tracker: issue.tracker,
      scope: issue.scope,
      key: issue.key,
      updated_at: issue.updated_at,
    };
    setState({ kind: "loading" });
    setDismissError(null);
    try {
      const result = await issuesApi().matches(expected, controller.signal);
      if (gen !== genRef.current || !isSameIssueSnapshot(currentRef.current, expected)) return;
      if (result === null) {
        focus.prepareNotOffered();
        setState({ kind: "not_offered" });
        return;
      }
      if (
        result.source.tracker !== expected.tracker
        || result.source.scope !== expected.scope
        || result.source.key !== expected.key
        || result.source_updated_at !== expected.updated_at
      ) {
        setState({
          kind: "error",
          message: "This issue changed on the tracker; refresh the issue and check again.",
        });
        return;
      }
      if (result.candidates.some(({ issue: item }) =>
        item.tracker !== expected.tracker || item.scope !== expected.scope || item.key === expected.key
      )) {
        setState({ kind: "error", message: "The tracker returned matches outside this issue’s scope." });
        return;
      }
      setState({ kind: "ready", result });
    } catch (error) {
      if (controller.signal.aborted) return;
      if (gen !== genRef.current || !isSameIssueSnapshot(currentRef.current, expected)) return;
      if (isFlagOff404(error)) {
        focus.prepareNotOffered();
        setState({ kind: "not_offered" });
        return;
      }
      setState({ kind: "error", message: reasonOf(error) });
    } finally {
      if (gen === genRef.current) checkingRef.current = false;
    }
  };

  const dismiss = async (candidate: IssueMatchCandidate["issue"], rowIndex: number) => {
    if (state.kind !== "ready") return;
    const candKey = candidateKeyOf(candidate);
    if (busyKeyRef.current !== null || checkingRef.current) return;
    busyKeyRef.current = candKey;
    focus.beginDismiss(candKey, rowIndex);
    const gen = genRef.current;
    const expected = currentRef.current;
    setBusyKey(candKey);
    setDismissError(null);
    try {
      await issuesApi().dismissMatch(issue, candidate);
      if (gen !== genRef.current || !isSameIssueSnapshot(currentRef.current, expected)) return;
      setState((prev) => {
        if (prev.kind !== "ready") return prev;
        return {
          kind: "ready",
          result: {
            ...prev.result,
            candidates: prev.result.candidates.filter(
              (item) => !(item.issue.tracker === candidate.tracker && item.issue.scope === candidate.scope && item.issue.key === candidate.key),
            ),
            dismissed_count: prev.result.dismissed_count + 1,
          },
        };
      });
    } catch (error) {
      if (gen !== genRef.current || !isSameIssueSnapshot(currentRef.current, expected)) return;
      if (error instanceof ApiFailure && (error.status === 401 || error.status === 403 || error.status === 404)) {
        setState({ kind: "error", message: reasonOf(error) });
        return;
      }
      setDismissError(reasonOf(error));
    } finally {
      if (gen === genRef.current) {
        busyKeyRef.current = null;
        setBusyKey(null);
      }
    }
  };

  if (state.kind === "not_offered") return null;

  const triggerBusy = state.kind === "loading" || busyKey !== null;
  const heading = "Related investigations";

  return (
    <section ref={focus.sectionRef} className={compact ? "iss-related iss-related-compact" : "iss-card iss-related"} role="group" aria-label={heading}>
      <div className="iss-related-head">
        {compact ? <strong>{heading}</strong> : <h2>{heading}</h2>}
        <Button
          ref={focus.triggerRef}
          small
          aria-disabled={triggerBusy || undefined}
          aria-busy={state.kind === "loading" || undefined}
          onClick={() => void checkMatches("check")}
        >
          {state.kind === "loading"
            ? "Checking…"
            : state.kind === "ready"
              ? "Refresh matches"
              : "Check related investigations"}
        </Button>
      </div>

      {state.kind === "idle" ? (
        <p className="iss-quiet">Check for related issues and linked threads before starting work.</p>
      ) : null}

      {state.kind === "loading" ? (
        <p className="iss-quiet" role="status">Checking related investigations…</p>
      ) : null}

      {state.kind === "error" ? (
        <div className="iss-start-fail" role="alert">
          <span className="iss-quiet">Couldn’t check related investigations. {state.message}</span>
          <Button ref={focus.retryRef} small onClick={() => void checkMatches("retry")}>Retry</Button>
        </div>
      ) : null}

      {state.kind === "ready" ? (
        <>
          {state.result.coverage.status === "partial" ? (
            <div className="iss-related-warn" role="status">
              <strong>Partial check:</strong>{" "}
              {state.result.coverage.note ?? "Some candidate details could not be read."}
              {state.result.coverage.failed.length > 0 ? (
                <span> ({state.result.coverage.failed.map((f) => f.message).join("; ")})</span>
              ) : null}
            </div>
          ) : null}

          {dismissError ? (
            <p className="field-error" role="alert">Couldn’t dismiss match. {dismissError}</p>
          ) : null}

          {shownCandidates.length === 0 ? (
            <p className="iss-quiet" role="status">
              {state.result.coverage.status === "partial"
                ? "The check was incomplete. Try again to check the remaining issues"
                : "No likely related investigations found"}
              {state.result.dismissed_count > 0 ? ` (${state.result.dismissed_count} dismissed locally)` : ""}.
            </p>
          ) : (
            <ul className="iss-related-list">
              {shownCandidates.map((cand, index) => {
                const candKey = candidateKeyOf(cand.issue);
                const href = routeHref({
                  name: "issues",
                  tracker: cand.issue.tracker,
                  scope: cand.issue.scope,
                  key: cand.issue.key,
                });
                return (
                  <li key={candKey} ref={focus.bindRow(candKey)} className="iss-related-item">
                    <div className="iss-related-title">
                      <StatusPill tone={CONFIDENCE_TONE[cand.confidence]} label={CONFIDENCE_LABEL[cand.confidence]} />
                      <span className="iss-related-name">{cand.issue.display_key} {cand.issue.title}</span>
                    </div>
                    {cand.reasons.length > 0 ? (
                      <ul className="iss-related-reasons">
                        {cand.reasons.map((reason, idx) => (
                          <li key={`${idx}:${reason.kind}`}>{reason.label}: <code>{reason.evidence}</code></li>
                        ))}
                      </ul>
                    ) : null}
                    {cand.conflicts.length > 0 ? (
                      <p className="iss-related-conflict" role="note">
                        Conflict: {cand.conflicts.join(" · ")}
                      </p>
                    ) : null}
                    {cand.linked_threads.length > 0 ? (
                      <div className="iss-related-threads">
                        {cand.linked_threads.filter((id) => {
                          const thread = threads[id];
                          return thread?.id === id && (!projectId || thread.project_id === projectId)
                            && projects?.some((project) => project.id === thread.project_id);
                        }).map((threadId) => (
                          <a key={threadId} className="iss-chip-btn" href={routeHref({ name: "thread", id: threadId })}>
                            Open thread: {threads[threadId]?.title ?? "Untitled thread"}
                          </a>
                        ))}
                      </div>
                    ) : null}
                    <div className="iss-related-acts">
                      <a
                        className="iss-chip-btn"
                        href={href}
                        onClick={onOpenIssue ? (event) => {
                          event.preventDefault();
                          onOpenIssue(cand.issue);
                        } : undefined}
                      >
                        Open issue
                      </a>
                      <Button
                        small
                        ref={focus.bindDismiss(candKey)}
                        aria-disabled={busyKey !== null || undefined}
                        aria-busy={busyKey === candKey || undefined}
                        onClick={() => void dismiss(cand.issue, index)}
                      >
                        {busyKey === candKey ? "Dismissing…" : "Dismiss"}
                      </Button>
                    </div>
                  </li>
                );
              })}
            </ul>
          )}

          {state.result.missing_details.length > 0 ? (
            <p className="iss-quiet iss-related-missing">
              Missing details on this issue: {state.result.missing_details.join(" ")}
            </p>
          ) : null}
        </>
      ) : null}
    </section>
  );
}
