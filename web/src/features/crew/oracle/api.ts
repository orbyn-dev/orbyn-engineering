// The five Independent oracle routes: three Local reads and two Person-only writes.
// Nothing is sent on load beyond the read; writes run only on a person's explicit click.
import { ApiFailure, request } from "../../../api/client";
import type { OracleReportResponse } from "../../../generated/OracleReportResponse";
import type { OracleRun } from "../../../generated/OracleRun";
import type { OracleSettingsInput } from "../../../generated/OracleSettingsInput";
import type { OracleState } from "../../../generated/OracleState";
import type { OracleTaskReport } from "../../../generated/OracleTaskReport";
import { validTaskId } from "../writes/api";

const projectQuery = (project: string) => `project=${encodeURIComponent(project)}`;

export const oracleApi = {
  state: (project: string, signal?: AbortSignal) =>
    request<OracleState>("GET", `/api/crew/oracle?${projectQuery(project)}`, undefined, signal),

  report: (project: string, days: 30 | 60 | 90 = 60, signal?: AbortSignal) =>
    request<OracleReportResponse>("GET", `/api/crew/oracle/report?${projectQuery(project)}&days=${days}`, undefined, signal),

  taskReport: (taskId: string, signal?: AbortSignal): Promise<OracleTaskReport> => {
    if (!validTaskId(taskId)) return Promise.reject(new ApiFailure("invalid", "That task’s id is not valid.", 0));
    return request<OracleTaskReport>("GET", `/api/crew/oracle/tasks/${encodeURIComponent(taskId)}`, undefined, signal);
  },

  /** Person-only write: saves opt-in settings (default Off), runner choice, and merge gating. */
  saveSettings: (input: OracleSettingsInput) =>
    request<OracleState>("POST", "/api/crew/oracle/settings", input),

  /** Person-only write: triggers a read-only oracle check on a passed task's candidate commit. */
  runTask: (taskId: string): Promise<OracleRun> => {
    if (!validTaskId(taskId)) return Promise.reject(new ApiFailure("invalid", "That task’s id is not valid.", 0));
    return request<OracleRun>("POST", `/api/crew/oracle/tasks/${encodeURIComponent(taskId)}/run`, {});
  },
};
