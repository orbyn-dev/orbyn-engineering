import { useCallback, useEffect, useLayoutEffect, useRef, useState, type JSX, type ReactNode, type RefObject } from "react";
import { ApiFailure } from "../../../api/client";
import { revealFocusedElement, useRevealTracker } from "./reveal/revealFocusTarget";
import { getCrewSettings, getProjectCrewProfile } from "../home/crewChannelApi";
import type { AlwaysOnObservationKind } from "../../../generated/AlwaysOnObservationKind";
import type { AlwaysOnState } from "../../../generated/AlwaysOnState";
import type { CrewContinuityState } from "../../../generated/CrewContinuityState";
import type { CrewDecisionProject } from "../../../generated/CrewDecisionProject";
import type { CrewFallbackPolicy } from "../../../generated/CrewFallbackPolicy";
import type { CrewFeatureHealth } from "../../../generated/CrewFeatureHealth";
import type { CrewMaintenanceState } from "../../../generated/CrewMaintenanceState";
import type { CrewRealityProject } from "../../../generated/CrewRealityProject";
import type { CrewReturnBriefing } from "../../../generated/CrewReturnBriefing";
import type { CrewWorkerCheckpoint } from "../../../generated/CrewWorkerCheckpoint";
import type { CrewWorkspacesState } from "../../../generated/CrewWorkspacesState";
import type { ActivityRunRow } from "../home/continuity/activityRunRowsModel";
import type { ProofRow } from "../home/proof/proofRowsModel";
import { AlwaysOnCard } from "./AlwaysOnCard";
import { crewNextGenApi, getBriefing } from "./api";
import { ContinuityCard } from "./ContinuityCard";
import { FeatureHealthCard } from "./FeatureHealthCard";
import { fetchOutcomeDigest } from "../brief/outcomeDigestApi";
import { futuresApi } from "../futures/api";
import { ProjectDecisions } from "../futures/Decisions";
import "../futures/futures.css";
import { hasBriefingContent, ProjectReturnBriefing, subscribeBriefingChanged } from "./ReturnBriefingCard";
import { RealityRecords } from "./RealityRecord";
import { WorkspacesRecord } from "./WorkspacesRecord";
import { BugImmunityPanel, FutureStateRehearsalPanel, IntentDebuggerPanel } from "./futures";
import "./nextgen.css";

type WriteOptions<T, R> = { throwOnError?: boolean; apply?: (result: R, current: T) => T };
type Write<T = unknown> = <R>(action: () => Promise<R>, errorMessage?: string, options?: WriteOptions<T, R>) => Promise<boolean>;
export type RecordDestination = "while-away" | "continuity" | "workspace" | "always-on" | "compare" | "feature-health";
const DESTINATION_TITLES: Record<RecordDestination, string> = {
  "while-away": "Return briefing", continuity: "Continuity", workspace: "Workspace access",
  "always-on": "Always-On", compare: "Compare evidence", "feature-health": "Feature health",
};
const OBSERVATION_KIND_LABELS: Record<AlwaysOnObservationKind, string> = {
  ci_failure: "CI failure", issue_triage: "Issue triage", design_drift: "Design drift", dependency_compat: "Dependency compatibility",
  perf_regression: "Performance regression", flaky_test: "Flaky test", stale_pr: "Stale pull request",
};
const SCOPE_LABELS = { read: "Read", write: "Write", deploy_preview: "Deploy preview" } as const;

interface RecordView<T> {
  data: T | null; error: boolean; writeError: string | null; busy: boolean; writing: boolean; write: Write<T>; retry: () => void;
}

function useRecord<T extends { projectId: string }>(projectId: string, load: (project: string, signal: AbortSignal) => Promise<T>): RecordView<T> {
  const [data, setData] = useState<T | null>(null);
  const [error, setError] = useState(false);
  const [writeError, setWriteError] = useState<string | null>(null);
  const [version, setVersion] = useState(0);
  const [pending, setPending] = useState(0);
  const [loading, setLoading] = useState(true);
  const epochRef = useRef(0);
  const writeLockRef = useRef(false);
  const loadingRef = useRef(true);
  useEffect(() => {
    epochRef.current += 1;
    setData(null); setError(false); setWriteError(null); setPending(0); setLoading(true);
    writeLockRef.current = false; loadingRef.current = true;
    return () => { epochRef.current += 1; };
  }, [projectId]);
  useEffect(() => {
    const controller = new AbortController();
    const loadEpoch = epochRef.current;
    loadingRef.current = true; setLoading(true);
    void load(projectId, controller.signal).then((value) => {
      if (controller.signal.aborted || epochRef.current !== loadEpoch) return;
      if (value.projectId !== projectId) throw new Error("Wrong project");
      loadingRef.current = false; setData(value); setError(false); setLoading(false);
    }).catch(() => {
      if (!controller.signal.aborted && epochRef.current === loadEpoch) { loadingRef.current = false; setData(null); setError(true); setLoading(false); }
    });
    return () => controller.abort();
  }, [projectId, load, version]);
  const write: Write<T> = (action, errorMessage = "", options) => {
    if (writeLockRef.current || loadingRef.current) {
      return options?.throwOnError ? Promise.reject(new ApiFailure("write_locked", errorMessage || "Record is refreshing.", 0)) : Promise.resolve(false);
    }
    const writeEpoch = epochRef.current;
    writeLockRef.current = true; setPending((count) => count + 1);
    return Promise.resolve().then(action).then((result) => {
      if (epochRef.current !== writeEpoch) return false;
      if (options?.apply) setData((current) => (current && epochRef.current === writeEpoch ? options.apply!(result, current) : current));
      setWriteError(null); loadingRef.current = true; setLoading(true); setVersion((count) => count + 1);
      return true;
    }, () => {
      if (epochRef.current !== writeEpoch) return false;
      if (options?.throwOnError) throw new ApiFailure("write_failed", errorMessage || "Request failed.", 0);
      setWriteError(errorMessage);
      return false;
    }).finally(() => {
      if (epochRef.current === writeEpoch) { writeLockRef.current = false; setPending((count) => Math.max(0, count - 1)); }
    });
  };
  const retry = useCallback(() => {
    loadingRef.current = true; setError(false); setWriteError(null); setLoading(true); setVersion((count) => count + 1);
  }, []);
  return { data: data && data.projectId === projectId ? data : null, error, writeError, busy: pending > 0 || loading, writing: pending > 0, write, retry };
}

function Receipt({ id, label, tone, mark, summary, meta, state = "ready", actions, writeError, onRetry }: {
  id: RecordDestination; label: string; tone: "wait" | "blue" | "good" | "bad" | "muted"; mark: string;
  summary: ReactNode; meta?: string; state?: string; actions?: ReactNode; writeError?: string | null; onRetry?: () => void;
}): JSX.Element {
  return (
    <div className={`cng-rec cng-rec-${tone}`} role="listitem" data-record={id} data-state={state}>
      <span className={`cng-rec-mark ${tone}`} aria-hidden="true">{mark}</span>
      <span className="cng-rec-text"><b>{label}</b> <span className="cng-rec-arrow" aria-hidden="true">→</span> {summary}
        {meta ? <span className="cng-rec-meta"> · {meta}</span> : null}
        {writeError !== null && writeError !== undefined ? <span className="cng-rec-alert" role="alert"> {writeError || `Could not update ${label.toLowerCase()}.`}</span> : null}
      </span>
      {actions || (writeError !== null && writeError !== undefined) ? <span className="cng-rec-acts">{actions}{writeError !== null && writeError !== undefined ? <button type="button" className="cng-rec-act" onClick={onRetry}>Retry</button> : null}</span> : null}
    </div>
  );
}

function RecordSlot<T extends { projectId: string }>({ view, id, label, render, onReady }: {
  onReady: ((id: RecordDestination, button: HTMLButtonElement) => void) | undefined;
  view: RecordView<T>; id: RecordDestination; label: string; render: (data: T, view: RecordView<T>) => JSX.Element;
}): JSX.Element {
  if (view.error) {
    return <Receipt id={id} label={label} tone="bad" mark="!" state="error" summary={<span role="alert">Could not refresh {label.toLowerCase()}.</span>}
      actions={<button type="button" className="cng-rec-act" ref={(button) => { if (button) onReady?.(id, button); }} onClick={view.retry}>Retry</button>} />;
  }
  if (!view.data) {
    return <Receipt id={id} label={label} tone="blue" mark="…" state="loading" summary={<span role="status">Loading…</span>} />;
  }
  return render(view.data, view);
}

async function resolveFallbackBotId(projectId: string, policy?: CrewFallbackPolicy): Promise<string> {
  if (policy?.botId) return policy.botId;
  const profile = await getProjectCrewProfile(projectId);
  const bot = profile.roster.find((entry) => entry.enabled && entry.id !== "chief")
    ?? profile.roster.find((entry) => entry.enabled);
  if (bot) return bot.id;
  const global = await getCrewSettings();
  const fallback = global.default_roster.find((entry) => entry.enabled && entry.id !== "chief")
    ?? global.default_roster.find((entry) => entry.enabled);
  if (fallback) return fallback.id;
  throw new Error("No Crew bot is configured to hold a fallback policy.");
}

type ContinuityRecord = CrewContinuityState & { botIds: string[] };
function applyCheckpointResult(
  result: unknown,
  checkpointId: string,
  fallbackStatus: CrewWorkerCheckpoint["status"],
  state: ContinuityRecord,
): ContinuityRecord {
  const updated = result && typeof result === "object" ? (result as Partial<CrewWorkerCheckpoint>) : null;
  const nextStatus = updated && typeof updated.status === "string" ? updated.status : fallbackStatus;
  return {
    ...state,
    checkpoints: state.checkpoints.map((cp) =>
      cp.id === checkpointId ? { ...cp, ...updated, status: nextStatus } : cp,
    ),
  };
}
async function loadContinuity(projectId: string, signal: AbortSignal): Promise<ContinuityRecord> {
  const state = await crewNextGenApi(projectId).getContinuity(signal);
  const roster = await getProjectCrewProfile(projectId, signal)
    .then((profile) => profile.roster.filter((bot) => bot.enabled).map((bot) => bot.id))
    .catch(() => [] as string[]);
  return { ...state, botIds: [...new Set([...roster, ...state.policies.map((policy) => policy.botId)])] };
}
const workspaces = (id: string, signal: AbortSignal) => crewNextGenApi(id).getWorkspaces(signal);
const alwaysOn = (id: string, signal: AbortSignal) => crewNextGenApi(id).getAlwaysOn(signal);
const reality = (id: string, signal: AbortSignal) => crewNextGenApi(id).getReality(signal);
const maintenance = (id: string, signal: AbortSignal) => crewNextGenApi(id).getMaintenance(signal);
const projectDecisions = (id: string, signal: AbortSignal) => futuresApi(id).listDecisions(signal);

export function ActivityRecords({ projectId, onOpenDestination, onOpenerReady }: {
  projectId: string;
  onOpenDestination?: (destination: RecordDestination) => void;
  onOpenerReady?: (destination: RecordDestination, button: HTMLButtonElement) => void;
}): JSX.Element {
  const api = crewNextGenApi(projectId);
  const briefing = useRecord<CrewReturnBriefing>(projectId, getBriefing);
  useEffect(() => subscribeBriefingChanged(projectId, briefing.retry), [projectId, briefing.retry]);
  const continuity = useRecord<ContinuityRecord>(projectId, loadContinuity);
  const workspace = useRecord<CrewWorkspacesState>(projectId, workspaces);
  const always = useRecord<AlwaysOnState>(projectId, alwaysOn);
  const compare = useRecord<CrewRealityProject>(projectId, reality);
  const health = useRecord<CrewMaintenanceState>(projectId, maintenance);
  const [activeFutureTool, setActiveFutureTool] = useState<"immunity" | "rehearsal" | "intent" | null>(null);
  const openerReveal = useRevealTracker();
  useEffect(() => { setActiveFutureTool(null); }, [projectId]);
  useLayoutEffect(() => { openerReveal.clear(); }, [projectId, openerReveal]);
  const handleOpenerReady = useCallback((destination: RecordDestination, button: HTMLButtonElement) => {
    const beforeActive = document.activeElement;
    onOpenerReady?.(destination, button);
    if (beforeActive !== button && document.activeElement === button) {
      openerReveal.arm(button, false);
    }
  }, [onOpenerReady, openerReveal]);
  const allSettled = [briefing, continuity, workspace, always, compare, health].every((view) => Boolean(view.data) || view.error);
  useLayoutEffect(() => {
    openerReveal.reveal(allSettled);
  }, [
    openerReveal,
    allSettled,
    briefing.data, briefing.error,
    continuity.data, continuity.error,
    workspace.data, workspace.error,
    always.data, always.error,
    compare.data, compare.error,
    health.data, health.error,
  ]);
  const opener = (destination: RecordDestination) => ({
    onClick: () => onOpenDestination?.(destination),
    ref: (button: HTMLButtonElement | null) => { if (button) handleOpenerReady(destination, button); },
  });
  return (
    <>
    <section className="cng-records" aria-label="Project records">
      <div className="cng-records-head"><span>Project records</span></div>
      <div className="cng-receipts" role="list">
        <RecordSlot onReady={handleOpenerReady} view={briefing} id="while-away" label="While you were away" render={(data, view) => {
          const approvals = (data.pausedRoutineReceipts ?? []).filter((receipt) => receipt.status === "paused_for_approval" && data.routines.some((routine) => routine.id === receipt.routineId)).length;
          const blockers = data.unresolvedBlockers.length;
          const regressions = data.discoveredRegressions.length;
          const challenged = data.decisionsNeedingAttention.length;
          const parts = [blockers ? `${blockers} ${blockers === 1 ? "blocker" : "blockers"}` : null, challenged ? `${challenged} challenged ${challenged === 1 ? "decision" : "decisions"}` : null, approvals ? `${approvals} approval${approvals === 1 ? "" : "s"} needed` : null].filter(Boolean);
          const extra = [data.pausedCheckpoints, data.discoveredRegressions, data.verifiedOutcomes, data.recommendedNextActions].map((items, index) => items.length ? `${items.length} ${["paused checkpoint", "regression", "verified outcome", "next action"][index]}${items.length === 1 ? "" : "s"}` : null).filter(Boolean);
          const empty = !hasBriefingContent(data), summary = empty ? "No updates yet." : (parts.length ? parts : extra).join(" · ");
          const urgent = blockers > 0 || regressions > 0;
          const tone = empty ? "good" : urgent ? "bad" : "wait";
          const mark = empty ? "✓" : urgent ? "!" : "•";
          return <Receipt id="while-away" label="While you were away" tone={tone} mark={mark} state={empty ? "empty" : "ready"} summary={summary} writeError={view.writeError} onRetry={view.retry}
            actions={<button type="button" className="cng-rec-act primary" aria-label="Review while you were away" {...opener("while-away")}>Review</button>} />;
        }} />
        <RecordSlot onReady={handleOpenerReady} view={continuity} id="continuity" label="Continuity" render={(state, view) => {
          const paused = state.checkpoints.find((checkpoint) => checkpoint.status === "paused_for_owner");
          const holds = state.activeHolds.filter((hold) => !hold.clearedAt);
          const mode = state.policies[0]?.mode === "authorized_fallback" ? "Authorized fallback" : "Strict — keeps selected model";
          const summary = paused ? paused.interruptionReason ?? paused.objective : holds.length ? `${holds.length} active provider ${holds.length === 1 ? "hold" : "holds"}` : "No paused checkpoints";
          const alert = Boolean(paused || holds.length);
          const tone = !alert ? "good" : holds.length && !paused ? "bad" : "wait";
          const mark = !alert ? "✓" : paused ? "⏸" : "!";
          return <Receipt id="continuity" label="Continuity" tone={tone} mark={mark} state={alert ? "ready" : "empty"} summary={summary} meta={paused ? `${mode} · Pause for owner` : mode} writeError={view.writeError} onRetry={view.retry}
            actions={<>{paused ? <button type="button" className="cng-rec-act primary" disabled={view.busy} onClick={() => void view.write(() => api.resumeCheckpoint(paused.id), "Could not resume checkpoint.", { apply: (result, current) => applyCheckpointResult(result, paused.id, "resumed", current) })}>Resume</button> : null}
              <button type="button" className="cng-rec-act" aria-label="Open Continuity detail" {...opener("continuity")}>Open</button></>} />;
        }} />
        <RecordSlot onReady={handleOpenerReady} view={workspace} id="workspace" label="Workspace access" render={(state, view) => {
          const count = state.workspaces.filter((ws) => ws.status !== "torn_down").length;
          const grants = state.grants.filter((grant) => !grant.revokedAt);
          const takeover = state.takeovers.some((status) => status.active);
          const empty = count === 0 && grants.length === 0;
          const scopes = [...new Set(grants.map((grant) => grant.scope))].map((scope) => `${SCOPE_LABELS[scope]} granted`);
          const summary = empty ? "No active workspaces or grants" : `${count} ${count === 1 ? "workspace" : "workspaces"} · ${grants.length} ${grants.length === 1 ? "grant" : "grants"} · ${takeover ? "owner in control" : "browser control idle"}`;
          return <Receipt id="workspace" label="Workspace access" tone={empty ? "good" : takeover ? "wait" : "blue"} mark={empty ? "✓" : takeover ? "•" : "↻"} state={empty ? "empty" : "ready"} summary={summary} meta={empty || scopes.length === 0 ? undefined : scopes.join(" · ")} writeError={view.writeError} onRetry={view.retry}
            actions={<button type="button" className="cng-rec-act" aria-label="Open workspace access detail" {...opener("workspace")}>Open</button>} />;
        }} />
        <RecordSlot onReady={handleOpenerReady} view={always} id="always-on" label="Always-On" render={(state, view) => {
          const openObservations = state.observations.filter((observation) => observation.status === "open");
          const first = openObservations[0];
          const leases = state.runnerLeases.length;
          const leaseCount = `${leases} ${leases === 1 ? "active runner" : "active runners"}`;
          const summary = view.writing && first
            ? `${OBSERVATION_KIND_LABELS[first.kind]} open · ${leaseCount}`
            : `${openObservations.length} open ${openObservations.length === 1 ? "observation" : "observations"} · ${leaseCount}`;
          const urgent = first?.kind === "ci_failure" || first?.kind === "perf_regression";
          const tone = !first ? "good" : urgent ? "bad" : "blue";
          const mark = !first ? "✓" : urgent ? "!" : "●";
          return <Receipt id="always-on" label="Always-On" tone={tone} mark={mark} state={view.writing ? "busy" : first ? "ready" : "empty"} summary={summary} meta={first ? `${OBSERVATION_KIND_LABELS[first.kind]} at ${first.revision}` : undefined} writeError={view.writeError} onRetry={view.retry}
            actions={<><button type="button" className="cng-rec-act" disabled={view.busy || !first} onClick={() => { if (first) void view.write(() => api.dismissObservation(first.id), "Could not dismiss observation."); }}>{view.writing ? "Dismissing…" : "Dismiss"}</button>
              <button type="button" className="cng-rec-act" aria-label="Open Always-On detail" {...opener("always-on")}>Open</button></>} />;
        }} />
        <RecordSlot onReady={handleOpenerReady} view={compare} id="compare" label="Compare evidence" render={(data, view) => {
          const run = data.runs[0];
          const candidateCount = run ? `${run.candidates.length} ${run.candidates.length === 1 ? "candidate" : "candidates"}` : "";
          const outcome = !run ? { tone: "good" as const, mark: "✓", state: "empty", summary: "No comparisons yet." }
            : run.status === "no_winner" || run.status === "inconclusive" ? { tone: "wait" as const, mark: "?", state: "ready", summary: "No winner · Inconclusive" }
            : run.status === "cancelled" ? { tone: "muted" as const, mark: "↻", state: "ready", summary: "Comparison cancelled" }
            : run.status === "proposed" ? { tone: "wait" as const, mark: "•", state: "queued", summary: "Comparison queued · Waiting for measurements" }
            : run.status === "running" ? { tone: "blue" as const, mark: "↻", state: "running", summary: `Comparison running · ${candidateCount}` }
            : { tone: "blue" as const, mark: "↻", state: "ready", summary: "Comparison complete · Owner decision required" };
          const running = run?.status === "running";
          const meta = run ? `${running ? "" : `${candidateCount} · `}Base ${run.baseRevision}` : undefined;
          return <Receipt id="compare" label="Compare evidence" {...outcome} summary={outcome.summary} meta={meta} writeError={view.writeError} onRetry={view.retry}
            actions={<button type="button" className="cng-rec-act" aria-label="Open compare evidence detail" {...opener("compare")}>Open</button>} />;
        }} />
        <RecordSlot onReady={handleOpenerReady} view={health} id="feature-health" label="Feature health" render={(state, view) => {
          const features = state.features;
          const atRisk = features.filter((feature) => feature.healthState === "at_risk").length;
          const invalidated = features.filter((feature) => feature.healthState === "invalidated").length;
          const restored = features.filter((feature) => feature.healthState === "restored").length;
          const verified = features.filter((feature) => feature.healthState === "verified").length;
          const paused = features.some((feature) => !feature.watcherEnabled);
          const decisions = features.reduce((sum, feature) => sum + feature.boundDecisionIds.length, 0);
          const checks = features.reduce((sum, feature) => sum + feature.boundCheckIds.length, 0);
          const parts = [atRisk ? `${atRisk} at risk` : null, invalidated ? `${invalidated} invalidated` : null, restored ? `${restored} restored` : null].filter(Boolean);
          const empty = features.length === 0;
          const summary = empty ? "No maintained features registered for this project yet." : paused ? "Watcher paused · Evidence preserved" : parts.length > 0 ? parts.join(" · ") : `${verified} verified`;
          const meta = empty ? undefined : paused ? `${decisions} bound ${decisions === 1 ? "decision" : "decisions"} · ${checks} ${checks === 1 ? "check" : "checks"}` : "Watcher on";
          const tone = empty ? "good" : invalidated > 0 ? "bad" : paused || atRisk > 0 ? "wait" : "good";
          const mark = tone === "good" ? "✓" : tone === "bad" ? "!" : "◐";
          return <Receipt id="feature-health" label="Feature health" tone={tone} mark={mark} state={empty ? "empty" : paused ? "paused" : "ready"} summary={summary} meta={meta} writeError={view.writeError} onRetry={view.retry}
            actions={<button type="button" className="cng-rec-act" aria-label="Open feature health detail" {...opener("feature-health")}>Open</button>} />;
        }} />
      </div>
    </section>
    <section className="ef-launcher" aria-label="Engineering futures">
      <div className="ef-launcher-bar">
        <span className="ef-launcher-label">Engineering futures</span>
        <button type="button" className="cng-rec-act" aria-pressed={activeFutureTool === "immunity"}
          onClick={() => setActiveFutureTool((cur) => (cur === "immunity" ? null : "immunity"))}>Bug immunity</button>
        <button type="button" className="cng-rec-act" aria-pressed={activeFutureTool === "rehearsal"}
          onClick={() => setActiveFutureTool((cur) => (cur === "rehearsal" ? null : "rehearsal"))}>Upgrade rehearsal</button>
        <button type="button" className="cng-rec-act" aria-pressed={activeFutureTool === "intent"}
          onClick={() => setActiveFutureTool((cur) => (cur === "intent" ? null : "intent"))}>Intent debugger</button>
      </div>
      {activeFutureTool === "immunity" ? <BugImmunityPanel projectId={projectId} /> : null}
      {activeFutureTool === "rehearsal" ? <FutureStateRehearsalPanel projectId={projectId} /> : null}
      {activeFutureTool === "intent" ? <IntentDebuggerPanel projectId={projectId} /> : null}
    </section>
    </>
  );
}

function DestinationRecord<T extends { projectId: string }>({ projectId, load, name, retryFallbackRef, onSettled, children }: {
  projectId: string; load: (project: string, signal: AbortSignal) => Promise<T>; name: string;
  retryFallbackRef?: RefObject<HTMLElement | null>;
  onSettled?: () => void;
  children: (data: T, write: Write<T>, busy: boolean) => ReactNode;
}): JSX.Element {
  const { data, error, writeError, busy, write, retry } = useRecord<T>(projectId, load);
  const errorRetryRef = useRef<HTMLButtonElement>(null);
  const writeRetryRef = useRef<HTMLButtonElement>(null);
  const settled = Boolean(data) || error;
  useLayoutEffect(() => {
    if (settled) onSettled?.();
  }, [settled, projectId, onSettled]);
  const retryWithFocus = (button: HTMLButtonElement | null) => {
    const hadFocus = button !== null && document.activeElement === button;
    retry();
    if (hadFocus) retryFallbackRef?.current?.focus({ preventScroll: true });
  };
  if (error) {
    return <div className="cng-dest-error" role="alert">Could not refresh {name}. <button ref={errorRetryRef} type="button" className="cng-rec-act" onClick={() => retryWithFocus(errorRetryRef.current)}>Retry</button></div>;
  }
  if (!data) return <p role="status" className="cng-dest-loading">Loading…</p>;
  return (
    <>
      {writeError !== null ? <p className="cng-dest-error" role="alert">{writeError || `Could not update ${name}.`} <button ref={writeRetryRef} type="button" className="cng-rec-act" onClick={() => retryWithFocus(writeRetryRef.current)}>Retry</button></p> : null}
      {children(data, write, busy)}
    </>
  );
}

function BoundDecisionView({
  projectId,
  feature,
  onSettled,
}: {
  projectId: string;
  feature: CrewFeatureHealth;
  onSettled?: () => void;
}): JSX.Element {
  const api = futuresApi(projectId);
  const [showIntentDebugger, setShowIntentDebugger] = useState(false);
  const uniqueIds = [...new Set(feature.boundDecisionIds)];
  const label = uniqueIds.length === 1 ? "Bound decision" : "Bound decisions";
  return (
    <DestinationRecord<CrewDecisionProject> projectId={projectId} load={projectDecisions} name="bound decisions" onSettled={onSettled}>
      {(data, write, busy) => {
        const boundIds = new Set(uniqueIds);
        const active = data.decisions.filter((decision) => !decision.deletedAt && boundIds.has(decision.id));
        const foundIds = new Set(active.map((decision) => decision.id));
        const missingIds = uniqueIds.filter((id) => !foundIds.has(id));
        return (
          <div className="cng-section" aria-label={`${label} for ${feature.title}`}>
            <p className="cng-muted">
              Bound to <strong>{feature.title}</strong>
            </p>
            {active.length > 0 ? (
              <ProjectDecisions
                decisions={active}
                busy={busy}
                onSupersede={(decisionId, body) => write(() => api.supersedeDecision(decisionId, body))}
                onDelete={(decisionId) => { void write(() => api.deleteDecision(decisionId)); }}
              />
            ) : (
              <div className="cng-card cng-card-surface" role="status">
                <p className="cng-body">No active decision record matches this feature.</p>
                <p className="cng-muted">
                  Bound IDs: <span className="cng-mono">{uniqueIds.join(", ")}</span>
                </p>
              </div>
            )}
            {active.length > 0 && missingIds.length > 0 ? (
              <p className="cng-muted" role="status">
                Unavailable bound {missingIds.length === 1 ? "decision" : "decisions"}:{" "}
                <span className="cng-mono">{missingIds.join(", ")}</span>
              </p>
            ) : null}
            {active.length > 0 ? (
              <div className="cng-actions">
                <button type="button" className="cng-btn" aria-expanded={showIntentDebugger}
                  onClick={() => setShowIntentDebugger((v) => !v)}>
                  Debug intent
                </button>
              </div>
            ) : null}
            {showIntentDebugger && active[0] ? (
              <IntentDebuggerPanel key={active[0].id} projectId={projectId} decisionId={active[0].id} decisionTitle={active[0].title} />
            ) : null}
          </div>
        );
      }}
    </DestinationRecord>
  );
}

export function RecordDestination({ projectId, destination, proofRows = [], runRows = [], onBack, onBriefingChanged }: {
  projectId: string; destination: RecordDestination; proofRows?: readonly ProofRow[]; runRows?: readonly ActivityRunRow[]; onBack: () => void; onBriefingChanged?: () => void;
}): JSX.Element {
  const api = crewNextGenApi(projectId);
  const title = DESTINATION_TITLES[destination];
  const sectionRef = useRef<HTMLElement>(null);
  const back = useRef<HTMLButtonElement>(null);
  const decisionBack = useRef<HTMLButtonElement>(null);
  const [viewingFeature, setViewingFeature] = useState<CrewFeatureHealth | null>(null);
  const returningFeatureId = useRef<string | null>(null);
  const wasViewing = useRef(false);
  const activeFeature = destination === "feature-health" && viewingFeature?.projectId === projectId ? viewingFeature : null;
  const boundLabel = activeFeature && new Set(activeFeature.boundDecisionIds).size === 1 ? "Bound decision" : "Bound decisions";
  const isLostFocus = (el: Element | null) => el === null || el === document.body || el === document.documentElement;
  const backReveal = useRevealTracker();
  const handleDestinationSettled = useCallback(() => {
    backReveal.reveal(true);
  }, [backReveal]);
  const restoreDecisionButton = (featureId: string, button: HTMLButtonElement) => {
    if (returningFeatureId.current !== featureId) return;
    returningFeatureId.current = null;
    const active = document.activeElement;
    if (!isLostFocus(active) && !sectionRef.current?.contains(active)) return;
    button.focus({ preventScroll: true });
    button.scrollIntoView?.({ block: "nearest" });
    revealFocusedElement(button);
  };
  useEffect(() => {
    setViewingFeature(null);
    returningFeatureId.current = null;
  }, [projectId, destination]);
  useLayoutEffect(() => {
    backReveal.clear();
  }, [projectId, destination, backReveal]);
  useLayoutEffect(() => {
    if (activeFeature) {
      wasViewing.current = true;
      decisionBack.current?.focus({ preventScroll: true });
      backReveal.arm(decisionBack.current, false);
      return;
    }
    if (returningFeatureId.current) {
      returningFeatureId.current = null;
      wasViewing.current = false;
      back.current?.focus({ preventScroll: true });
      backReveal.arm(back.current, true);
      return;
    }
    if (wasViewing.current) {
      wasViewing.current = false;
      if (isLostFocus(document.activeElement)) {
        back.current?.focus({ preventScroll: true });
        backReveal.arm(back.current, true);
      }
    }
  }, [activeFeature, backReveal]);
  useLayoutEffect(() => {
    back.current?.focus({ preventScroll: true });
    backReveal.arm(back.current, false);
  }, [backReveal, projectId, destination]);
  return (
    <section ref={sectionRef} className="cng-dest" aria-label={activeFeature ? `${boundLabel} for ${activeFeature.title}` : `${title} record`}>
      <div className="cng-dest-head">
        {activeFeature ? (
          <>
            <button
              ref={decisionBack}
              type="button"
              className="cng-dest-back"
              aria-label="Back to Feature health"
              onClick={() => {
                const active = document.activeElement;
                const inside = isLostFocus(active) || active === decisionBack.current || Boolean(sectionRef.current?.contains(active));
                returningFeatureId.current = inside ? activeFeature.id : null;
                setViewingFeature(null);
              }}
            >
              ← Feature health
            </button>
            <h2 className="cng-dest-title">{boundLabel}</h2>
          </>
        ) : (
          <>
            <button ref={back} type="button" className="cng-dest-back" aria-label="Back to Activity" onClick={onBack}>← Activity</button>
            <h2 className="cng-dest-title">{title}</h2>
          </>
        )}
      </div>
      {destination === "while-away" ? (
        <ProjectReturnBriefing
          projectId={projectId}
          proofRows={proofRows}
          runRows={runRows}
          outcomeDigestFetcher={fetchOutcomeDigest}
          maintenanceFetcher={maintenance}
          onBriefingChanged={onBriefingChanged}
          onSettled={handleDestinationSettled}
        />
      )
        : destination === "continuity" ? (
          <DestinationRecord projectId={projectId} load={loadContinuity} name="continuity" onSettled={handleDestinationSettled}>
            {(state, write, busy) => <ContinuityCard state={state} bots={state.botIds} disabled={busy}
              onSelectMode={(mode, policy, selectedBot) => write(async () => {
                const botId = selectedBot ?? await resolveFallbackBotId(projectId, policy);
                await api.setFallbackPolicy({ botId, mode, orderedTargets: policy?.orderedTargets ?? [], requireCapabilityParity: policy?.requireCapabilityParity ?? true });
              }, "Could not save fallback policy.")}
              onResumeCheckpoint={(checkpoint) => write(
                () => api.resumeCheckpoint(checkpoint.id),
                "Could not resume checkpoint.",
                { apply: (result, current) => applyCheckpointResult(result, checkpoint.id, "resumed", current) },
              )}
              onAbandonCheckpoint={(checkpoint) => write(
                () => api.abandonCheckpoint(checkpoint.id),
                "Could not abandon checkpoint.",
                { throwOnError: true, apply: (result, current) => applyCheckpointResult(result, checkpoint.id, "abandoned", current) },
              )}
              onClearHold={(hold) => write(() => api.clearProviderHold(hold.id), "Could not clear provider hold.")} />}
          </DestinationRecord>
        ) : destination === "workspace" ? (
          <DestinationRecord projectId={projectId} load={workspaces} name="workspace access" onSettled={handleDestinationSettled}>
            {(state, write, busy) => <WorkspacesRecord projectId={projectId} state={state} write={write} busy={busy} />}
          </DestinationRecord>
        ) : destination === "always-on" ? (
          <DestinationRecord projectId={projectId} load={alwaysOn} name="always-on" onSettled={handleDestinationSettled}>
            {(state, write, busy) => <AlwaysOnCard state={state} disabled={busy} onDismissObservation={(observation) => write(() => api.dismissObservation(observation.id), "Could not dismiss observation.")} />}
          </DestinationRecord>
        ) : destination === "compare" ? (
          <DestinationRecord projectId={projectId} load={reality} name="compare evidence" retryFallbackRef={back} onSettled={handleDestinationSettled}>
            {(data, write, busy) => <RealityRecords projectId={projectId} data={data} write={write} busy={busy} />}
          </DestinationRecord>
        ) : (
          <DestinationRecord projectId={projectId} load={maintenance} name="feature health" onSettled={handleDestinationSettled}>
            {(state, write, busy) => activeFeature ? (
              <BoundDecisionView projectId={projectId} feature={activeFeature} onSettled={handleDestinationSettled} />
            ) : (
              <FeatureHealthCard state={state} disabled={busy}
                onToggleWatcher={(feature, enabled) => write(() => api.setFeatureWatcher(feature.id, { enabled }), "Could not update watcher.")}
                onToggleAllWatchers={(enabled) => write(() => api.setAllFeatureWatchers({ enabled }), "Could not update watchers.")}
                onRegisterFeature={(input) => write(() => api.registerFeatureHealth(input), "Could not register feature.")}
                onProposeRepair={(feature) => write(() => api.requestFeatureRepair(feature.id, feature.verifiedRevision ? { revision: feature.verifiedRevision } : {}), "Could not request repair.")}
                onViewDecision={(feature) => setViewingFeature(feature)}
                onMaintenanceChanged={() => void write(() => Promise.resolve())}
                onDecisionButtonReady={restoreDecisionButton} />
            )}
          </DestinationRecord>
        )}
    </section>
  );
}
