import { useEffect, useState, type JSX, type ReactNode } from "react";
import { ChevronRight } from "lucide-react";
import { crewNextGenApi } from "./api";
import { ContinuityCard } from "./ContinuityCard";
import { FeatureHealthCard } from "./FeatureHealthCard";
import { RealityCompareCard } from "./RealityCompareCard";
import { WorkspacesCard } from "./WorkspacesCard";
import "./nextgen.css";

type Write = (action: () => Promise<unknown>) => void;

export function RecordSection<T extends { projectId: string }>({
  title, projectId, load, children,
}: {
  title: string;
  projectId: string;
  load: (project: string, signal: AbortSignal) => Promise<T>;
  children: (data: T, write: Write, busy: boolean) => ReactNode;
}): JSX.Element {
  const [open, setOpen] = useState(false);
  const [data, setData] = useState<T | null>(null);
  const [version, setVersion] = useState(0);
  const [error, setError] = useState(false);
  const [pending, setPending] = useState(0);
  useEffect(() => {
    if (!open || pending) return;
    const controller = new AbortController();
    void load(projectId, controller.signal).then((value) => {
      if (controller.signal.aborted) return;
      if (value.projectId !== projectId) throw new Error("Wrong project");
      setData(value);
    }).catch(() => {
      if (!controller.signal.aborted) setError(true);
    });
    return () => controller.abort();
  }, [open, projectId, version, load, pending]);

  const write: Write = (action) => {
    setPending((count) => count + 1);
    void action().catch(() => setError(true)).finally(() => {
      setPending((count) => count - 1);
    });
  };

  return (
    <details className="cng-record" onToggle={(event) => {
      setOpen(event.currentTarget.open);
      setData(null);
      setError(false);
    }}>
      <summary className="cng-record-summary">
        <ChevronRight size={14} className="cng-record-chevron" aria-hidden="true" />
        <span>{title}</span>
      </summary>
      {open && (
        <div className="cng-record-body">
          {error ? (
            <div role="alert">
              Could not refresh {title.toLowerCase()}.{" "}
              <button type="button" onClick={() => {
                setError(false);
                setVersion((v) => v + 1);
              }}>Retry</button>
            </div>
          ) : data?.projectId === projectId ? children(data, write, pending > 0) : <p role="status">Loading…</p>}
        </div>
      )}
    </details>
  );
}

const continuity = (id: string, signal: AbortSignal) => crewNextGenApi(id).getContinuity(signal);
const workspaces = (id: string, signal: AbortSignal) => crewNextGenApi(id).getWorkspaces(signal);
const reality = (id: string, signal: AbortSignal) => crewNextGenApi(id).getReality(signal);
const maintenance = (id: string, signal: AbortSignal) => crewNextGenApi(id).getMaintenance(signal);

// Keep the Activity list mounted and fetch each project record only when opened.
export function ActivityRecords({ projectId }: { projectId: string }): JSX.Element {
  const api = crewNextGenApi(projectId);
  return (
    <section className="cng-records" aria-label="Crew records">
      <RecordSection title="Continuity" projectId={projectId} load={continuity}>
        {(state, write, busy) => <ContinuityCard state={state} disabled={busy}
          onResumeCheckpoint={(c) => write(() => api.resumeCheckpoint(c.id))}
          onAbandonCheckpoint={(c) => write(() => api.abandonCheckpoint(c.id))}
          onClearHold={(hold) => write(() => api.clearProviderHold(hold.id))} />}
      </RecordSection>
      <RecordSection title="Workspace access" projectId={projectId} load={workspaces}>
        {(state, write, busy) => <WorkspacesCard state={state} disabled={busy}
          onRevokeGrant={(grant) => write(() => api.revokeRoleGrant(grant.id))} />}
      </RecordSection>
      <RecordSection title="Compare evidence" projectId={projectId} load={reality}>
        {(data, write, busy) => data.runs.length ? data.runs.map((run) => (
          <RealityCompareCard key={run.id} run={run} disabled={busy}
            onCancelRun={run.status === "running" || run.status === "proposed"
              ? () => write(() => api.cancelRealityRun(run.id)) : undefined} />
        )) : <p>No comparisons yet.</p>}
      </RecordSection>
      <RecordSection title="Feature health" projectId={projectId} load={maintenance}>
        {(state, write, busy) => <FeatureHealthCard state={state} disabled={busy}
          onToggleWatcher={(feature, enabled) => write(() => api.setFeatureWatcher(feature.id, { enabled }))} />}
      </RecordSection>
    </section>
  );
}
