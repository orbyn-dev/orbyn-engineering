import { useAsync } from "../../../../lib/useAsync";
import { oracleApi } from "../api";

/** One project's independent oracle settings and tool readiness (read-only). */
export const useOracleState = (project: string) =>
  useAsync(`crew-oracle:${project}`, (signal) => oracleApi.state(project, signal));

/** One project's independent oracle report over `days` (30, 60, or 90). */
export const useOracleReport = (project: string, days: 30 | 60 | 90) =>
  useAsync(`crew-oracle-report:${project}:${days}`, (signal) => oracleApi.report(project, days, signal));

/** One task's independent oracle runs (read-only). */
export const useOracleTaskReport = (taskId: string | null) =>
  useAsync(
    `crew-oracle-task:${taskId ?? ""}`,
    (signal) => oracleApi.taskReport(taskId ?? "", signal),
    { enabled: Boolean(taskId) },
  );
