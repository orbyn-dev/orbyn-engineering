import { useEffect, useMemo, useState } from "react";
import { ApiFailure } from "../../../../api/client";
// Read the pull request through the shared API module (not the pulls feature) so crew does not gain a
// feature-level import cycle; the feature's api.ts re-exports this same object.
import { pullsApi } from "../../../../api/pulls";
import { flowApi } from "../../flow/live/api";
import type { ActivityItem } from "../crewActivityModel";
import { buildProofRows, type ProofCandidate, type ProofRow } from "./proofRowsModel";

/** At most this many recent finished tasks are read for proof rows (each read is bounded). */
export const MAX_PROOF_CANDIDATES = 4;

const missingRunTasks = new Set<string>();
const missingTaskDetails = new Set<string>();
const missingTaskGates = new Set<string>();
const missingPullDetails = new Set<string>();

/** Clear memoized 404 proof endpoints (for tests). */
export function resetProofRows404Cache(): void {
  missingRunTasks.clear();
  missingTaskDetails.clear();
  missingTaskGates.clear();
  missingPullDetails.clear();
}

function isNotFound(cause: unknown): boolean {
  return cause instanceof ApiFailure && cause.status === 404;
}

export interface ProjectProofRows {
  rows: ProofRow[];
  loading: boolean;
}

/**
 * Bounded proof rows for Activity and Return Briefing. Only existing reads are used: the task's
 * run page + task detail + gates, and the pull request's own current head. No new endpoint, table
 * or ledger. A run with no PR number produces no row; a failed/unread PR head stays Unknown.
 */
export function useProjectProofRows(
  projectId: string | null,
  items: readonly ActivityItem[],
  enabled = true,
): ProjectProofRows {
  const idsKey = useMemo(() => {
    const seen = new Set<string>();
    const ids: string[] = [];
    for (const item of items) {
      if (!item.taskId || item.outcome === "running" || seen.has(item.taskId)) continue;
      seen.add(item.taskId);
      ids.push(item.taskId);
      if (ids.length >= MAX_PROOF_CANDIDATES) break;
    }
    return JSON.stringify(ids);
  }, [items]);
  const [state, setState] = useState<ProjectProofRows>({ rows: [], loading: false });

  useEffect(() => {
    if (!enabled || !projectId || idsKey === "[]") {
      setState({ rows: [], loading: false });
      return;
    }
    const taskIds = JSON.parse(idsKey) as string[];
    const controller = new AbortController();
    const { signal } = controller;
    setState({ rows: [], loading: true });
    void (async () => {
      const found = await Promise.all(taskIds.map(async (taskId): Promise<ProofCandidate | null> => {
        const taskKey = `${projectId}:${taskId}`;
        if (missingRunTasks.has(taskKey)) return null;
        try {
          const run = await flowApi.run(taskId, signal);
          const pullNumber = run.pull?.number;
          if (typeof pullNumber !== "number" || !Number.isInteger(pullNumber) || pullNumber <= 0) return null;
          const pullKey = `${projectId}:${pullNumber}`;
          const [detail, gates, pull] = await Promise.all([
            missingTaskDetails.has(taskKey)
              ? Promise.resolve(null)
              : flowApi.task(taskId, signal).catch((cause) => {
                  if (isNotFound(cause)) missingTaskDetails.add(taskKey);
                  return null;
                }),
            missingTaskGates.has(taskKey)
              ? Promise.resolve(null)
              : flowApi.gates(taskId, signal).catch((cause) => {
                  if (isNotFound(cause)) missingTaskGates.add(taskKey);
                  return null;
                }),
            missingPullDetails.has(pullKey)
              ? Promise.resolve(null)
              : pullsApi.detail(projectId, pullNumber, signal).catch((cause) => {
                  if (isNotFound(cause)) missingPullDetails.add(pullKey);
                  return null;
                }),
          ]);
          if (!detail || signal.aborted) return null;
          return { run, detail, gates: gates ?? null, currentHead: pull?.head_sha ?? null };
        } catch (cause) {
          if (isNotFound(cause)) missingRunTasks.add(taskKey);
          return null;
        }
      }));
      if (signal.aborted) return;
      setState({ rows: buildProofRows(projectId, found.filter((one): one is ProofCandidate => one !== null)), loading: false });
    })();
    return () => controller.abort();
  }, [enabled, projectId, idsKey]);

  return state;
}
