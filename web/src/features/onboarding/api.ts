// The one door this feature uses to reach the API client. Named operations and
// hooks live here; no file in the feature calls the transport directly.
import { request } from "../../api/client";
import type { EngineInstalls } from "../../generated/EngineInstalls";
import type { HistoryScan } from "../../generated/HistoryScan";
import type { HistorySessionImported } from "../../generated/HistorySessionImported";

export { readPreferences, queryPreferences, updatePreferences } from "../../api/preferences";
export { api } from "../../api/client";

/** The saved Claude and Codex conversations on this computer, as the service reads them. */
export function scanHistory(signal?: AbortSignal) {
  return request<HistoryScan>("GET", "/api/history/sessions", undefined, signal);
}

/** Bring one saved conversation in as a thread in its trusted project. */
export function importHistorySession(engine: string, sessionId: string) {
  return request<HistorySessionImported>("POST", "/api/history/import", { engine, session_id: sessionId });
}

/** The vendor's own install page for an engine that is not installed, as the installer keeps it. */
export function engineInstalls(engineId: string, signal?: AbortSignal) {
  return request<EngineInstalls>("GET", `/api/engines/${encodeURIComponent(engineId)}/installs`, undefined, signal);
}
