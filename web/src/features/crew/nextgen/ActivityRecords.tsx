import { useEffect, useState, type JSX, type ReactNode } from "react";
import { ChevronRight } from "lucide-react";
import { getCrewSettings, getProjectCrewProfile } from "../home/crewChannelApi";
import type { CrewFallbackPolicy } from "../../../generated/CrewFallbackPolicy";
import type { CrewContinuityState } from "../../../generated/CrewContinuityState";
import { AlwaysOnCard } from "./AlwaysOnCard";
import { crewNextGenApi } from "./api";
import { ContinuityCard } from "./ContinuityCard";
import { FeatureHealthCard } from "./FeatureHealthCard";
import { RealityRecords } from "./RealityRecord";
import { WorkspacesRecord, useWorkspaceTakeover } from "./WorkspacesRecord";
import "./nextgen.css";

type Write = (action: () => Promise<unknown>) => Promise<boolean>;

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
      setError(false);
      setData(value);
    }).catch(() => {
      if (!controller.signal.aborted) setError(true);
    });
    return () => controller.abort();
  }, [open, projectId, version, load, pending]);

  const write: Write = (action) => {
    setPending((count) => count + 1);
    return action()
      .then(() => { setError(false); return true; })
      .catch(() => { setError(true); return false; })
      .finally(() => { setPending((count) => count - 1); });
  };

  return (
    <details className="cng-record" onToggle={(event) => {
      if (event.target !== event.currentTarget) return;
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

async function loadContinuity(projectId: string, signal: AbortSignal): Promise<ContinuityRecord> {
  const state = await crewNextGenApi(projectId).getContinuity(signal);
  const roster = await getProjectCrewProfile(projectId, signal)
    .then((profile) => profile.roster.filter((bot) => bot.enabled).map((bot) => bot.id))
    .catch(() => [] as string[]);
  const botIds = [...new Set([...roster, ...state.policies.map((policy) => policy.botId)])];
  return { ...state, botIds };
}
const workspaces = (id: string, signal: AbortSignal) => crewNextGenApi(id).getWorkspaces(signal);
const alwaysOn = (id: string, signal: AbortSignal) => crewNextGenApi(id).getAlwaysOn(signal);
const reality = (id: string, signal: AbortSignal) => crewNextGenApi(id).getReality(signal);
const maintenance = (id: string, signal: AbortSignal) => crewNextGenApi(id).getMaintenance(signal);

// Keep the Activity list mounted and fetch each project record only when opened.
export function ActivityRecords({ projectId }: { projectId: string }): JSX.Element {
  const api = crewNextGenApi(projectId);
  const takeover = useWorkspaceTakeover(projectId);
  return (
    <section className="cng-records" aria-label="Crew records">
      <RecordSection title="Continuity" projectId={projectId} load={loadContinuity}>
        {(state, write, busy) => <ContinuityCard state={state} bots={state.botIds} disabled={busy}
          onSelectMode={(mode, policy, selectedBot) => write(async () => {
            const botId = selectedBot ?? await resolveFallbackBotId(projectId, policy);
            await api.setFallbackPolicy({
              botId,
              mode,
              orderedTargets: policy?.orderedTargets ?? [],
              requireCapabilityParity: policy?.requireCapabilityParity ?? true,
            });
          })}
          onResumeCheckpoint={(c) => write(() => api.resumeCheckpoint(c.id))}
          onAbandonCheckpoint={(c) => write(() => api.abandonCheckpoint(c.id))}
          onClearHold={(hold) => write(() => api.clearProviderHold(hold.id))} />}
      </RecordSection>
      <RecordSection title="Workspace access" projectId={projectId} load={workspaces}>
        {(state, write, busy) => <WorkspacesRecord projectId={projectId} state={state}
          write={write} busy={busy} takeover={takeover} />}
      </RecordSection>
      <RecordSection title="Always-On" projectId={projectId} load={alwaysOn}>
        {(state, write, busy) => <AlwaysOnCard state={state} disabled={busy}
          onDismissObservation={(obs) => write(() => api.dismissObservation(obs.id))} />}
      </RecordSection>
      <RecordSection title="Compare evidence" projectId={projectId} load={reality}>
        {(data, write, busy) => <RealityRecords projectId={projectId} data={data} write={write} busy={busy} />}
      </RecordSection>
      <RecordSection title="Feature health" projectId={projectId} load={maintenance}>
        {(state, write, busy) => <FeatureHealthCard state={state} disabled={busy}
          onToggleWatcher={(feature, enabled) => write(() => api.setFeatureWatcher(feature.id, { enabled }))}
          onToggleAllWatchers={(enabled) => write(() => api.setAllFeatureWatchers({ enabled }))}
          onRegisterFeature={(input) => write(() => api.registerFeatureHealth(input))}
          onProposeRepair={(feature) => write(() => api.requestFeatureRepair(feature.id, feature.verifiedRevision ? { revision: feature.verifiedRevision } : {}))} />}
      </RecordSection>
    </section>
  );
}
