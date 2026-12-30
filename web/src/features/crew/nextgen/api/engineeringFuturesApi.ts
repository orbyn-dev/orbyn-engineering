import { request } from "../../../../api/client";
import type { AutonomousMaintenancePolicy } from "../../../../generated/AutonomousMaintenancePolicy";
import type { AutonomousTriggerOutcome } from "../../../../generated/AutonomousTriggerOutcome";
import type { AutonomousTriggerRequest } from "../../../../generated/AutonomousTriggerRequest";
import type { FutureStateRehearsalRequest } from "../../../../generated/FutureStateRehearsalRequest";
import type { FutureStateRehearsalResponse } from "../../../../generated/FutureStateRehearsalResponse";
import type { ImmunityEvaluationReport } from "../../../../generated/ImmunityEvaluationReport";
import type { ImmunityEvaluationRequest } from "../../../../generated/ImmunityEvaluationRequest";
import type { ImmunityProjectView } from "../../../../generated/ImmunityProjectView";
import type { ImmunityRuleDecisionRequest } from "../../../../generated/ImmunityRuleDecisionRequest";
import type { ImmunityRuleRecord } from "../../../../generated/ImmunityRuleRecord";
import type { IntentDebugReport } from "../../../../generated/IntentDebugReport";
import type { IntentDebugRequest } from "../../../../generated/IntentDebugRequest";
import type { RealityComplexityReport } from "../../../../generated/RealityComplexityReport";
import type { RealityComplexityRequest } from "../../../../generated/RealityComplexityRequest";
import type { SetMaintenancePolicyRequest } from "../../../../generated/SetMaintenancePolicyRequest";
import type { TimeMachineReplayRequest } from "../../../../generated/TimeMachineReplayRequest";
import type { TimeMachineReplayResponse } from "../../../../generated/TimeMachineReplayResponse";
import { validatePathSegment } from "../api";

function projectBase(projectId: string): string {
  return `/api/crew/projects/${validatePathSegment(projectId)}`;
}

// Autonomous Maintenance (#6040)
export function setAutonomousPolicy(
  projectId: string,
  body: SetMaintenancePolicyRequest,
): Promise<AutonomousMaintenancePolicy> {
  return request<AutonomousMaintenancePolicy>("PUT", `${projectBase(projectId)}/maintenance/policy`, body);
}

export function pauseAutonomousMaintenance(
  projectId: string,
  paused = true,
  jobKey?: string,
): Promise<AutonomousMaintenancePolicy> {
  return request<AutonomousMaintenancePolicy>("POST", `${projectBase(projectId)}/maintenance/pause`, jobKey === undefined ? { paused } : { paused, jobKey });
}

export function revokeAutonomousMaintenance(projectId: string, jobKey?: string): Promise<AutonomousMaintenancePolicy> {
  const path = `${projectBase(projectId)}/maintenance/revoke`;
  return jobKey === undefined ? request<AutonomousMaintenancePolicy>("POST", path)
    : request<AutonomousMaintenancePolicy>("POST", path, { jobKey });
}

export function triggerAutonomousMaintenance(
  projectId: string,
  body: AutonomousTriggerRequest,
): Promise<AutonomousTriggerOutcome> {
  return request<AutonomousTriggerOutcome>("POST", `${projectBase(projectId)}/maintenance/trigger`, body);
}

// Bug Immunity (#6028)
export function getBugImmunity(projectId: string, signal?: AbortSignal): Promise<ImmunityProjectView> {
  return request<ImmunityProjectView>(
    "GET",
    `${projectBase(projectId)}/counterexamples/immunity`,
    undefined,
    signal,
  );
}

export function decideImmunityRule(
  projectId: string,
  ruleId: string,
  body: ImmunityRuleDecisionRequest,
): Promise<ImmunityRuleRecord> {
  const id = validatePathSegment(ruleId);
  return request<ImmunityRuleRecord>(
    "POST",
    `${projectBase(projectId)}/counterexamples/immunity/rules/${id}/decide`,
    body,
  );
}

export function evaluateBugImmunity(
  projectId: string,
  body: ImmunityEvaluationRequest,
): Promise<ImmunityEvaluationReport> {
  return request<ImmunityEvaluationReport>(
    "POST",
    `${projectBase(projectId)}/counterexamples/immunity/evaluate`,
    body,
  );
}

// Future State Simulator (#6030)
export function runFutureStateRehearsal(
  projectId: string,
  body: FutureStateRehearsalRequest,
  signal?: AbortSignal,
): Promise<FutureStateRehearsalResponse> {
  return request<FutureStateRehearsalResponse>(
    "POST",
    `${projectBase(projectId)}/futures/rehearsal`,
    body,
    signal,
  );
}

// Architectural Intent Debugger (#6032)
export function runIntentDebug(
  projectId: string,
  decisionId: string,
  body: Partial<IntentDebugRequest> = {},
): Promise<IntentDebugReport> {
  const id = validatePathSegment(decisionId);
  return request<IntentDebugReport>(
    "POST",
    `${projectBase(projectId)}/decisions/${id}/intent-debug`,
    body,
  );
}

// Autonomous Complexity Reduction (#6034)
export function evaluateRealityComplexity(
  projectId: string,
  runId: string,
  body: RealityComplexityRequest,
): Promise<RealityComplexityReport> {
  const id = validatePathSegment(runId);
  return request<RealityComplexityReport>(
    "POST",
    `${projectBase(projectId)}/reality/${id}/complexity`,
    body,
  );
}

// Engineering Time Machine (#6036)
export function runTimeMachineReplay(
  projectId: string,
  body: TimeMachineReplayRequest,
  signal?: AbortSignal,
): Promise<TimeMachineReplayResponse> {
  return request<TimeMachineReplayResponse>(
    "POST",
    `${projectBase(projectId)}/time-machine/replay`,
    body,
    signal,
  );
}

export function engineeringFuturesApi(projectId: string) {
  validatePathSegment(projectId);
  return {
    setAutonomousPolicy: (body: SetMaintenancePolicyRequest) => setAutonomousPolicy(projectId, body),
    pauseAutonomousMaintenance: (paused?: boolean) => pauseAutonomousMaintenance(projectId, paused),
    revokeAutonomousMaintenance: () => revokeAutonomousMaintenance(projectId),
    triggerAutonomousMaintenance: (body: AutonomousTriggerRequest) =>
      triggerAutonomousMaintenance(projectId, body),
    getBugImmunity: (signal?: AbortSignal) => getBugImmunity(projectId, signal),
    decideImmunityRule: (ruleId: string, body: ImmunityRuleDecisionRequest) =>
      decideImmunityRule(projectId, ruleId, body),
    evaluateBugImmunity: (body: ImmunityEvaluationRequest) => evaluateBugImmunity(projectId, body),
    runFutureStateRehearsal: (body: FutureStateRehearsalRequest) => runFutureStateRehearsal(projectId, body),
    runIntentDebug: (decisionId: string, body: Partial<IntentDebugRequest> = {}) =>
      runIntentDebug(projectId, decisionId, body),
    evaluateRealityComplexity: (runId: string, body: RealityComplexityRequest) =>
      evaluateRealityComplexity(projectId, runId, body),
    runTimeMachineReplay: (body: TimeMachineReplayRequest) => runTimeMachineReplay(projectId, body),
  };
}
