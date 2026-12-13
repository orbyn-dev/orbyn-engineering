import { request } from "../../../api/client";
import type { FuturesDecision } from "../../../generated/FuturesDecision";
import type { FuturesExperiment } from "../../../generated/FuturesExperiment";
import type { FuturesPreview } from "../../../generated/FuturesPreview";
import type { FuturesProject } from "../../../generated/FuturesProject";
import type { FuturesSettings } from "../../../generated/FuturesSettings";
import type { FuturesStart } from "../../../generated/FuturesStart";

function segment(id: string): string {
  if (!id || id === "." || id === ".." || /[/\\]/.test(id)) throw new Error("Invalid Futures identifier.");
  return encodeURIComponent(id);
}

export function futuresApi(projectId: string) {
  const base = `/api/crew/projects/${segment(projectId)}/futures`;
  const path = (id: string) => `${base}/${segment(id)}`;
  return {
    list: (signal?: AbortSignal) => request<FuturesProject>("GET", base, undefined, signal),
    configure: (enabled: boolean) => request<FuturesProject>("PUT", base, { enabled } satisfies FuturesSettings),
    preview: (body: FuturesPreview) => request<FuturesExperiment>("POST", `${base}/preview`, body),
    inspect: (id: string) => request<FuturesExperiment>("GET", path(id)),
    start: (record: FuturesExperiment) => request<FuturesExperiment>("POST", `${path(record.id)}/start`,
      { digest: record.digest } satisfies FuturesStart),
    decide: (id: string, body: FuturesDecision) => request<FuturesExperiment>("POST", `${path(id)}/decide`, body),
    cancel: (id: string) => request<FuturesExperiment>("POST", `${path(id)}/cancel`),
    remove: (id: string) => request<null>("DELETE", path(id)),
  };
}
