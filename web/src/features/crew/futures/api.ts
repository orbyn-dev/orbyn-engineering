import { request } from "../../../api/client";
import type { AttachDecisionEvidenceRequest } from "../../../generated/AttachDecisionEvidenceRequest";
import type { CrewDecision } from "../../../generated/CrewDecision";
import type { CrewDecisionProject } from "../../../generated/CrewDecisionProject";
import type { FuturesDecision } from "../../../generated/FuturesDecision";
import type { FuturesExperiment } from "../../../generated/FuturesExperiment";
import type { FuturesPreview } from "../../../generated/FuturesPreview";
import type { FuturesProject } from "../../../generated/FuturesProject";
import type { FuturesStart } from "../../../generated/FuturesStart";
import type { RecordDecisionRequest } from "../../../generated/RecordDecisionRequest";
import type { SupersedeDecisionRequest } from "../../../generated/SupersedeDecisionRequest";

function segment(id: string): string {
  if (!id || id === "." || id === ".." || /[/\\]/.test(id)) throw new Error("Invalid Futures identifier.");
  return encodeURIComponent(id);
}

export function futuresApi(projectId: string) {
  const project = segment(projectId);
  const base = `/api/crew/projects/${project}/futures`;
  const path = (id: string) => `${base}/${segment(id)}`;
  const decisionsBase = `/api/crew/projects/${project}/decisions`;
  const decisionPath = (decisionId: string) => `${decisionsBase}/${segment(decisionId)}`;
  return {
    list: (signal?: AbortSignal) => request<FuturesProject>("GET", base, undefined, signal),
    preview: (body: FuturesPreview) => request<FuturesExperiment>("POST", `${base}/preview`, body),
    inspect: (id: string) => request<FuturesExperiment>("GET", path(id)),
    start: (record: FuturesExperiment) => request<FuturesExperiment>("POST", `${path(record.id)}/start`,
      { digest: record.digest } satisfies FuturesStart),
    decide: (id: string, body: FuturesDecision) => request<FuturesExperiment>("POST", `${path(id)}/decide`, body),
    cancel: (id: string) => request<FuturesExperiment>("POST", `${path(id)}/cancel`),
    remove: (id: string) => request<null>("DELETE", path(id)),
    listDecisions: (signal?: AbortSignal) => request<CrewDecisionProject>("GET", decisionsBase, undefined, signal),
    recordDecision: (body: RecordDecisionRequest) => request<CrewDecision>("POST", decisionsBase, body),
    supersedeDecision: (decisionId: string, body: SupersedeDecisionRequest) =>
      request<CrewDecision>("POST", `${decisionPath(decisionId)}/supersede`, body),
    attachDecisionEvidence: (decisionId: string, body: AttachDecisionEvidenceRequest) =>
      request<CrewDecision>("POST", `${decisionPath(decisionId)}/evidence`, body),
    deleteDecision: (decisionId: string) => request<null>("DELETE", decisionPath(decisionId)),
  };
}
