import { useAsync } from "../../../../lib/useAsync";
import { capacityApi } from "./api";

/** One project's capacity state. A read, never a write; a retry reads again. */
export const useCapacityState = (project: string, enabled = true) =>
  useAsync(`crew-capacity:${project}`, (signal) => capacityApi.state(project, signal), { enabled });

/** One project's review coverage since provenance began. */
export const useCoverage = (project: string) => useAsync(`crew-coverage:${project}`, (signal) => capacityApi.coverage(project, signal));

/** One area's per-file review coverage. */
export const useAreaCoverage = (project: string, area: string, since?: number) =>
  useAsync(
    `crew-coverage-area:${project}:${area}:${since ?? 0}`,
    (signal) => capacityApi.coverageArea(project, area, since, signal),
  );
