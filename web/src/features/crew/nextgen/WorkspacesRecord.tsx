import { useEffect, useRef, useState, type JSX } from "react";
import type { CrewWorkspacesState } from "../../../generated/CrewWorkspacesState";
import type { CreateRoleGrantRequest } from "../../../generated/CreateRoleGrantRequest";
import { createRoleGrant, heartbeatWorkspaceControl, releaseWorkspaceControl, revokeRoleGrant, takeWorkspaceControl, teardownWorkspace } from "./api";
import { WorkspacesCard } from "./WorkspacesCard";
export const TAKEOVER_HEARTBEAT_MS = 20_000;
export const TAKEOVER_VIEWER_ID = "person";
const storageKey = (projectId: string) => "orbyn.crew.takeover." + projectId;
function loadLeases(projectId: string): Record<string, string> {
  try { return JSON.parse(window.sessionStorage.getItem(storageKey(projectId)) ?? "{}") as Record<string, string>; } catch { return {}; }
}
type Write = (action: () => Promise<unknown>) => Promise<boolean>;
export interface TakeoverController { take(workspaceId: string): Promise<void>; release(workspaceId: string): Promise<void>; teardown(workspaceId: string): Promise<void>; }
export function useWorkspaceTakeover(projectId: string, enabled = true): TakeoverController {
  const [leases, setLeases] = useState<Record<string, string>>(() => (enabled ? loadLeases(projectId) : {}));
  const leasesRef = useRef(leases);
  leasesRef.current = leases;
  useEffect(() => {
    if (!enabled) return;
    try { if (Object.keys(leases).length === 0) window.sessionStorage.removeItem(storageKey(projectId)); else window.sessionStorage.setItem(storageKey(projectId), JSON.stringify(leases)); } catch { /* memory fallback */ }
  }, [enabled, leases, projectId]);
  useEffect(() => {
    if (!enabled) return;
    const entries = Object.entries(leases);
    if (entries.length === 0) return;
    const timer = window.setInterval(() => {
      for (const [workspaceId, leaseId] of entries) {
        void heartbeatWorkspaceControl(projectId, workspaceId, { leaseId }).catch(() => {
          setLeases((current) => current[workspaceId] !== leaseId ? current
            : Object.fromEntries(Object.entries(current).filter(([id]) => id !== workspaceId)));
        });
      }
    }, TAKEOVER_HEARTBEAT_MS);
    return () => window.clearInterval(timer);
  }, [enabled, leases, projectId]);
  useEffect(() => {
    if (!enabled) return;
    setLeases(loadLeases(projectId));
    return () => {
      const current = leasesRef.current; leasesRef.current = {};
      for (const [workspaceId, leaseId] of Object.entries(current)) void releaseWorkspaceControl(projectId, workspaceId, { leaseId }).catch(() => undefined);
      try { window.sessionStorage.removeItem(storageKey(projectId)); } catch { /* best effort */ }
    };
  }, [enabled, projectId]);
  const drop = (workspaceId: string) => setLeases((current) => {
    if (!(workspaceId in current)) return current;
    const next = { ...current }; delete next[workspaceId]; return next;
  });
  return {
    take: async (workspaceId) => { const response = await takeWorkspaceControl(projectId, workspaceId, { viewerId: TAKEOVER_VIEWER_ID }); setLeases((current) => ({ ...current, [workspaceId]: response.leaseId })); },
    release: async (workspaceId) => { const leaseId = leasesRef.current[workspaceId]; await releaseWorkspaceControl(projectId, workspaceId, leaseId ? { leaseId } : undefined); drop(workspaceId); },
    teardown: async (workspaceId) => { await teardownWorkspace(projectId, workspaceId); drop(workspaceId); },
  };
}
export function WorkspacesRecord({ projectId, state, write, busy, takeover }: { projectId: string; state: CrewWorkspacesState; write: Write; busy: boolean; takeover?: TakeoverController; }): JSX.Element {
  const local = useWorkspaceTakeover(projectId, takeover === undefined);
  const control = takeover ?? local;
  return (
    <WorkspacesCard state={state} disabled={busy}
      onRevokeGrant={(grant) => { void write(() => revokeRoleGrant(projectId, grant.id)); }}
      onCreateGrant={(request: CreateRoleGrantRequest) => write(() => createRoleGrant(projectId, request))}
      onTakeControl={(workspaceId) => { void write(() => control.take(workspaceId)); }}
      onReleaseControl={(workspaceId) => { void write(() => control.release(workspaceId)); }}
      onTeardownWorkspace={(workspace) => { void write(() => control.teardown(workspace.id)); }}
    />
  );
}
