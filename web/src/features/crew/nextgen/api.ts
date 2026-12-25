import { request } from "../../../api/client";
import type { AlwaysOnObservation } from "../../../generated/AlwaysOnObservation";
import type { AlwaysOnState } from "../../../generated/AlwaysOnState";
import type { ApproveRoutineRequest } from "../../../generated/ApproveRoutineRequest";
import type { BindRealityComparisonRequest } from "../../../generated/BindRealityComparisonRequest";
import type { BrowserTakeoverStatus } from "../../../generated/BrowserTakeoverStatus";
import type { CreateRoleGrantRequest } from "../../../generated/CreateRoleGrantRequest";
import type { CreateRoutineChainRequest } from "../../../generated/CreateRoutineChainRequest";
import type { CrewContinuityState } from "../../../generated/CrewContinuityState";
import type { CrewFallbackPolicy } from "../../../generated/CrewFallbackPolicy";
import type { CrewFeatureHealth } from "../../../generated/CrewFeatureHealth";
import type { CrewMaintenanceState } from "../../../generated/CrewMaintenanceState";
import type { CrewProviderHold } from "../../../generated/CrewProviderHold";
import type { CrewRealityProject } from "../../../generated/CrewRealityProject";
import type { CrewRealityRun } from "../../../generated/CrewRealityRun";
import type { CrewReturnBriefing } from "../../../generated/CrewReturnBriefing";
import type { CrewRoleGrant } from "../../../generated/CrewRoleGrant";
import type { CrewRoleWorkspace } from "../../../generated/CrewRoleWorkspace";
import type { CrewRoutineChain } from "../../../generated/CrewRoutineChain";
import type { CrewRoutineReceipt } from "../../../generated/CrewRoutineReceipt";
import type { CrewWorkerCheckpoint } from "../../../generated/CrewWorkerCheckpoint";
import type { CrewWorkspacesState } from "../../../generated/CrewWorkspacesState";
import type { ImportRealityMeasurementsRequest } from "../../../generated/ImportRealityMeasurementsRequest";
import type { LinkRoutineChainRequest } from "../../../generated/LinkRoutineChainRequest";
import type { RealityBindingSummary } from "../../../generated/RealityBindingSummary";
import type { RepairFeatureRequest } from "../../../generated/RepairFeatureRequest";
import type { RepairProposalDecision } from "../../../generated/RepairProposalDecision";
import type { RegisterFeatureHealthRequest } from "../../../generated/RegisterFeatureHealthRequest";
import type { ReleaseControlRequest } from "../../../generated/ReleaseControlRequest";
import type { SetFallbackPolicyRequest } from "../../../generated/SetFallbackPolicyRequest";
import type { SetFeatureWatcherRequest } from "../../../generated/SetFeatureWatcherRequest";
import type { StartRealityRunRequest } from "../../../generated/StartRealityRunRequest";
import type { TakeControlRequest } from "../../../generated/TakeControlRequest";
import type { TakeControlResponse } from "../../../generated/TakeControlResponse";

export function validatePathSegment(id: string): string {
  if (!id || id === "." || id === ".." || id.includes("..") || /[/\\%]/.test(id)) {
    throw new Error("Invalid Crew Next-Gen path segment.");
  }
  return encodeURIComponent(id);
}

function projectBase(projectId: string): string {
  return `/api/crew/projects/${validatePathSegment(projectId)}`;
}

// Phase 2: Continuity & Authorized Fallback
export function getContinuity(projectId: string, signal?: AbortSignal): Promise<CrewContinuityState> {
  return request<CrewContinuityState>("GET", `${projectBase(projectId)}/continuity`, undefined, signal);
}

export function setFallbackPolicy(projectId: string, body: SetFallbackPolicyRequest): Promise<CrewFallbackPolicy> {
  return request<CrewFallbackPolicy>("POST", `${projectBase(projectId)}/continuity/policy`, body);
}

export function resumeCheckpoint(projectId: string, checkpointId: string): Promise<CrewWorkerCheckpoint> {
  const id = validatePathSegment(checkpointId);
  return request<CrewWorkerCheckpoint>("POST", `${projectBase(projectId)}/continuity/checkpoints/${id}/resume`);
}

export function abandonCheckpoint(projectId: string, checkpointId: string): Promise<CrewWorkerCheckpoint> {
  const id = validatePathSegment(checkpointId);
  return request<CrewWorkerCheckpoint>("POST", `${projectBase(projectId)}/continuity/checkpoints/${id}/abandon`);
}

export function clearProviderHold(projectId: string, holdId: string): Promise<CrewProviderHold> {
  const id = validatePathSegment(holdId);
  return request<CrewProviderHold>("DELETE", `${projectBase(projectId)}/continuity/holds/${id}`);
}

// Phase 3: Always-On Observations
export function getAlwaysOn(projectId: string, signal?: AbortSignal): Promise<AlwaysOnState> {
  return request<AlwaysOnState>("GET", `${projectBase(projectId)}/always-on`, undefined, signal);
}

export function dismissObservation(projectId: string, obsId: string): Promise<AlwaysOnObservation> {
  const id = validatePathSegment(obsId);
  return request<AlwaysOnObservation>("POST", `${projectBase(projectId)}/always-on/observations/${id}/dismiss`);
}

// Phase 4: Role-Scoped Workspaces, Expiring Grants & Live Browser Takeover
export function getWorkspaces(projectId: string, signal?: AbortSignal): Promise<CrewWorkspacesState> {
  return request<CrewWorkspacesState>("GET", `${projectBase(projectId)}/workspaces`, undefined, signal);
}

export function createRoleGrant(projectId: string, body: CreateRoleGrantRequest): Promise<CrewRoleGrant> {
  // ts-rs types u64 as bigint, but JSON carries it as a number.
  return request<CrewRoleGrant>("POST", `${projectBase(projectId)}/workspaces/grants`, {
    ...body,
    ttlSecs: Number(body.ttlSecs),
  });
}

export function revokeRoleGrant(projectId: string, grantId: string): Promise<CrewRoleGrant> {
  const id = validatePathSegment(grantId);
  return request<CrewRoleGrant>("DELETE", `${projectBase(projectId)}/workspaces/grants/${id}`);
}

export function takeWorkspaceControl(
  projectId: string,
  workspaceId: string,
  body: TakeControlRequest,
): Promise<TakeControlResponse> {
  const id = validatePathSegment(workspaceId);
  return request<TakeControlResponse>("POST", `${projectBase(projectId)}/workspaces/${id}/takeover`, body);
}

export function releaseWorkspaceControl(
  projectId: string,
  workspaceId: string,
  body?: ReleaseControlRequest,
): Promise<BrowserTakeoverStatus> {
  const id = validatePathSegment(workspaceId);
  return request<BrowserTakeoverStatus>("DELETE", `${projectBase(projectId)}/workspaces/${id}/takeover`, body);
}
export function heartbeatWorkspaceControl(
  projectId: string,
  workspaceId: string,
  body: ReleaseControlRequest,
): Promise<BrowserTakeoverStatus> {
  const id = validatePathSegment(workspaceId);
  return request<BrowserTakeoverStatus>(
    "POST",
    `${projectBase(projectId)}/workspaces/${id}/takeover/heartbeat`,
    body,
  );
}

export function teardownWorkspace(projectId: string, workspaceId: string): Promise<CrewRoleWorkspace> {
  const id = validatePathSegment(workspaceId);
  return request<CrewRoleWorkspace>("DELETE", `${projectBase(projectId)}/workspaces/${id}`);
}

// Phase 5: Parallel Reality Testing
export function getReality(projectId: string, signal?: AbortSignal): Promise<CrewRealityProject> {
  return request<CrewRealityProject>("GET", `${projectBase(projectId)}/reality`, undefined, signal);
}

export function startRealityRun(projectId: string, body: StartRealityRunRequest): Promise<CrewRealityRun> {
  return request<CrewRealityRun>("POST", `${projectBase(projectId)}/reality`, body);
}

export function getRealityRun(projectId: string, runId: string, signal?: AbortSignal): Promise<CrewRealityRun> {
  const id = validatePathSegment(runId);
  return request<CrewRealityRun>("GET", `${projectBase(projectId)}/reality/${id}`, undefined, signal);
}

export function bindRealityComparison(
  projectId: string,
  runId: string,
  body: BindRealityComparisonRequest,
): Promise<RealityBindingSummary> {
  const id = validatePathSegment(runId);
  return request<RealityBindingSummary>("POST", `${projectBase(projectId)}/reality/${id}/bind`, body);
}

export function importRealityMeasurements(
  projectId: string,
  runId: string,
  body: ImportRealityMeasurementsRequest,
): Promise<CrewRealityRun> {
  const id = validatePathSegment(runId);
  return request<CrewRealityRun>("POST", `${projectBase(projectId)}/reality/${id}/import`, body);
}

export function cancelRealityRun(projectId: string, runId: string): Promise<CrewRealityRun> {
  const id = validatePathSegment(runId);
  return request<CrewRealityRun>("POST", `${projectBase(projectId)}/reality/${id}/cancel`);
}

// Phase 6: Deterministic Return Briefing & Conditional Routines
export function getBriefing(projectId: string, signal?: AbortSignal): Promise<CrewReturnBriefing> {
  return request<CrewReturnBriefing>("GET", `${projectBase(projectId)}/briefing`, undefined, signal);
}

export function createRoutineChain(projectId: string, body: CreateRoutineChainRequest): Promise<CrewRoutineChain> {
  return request<CrewRoutineChain>("POST", `${projectBase(projectId)}/routines`, body);
}

export function deleteRoutineChain(projectId: string, routineId: string): Promise<null> {
  const id = validatePathSegment(routineId);
  return request<null>("DELETE", `${projectBase(projectId)}/routines/${id}`);
}

export function approveRoutineChain(
  projectId: string,
  routineId: string,
  body: ApproveRoutineRequest,
): Promise<CrewRoutineReceipt> {
  const id = validatePathSegment(routineId);
  return request<CrewRoutineReceipt>("POST", `${projectBase(projectId)}/routines/${id}/approve`, body);
}

export function linkRoutineChain(
  projectId: string,
  routineId: string,
  body: LinkRoutineChainRequest,
): Promise<CrewRoutineChain> {
  const id = validatePathSegment(routineId);
  return request<CrewRoutineChain>("POST", `${projectBase(projectId)}/routines/${id}/link`, body);
}

// Phase 7: Continuous Feature Maintenance
export function getMaintenance(projectId: string, signal?: AbortSignal): Promise<CrewMaintenanceState> {
  return request<CrewMaintenanceState>("GET", `${projectBase(projectId)}/maintenance`, undefined, signal);
}

export function registerFeatureHealth(
  projectId: string,
  body: RegisterFeatureHealthRequest,
): Promise<CrewFeatureHealth> {
  return request<CrewFeatureHealth>("POST", `${projectBase(projectId)}/maintenance/features`, body);
}

export function setFeatureWatcher(
  projectId: string,
  featureId: string,
  body: SetFeatureWatcherRequest,
): Promise<CrewFeatureHealth> {
  const id = validatePathSegment(featureId);
  return request<CrewFeatureHealth>("POST", `${projectBase(projectId)}/maintenance/features/${id}/watcher`, body);
}

export function setAllFeatureWatchers(
  projectId: string,
  body: SetFeatureWatcherRequest,
): Promise<CrewMaintenanceState> {
  return request<CrewMaintenanceState>("POST", `${projectBase(projectId)}/maintenance/watcher`, body);
}

export function requestFeatureRepair(
  projectId: string,
  featureId: string,
  body: RepairFeatureRequest,
): Promise<RepairProposalDecision> {
  const id = validatePathSegment(featureId);
  return request<RepairProposalDecision>("POST", `${projectBase(projectId)}/maintenance/features/${id}/repair`, body);
}

export function crewNextGenApi(projectId: string) {
  validatePathSegment(projectId);
  return {
    getContinuity: (signal?: AbortSignal) => getContinuity(projectId, signal),
    setFallbackPolicy: (body: SetFallbackPolicyRequest) => setFallbackPolicy(projectId, body),
    resumeCheckpoint: (checkpointId: string) => resumeCheckpoint(projectId, checkpointId),
    abandonCheckpoint: (checkpointId: string) => abandonCheckpoint(projectId, checkpointId),
    clearProviderHold: (holdId: string) => clearProviderHold(projectId, holdId),
    getAlwaysOn: (signal?: AbortSignal) => getAlwaysOn(projectId, signal),
    dismissObservation: (obsId: string) => dismissObservation(projectId, obsId),
    getWorkspaces: (signal?: AbortSignal) => getWorkspaces(projectId, signal),
    createRoleGrant: (body: CreateRoleGrantRequest) => createRoleGrant(projectId, body),
    revokeRoleGrant: (grantId: string) => revokeRoleGrant(projectId, grantId),
    takeWorkspaceControl: (workspaceId: string, body: TakeControlRequest) =>
      takeWorkspaceControl(projectId, workspaceId, body),
    releaseWorkspaceControl: (workspaceId: string, body?: ReleaseControlRequest) =>
      releaseWorkspaceControl(projectId, workspaceId, body),
    heartbeatWorkspaceControl: (workspaceId: string, body: ReleaseControlRequest) =>
      heartbeatWorkspaceControl(projectId, workspaceId, body),
    teardownWorkspace: (workspaceId: string) => teardownWorkspace(projectId, workspaceId),
    getReality: (signal?: AbortSignal) => getReality(projectId, signal),
    startRealityRun: (body: StartRealityRunRequest) => startRealityRun(projectId, body),
    getRealityRun: (runId: string, signal?: AbortSignal) => getRealityRun(projectId, runId, signal),
    bindRealityComparison: (runId: string, body: BindRealityComparisonRequest) =>
      bindRealityComparison(projectId, runId, body),
    importRealityMeasurements: (runId: string, body: ImportRealityMeasurementsRequest) =>
      importRealityMeasurements(projectId, runId, body),
    cancelRealityRun: (runId: string) => cancelRealityRun(projectId, runId),
    getBriefing: (signal?: AbortSignal) => getBriefing(projectId, signal),
    createRoutineChain: (body: CreateRoutineChainRequest) => createRoutineChain(projectId, body),
    approveRoutineChain: (routineId: string, body: ApproveRoutineRequest) =>
      approveRoutineChain(projectId, routineId, body),
    linkRoutineChain: (routineId: string, body: LinkRoutineChainRequest) =>
      linkRoutineChain(projectId, routineId, body),
    deleteRoutineChain: (routineId: string) => deleteRoutineChain(projectId, routineId),
    getMaintenance: (signal?: AbortSignal) => getMaintenance(projectId, signal),
    registerFeatureHealth: (body: RegisterFeatureHealthRequest) => registerFeatureHealth(projectId, body),
    setFeatureWatcher: (featureId: string, body: SetFeatureWatcherRequest) =>
      setFeatureWatcher(projectId, featureId, body),
    setAllFeatureWatchers: (body: SetFeatureWatcherRequest) => setAllFeatureWatchers(projectId, body),
    requestFeatureRepair: (featureId: string, body: RepairFeatureRequest) =>
      requestFeatureRepair(projectId, featureId, body),
  };
}
