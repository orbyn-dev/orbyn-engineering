import { request } from "../../../api/client";
import type { AssignRepairRequest } from "../../../generated/AssignRepairRequest";
import type { ComparisonDecideRequest } from "../../../generated/ComparisonDecideRequest";
import type { ComparisonStart } from "../../../generated/ComparisonStart";
import type { CounterexampleComparisonView } from "../../../generated/CounterexampleComparisonView";
import type { CounterexampleFinding } from "../../../generated/CounterexampleFinding";
import type { CounterexampleProject } from "../../../generated/CounterexampleProject";
import type { CounterexampleRun } from "../../../generated/CounterexampleRun";
import type { CounterexampleScenario } from "../../../generated/CounterexampleScenario";
import type { FindingDecision } from "../../../generated/FindingDecision";
import type { FindingVerdict } from "../../../generated/FindingVerdict";
import type { ScenarioDecision } from "../../../generated/ScenarioDecision";
import type { ScenarioDraft } from "../../../generated/ScenarioDraft";
import type { ScenarioRevise } from "../../../generated/ScenarioRevise";
import type { ScenarioRunStart } from "../../../generated/ScenarioRunStart";

/** One path segment: no traversal, no slash, encoded once. */
function segment(id: string): string {
  if (!id || id === "." || id === ".." || /[/\\]/.test(id)) {
    throw new Error("Invalid Counterexamples identifier.");
  }
  return encodeURIComponent(id);
}

/** Thin client for the Counterexamples routes: local reads and Person writes. */
export function counterexamplesApi(projectId: string) {
  const project = segment(projectId);
  const base = `/api/crew/projects/${project}/counterexamples`;
  const scenarioPath = (id: string) => `${base}/scenarios/${segment(id)}`;
  const runPath = (id: string) => `${base}/runs/${segment(id)}`;
  const findingPath = (id: string) => `${base}/findings/${segment(id)}`;
  const comparisonPath = (id: string) => `${base}/comparisons/${segment(id)}`;
  return {
    list: (signal?: AbortSignal) => request<CounterexampleProject>("GET", base, undefined, signal),
    scenario: (id: string, version?: number, signal?: AbortSignal) =>
      request<CounterexampleScenario>("GET", `${scenarioPath(id)}${version === undefined ? "" : `?version=${version}`}`, undefined, signal),
    createScenario: (body: ScenarioDraft) =>
      request<CounterexampleScenario>("POST", `${base}/scenarios`, body),
    reviseScenario: (id: string, body: ScenarioRevise) =>
      request<CounterexampleScenario>("POST", `${scenarioPath(id)}/revise`, body),
    acceptScenario: (id: string, body: ScenarioDecision) =>
      request<CounterexampleScenario>("POST", `${scenarioPath(id)}/accept`, body),
    retireScenario: (id: string, body: ScenarioDecision) =>
      request<CounterexampleScenario>("POST", `${scenarioPath(id)}/retire`, body),
    startRun: (id: string, body: ScenarioRunStart) =>
      request<CounterexampleRun>("POST", `${scenarioPath(id)}/run`, body),
    run: (id: string, signal?: AbortSignal) => request<CounterexampleRun>("GET", runPath(id), undefined, signal),
    cancelRun: (id: string) => request<CounterexampleRun>("POST", `${runPath(id)}/cancel`),
    finding: (id: string, signal?: AbortSignal) =>
      request<CounterexampleFinding>("GET", findingPath(id), undefined, signal),
    assignRepair: (id: string, body: AssignRepairRequest) =>
      request<CounterexampleFinding>("POST", `${findingPath(id)}/assign`, body),
    verifyFinding: (id: string, body: FindingVerdict) =>
      request<CounterexampleFinding>("POST", `${findingPath(id)}/verify`, body),
    dismissFinding: (id: string, body: FindingDecision) =>
      request<CounterexampleFinding>("POST", `${findingPath(id)}/dismiss`, body),
    compareStart: (body: ComparisonStart) =>
      request<CounterexampleComparisonView>("POST", `${base}/comparisons`, body),
    comparison: (id: string, signal?: AbortSignal) =>
      request<CounterexampleComparisonView>("GET", comparisonPath(id), undefined, signal),
    cancelComparison: (id: string) =>
      request<CounterexampleComparisonView>("POST", `${comparisonPath(id)}/cancel`),
    decideComparison: (id: string, body: ComparisonDecideRequest) =>
      request<CounterexampleComparisonView>("POST", `${comparisonPath(id)}/decide`, body),
  };
}
