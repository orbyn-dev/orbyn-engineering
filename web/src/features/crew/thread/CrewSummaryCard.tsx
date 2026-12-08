import { Check, ChevronDown, ChevronRight, Clock, Loader2, Minus, X } from "lucide-react";
import { useEffect, useState } from "react";
import type { Thread } from "../../../api/types";
import type { FlowMap } from "../../../generated/FlowMap";
import type { FlowRunPage } from "../../../generated/FlowRunPage";
import type { FlowTaskDetail } from "../../../generated/FlowTaskDetail";
import type { FlowTaskList } from "../../../generated/FlowTaskList";
import { useAsync } from "../../../lib/useAsync";
import { useNow } from "../../../lib/useNow";
import { navigate, routeHref } from "../../../product/state/route";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { flowApi } from "../flow/live/api";
import { useCrewFlag } from "../flow/live/useCrewFlag";
import { mapApi } from "../map/api";
import { buildCrewSummaryModel, hasCrewToolCall, isActiveTask, pickPrimaryTask, type CrewSummaryWorker } from "./crewSummary";
import "./crewSummary.css";

const REFRESH_MS = 30_000;

function abortIfCancelled(signal: AbortSignal, error: unknown): void {
  if (signal.aborted) {
    throw error instanceof DOMException ? error : new DOMException("Aborted", "AbortError");
  }
}

async function readMap(crewId: string, signal: AbortSignal): Promise<FlowMap | null> {
  try {
    return await mapApi.map(crewId, signal);
  } catch (error) {
    abortIfCancelled(signal, error);
    return null;
  }
}

async function readTaskDetail(taskId: string, signal: AbortSignal): Promise<FlowTaskDetail | null> {
  try {
    return await flowApi.task(taskId, signal);
  } catch (error) {
    abortIfCancelled(signal, error);
    return null;
  }
}

async function readRunPage(taskId: string, signal: AbortSignal): Promise<FlowRunPage | null> {
  try {
    return await flowApi.run(taskId, signal);
  } catch (error) {
    abortIfCancelled(signal, error);
    return null;
  }
}

function WorkerGlyph({ kind }: { kind: CrewSummaryWorker["kind"] }) {
  switch (kind) {
    case "passed":
      return <span className="crew-sum-w-icon"><Check size={13} aria-hidden /></span>;
    case "running":
      return <span className="crew-sum-w-icon"><Loader2 size={13} className="spin" aria-hidden /></span>;
    case "quiet":
      return <span className="crew-sum-w-icon"><Clock size={13} aria-hidden /></span>;
    case "needs_you":
      return <span className="crew-sum-w-icon"><span className="crew-sum-dot-amber" aria-hidden /></span>;
    case "failed":
      return <span className="crew-sum-w-icon err"><X size={13} aria-hidden /></span>;
    case "stopped":
      return <span className="crew-sum-w-icon"><Minus size={13} aria-hidden /></span>;
  }
}

/**
 * Compact collapsed/expanded Crew summary card at the top of a crew-run thread
 * (Engineer Designs: summary-crew-collapsed, summary-crew-expanded).
 * Reads existing Flow endpoints only while Crew Preview is on; renders nothing on non-crew threads.
 */
export function CrewSummaryCard({
  thread,
  initialExpanded = false,
  staged = false,
}: {
  thread: Thread;
  initialExpanded?: boolean;
  staged?: boolean;
}) {
  const crewPreview = useCrewFlag();
  const isSubagent = thread.lifecycle?.relation === "subagent";
  const logItems = useThreadLogs((state) => state.logs[thread.id]?.items);
  const crewToolsSeen = hasCrewToolCall(logItems);
  const [expanded, setExpanded] = useState(initialExpanded);

  useEffect(() => {
    setExpanded(initialExpanded);
  }, [thread.id, initialExpanded]);

  const listState = useAsync<FlowTaskList | null>(
    `crew-summary-tasks:${thread.id}:${crewPreview}`,
    async (signal) => {
      if (!crewPreview || isSubagent) return null;
      return await flowApi.tasks({ crew: thread.id, filter: "all", q: "", engine: null, offset: 0 }, signal);
    },
    { enabled: crewPreview && !isSubagent, keep: true },
  );

  const tasks = listState.data?.tasks ?? [];
  const hasTasks = tasks.length > 0;
  const shouldRender = crewPreview && !isSubagent && (hasTasks || crewToolsSeen);

  const primaryTask = pickPrimaryTask(tasks);

  const extraState = useAsync<{ map: FlowMap | null; detail: FlowTaskDetail | null; runPage: FlowRunPage | null } | null>(
    `crew-summary-extra:${thread.id}:${primaryTask?.id ?? ""}:${primaryTask?.state ?? ""}`,
    async (signal) => {
      if (!crewPreview || !primaryTask) return null;
      const [map, detail, runPage] = await Promise.all([
        readMap(thread.id, signal),
        readTaskDetail(primaryTask.id, signal),
        readRunPage(primaryTask.id, signal),
      ]);
      return { map, detail, runPage };
    },
    { enabled: crewPreview && !isSubagent && primaryTask !== null, keep: true },
  );

  const hasRunning = tasks.some(isActiveTask);
  const { refreshQuietly: refreshTasksQuietly } = listState;
  const { refreshQuietly: refreshExtraQuietly } = extraState;

  useEffect(() => {
    if (!shouldRender || !hasRunning) return;
    const timer = setInterval(() => {
      if (document.visibilityState === "hidden") return;
      void refreshTasksQuietly();
      void refreshExtraQuietly();
    }, REFRESH_MS);
    return () => clearInterval(timer);
  }, [shouldRender, hasRunning, refreshTasksQuietly, refreshExtraQuietly]);

  const nowMs = useNow(shouldRender && hasRunning);

  if (!shouldRender) return null;

  const model = buildCrewSummaryModel({
    tasks,
    mapNodes: extraState.data?.map?.nodes ?? [],
    mapEdges: extraState.data?.map?.edges ?? [],
    detail: extraState.data?.detail ?? null,
    runPage: extraState.data?.runPage ?? null,
    nowMs,
  });

  const crewTarget = model.primaryTaskId ? { name: "crew" as const, tab: "activity" as const, task: model.primaryTaskId } : { name: "crew" as const, tab: "activity" as const };
  const crewHref = routeHref(crewTarget);
  const openCrewLink = (
    <a
      className="btn btn-secondary btn-small"
      href={crewHref}
      onClick={(event) => {
        event.preventDefault();
        navigate(crewTarget);
      }}
    >
      Open in Crew
    </a>
  );

  if (model.kind === "empty") {
    return (
      <section className={staged ? "crew-sum crew-sum-stage" : "crew-sum"} aria-label="Crew summary" data-state="empty">
        <div className="crew-sum-h">
          <strong className="crew-sum-heading">Crew summary</strong>
          <span className="crew-sum-pill preview">Preview</span>
        </div>
        <p className="crew-sum-note">{model.sentence}</p>
        <div className="crew-sum-actions">{openCrewLink}</div>
      </section>
    );
  }

  return (
    <section
      className={staged ? "crew-sum crew-sum-stage" : "crew-sum"}
      aria-label="Crew summary"
      data-expanded={expanded ? "true" : "false"}
    >
      <div className="crew-sum-h">
        <strong className="crew-sum-heading">Crew summary</strong>
        <span className="crew-sum-pill preview">Preview</span>
        <span className="crew-sum-title" title={model.taskTitle}>{model.taskTitle}</span>
        <span className="crew-sum-meta">
          <span className={`crew-sum-pill ${model.status.tone}`}>{model.status.label}</span>
          {model.elapsed ? <span className="crew-sum-elapsed">{model.elapsed}</span> : null}
          <button
            type="button"
            className="icon-btn crew-sum-toggle"
            aria-expanded={expanded}
            aria-label={expanded ? "Collapse" : "Expand"}
            onClick={() => setExpanded((open) => !open)}
          >
            {expanded ? <ChevronDown size={14} aria-hidden /> : <ChevronRight size={14} aria-hidden />}
          </button>
        </span>
      </div>

      {expanded ? (
        <p className="crew-sum-note">Workers run as you, with your machine’s permissions.</p>
      ) : null}

      <p className="crew-sum-sentence">
        {model.tasksSentence}
        {model.failedSentenceCount > 0 ? (
          <>
            {" · "}
            <span className="crew-sum-fail">{model.failedSentenceCount} failed</span>
          </>
        ) : null}
        {model.tailSentence ? ` · ${model.tailSentence}` : null}
      </p>

      {expanded ? (
        <>
          <div className="crew-sum-stages" role="list" aria-label="Stage progress">
            {model.stages.map((stage) => (
              <span key={stage.stage} role="listitem" className={`crew-sum-stage-chip ${stage.tone}`}>
                {stage.name}: {stage.text}
              </span>
            ))}
          </div>

          <div className="crew-sum-workers" role="list" aria-label="Crew workers">
            {model.workers.map((worker) => (
              <div key={worker.id} role="listitem" className="crew-sum-w">
                <WorkerGlyph kind={worker.kind} />
                <span className="crew-sum-w-name">
                  <span className="crew-sum-w-engine">{worker.engine}</span>{" "}
                  <span className="crew-sum-muted">· {worker.taskName}</span>
                </span>
                <span className="crew-sum-w-state">
                  {worker.kind === "failed" ? (
                    <span className="crew-sum-fail">{worker.stateText}</span>
                  ) : (
                    worker.stateText
                  )}
                  {worker.detailText ? ` · ${worker.detailText}` : ""}
                </span>
              </div>
            ))}
          </div>

          {model.lanes.length > 0 ? (
            <div className="crew-sum-section">
              <span className="crew-sum-cap">Reviewer lanes</span>
              <div className="crew-sum-lanes" role="list" aria-label="Reviewer lanes">
                {model.lanes.map((lane) => (
                  <span key={lane.lane} role="listitem" className="crew-sum-lane">
                    <strong>{lane.lane}</strong>
                    {lane.engine ? <span className="crew-sum-muted">{lane.engine}</span> : null}
                    <span>· {lane.stateText}</span>
                  </span>
                ))}
              </div>
            </div>
          ) : null}

          {model.failures.length > 0 ? (
            <div className="crew-sum-section">
              <span className="crew-sum-cap">What failed</span>
              {model.failures.map((line, index) => (
                <div key={`${index}:${line}`} className="crew-sum-step">
                  <X size={13} aria-hidden />
                  <span>{line}</span>
                </div>
              ))}
            </div>
          ) : null}

          {model.notVerified.length > 0 ? (
            <div className="crew-sum-section">
              <span className="crew-sum-cap">Not verified</span>
              {model.notVerified.map((line, index) => (
                <div key={`${index}:${line}`} className="crew-sum-step">
                  <Minus size={13} aria-hidden />
                  <span>{line}</span>
                </div>
              ))}
            </div>
          ) : null}

          <div className="crew-sum-actions">{openCrewLink}</div>
        </>
      ) : null}
    </section>
  );
}
