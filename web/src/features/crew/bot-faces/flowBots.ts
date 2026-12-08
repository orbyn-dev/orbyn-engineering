import type { FlowCrewRow } from "../../../generated/FlowCrewRow";
import { useConnection } from "../../../product/state/connection";
import { flowApi } from "../flow/live/api";

/**
 * Preview-gated safe reader for Flow crews. Never requests `/api/crew/flow/crews`
 * when `crewPreview` is off, and catches 404 or network errors cleanly to return `[]`.
 */
export async function readCrewFlowCrewsSafe(signal?: AbortSignal): Promise<FlowCrewRow[]> {
  if (!useConnection.getState().crewPreview) return [];
  try {
    return await flowApi.crews(signal);
  } catch {
    return [];
  }
}
