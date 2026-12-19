import { useEffect, useMemo, useState } from "react";
// Read the pull request through the shared API module (not the pulls feature) so crew does not gain a
// feature-level import cycle; the feature's api.ts re-exports this same object.
import { pullsApi } from "../../../../api/pulls";
import type { BotRole } from "../../bot-faces";
import { flowApi } from "../../flow/live/api";
import type { ActivityItem } from "../crewActivityModel";
import { buildProofRows, type ProofCandidate, type ProofRow } from "./proofRowsModel";

/** At most this many recent finished tasks are read for proof rows (each read is bounded). */
export const MAX_PROOF_CANDIDATES = 4;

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
  const rolesKey = useMemo(() => {
    const seen = new Set<string>();
    const list: { taskId: string; botRole: BotRole }[] = [];
    for (const item of items) {
      if (!item.taskId || item.outcome === "running" || seen.has(item.taskId)) continue;
      seen.add(item.taskId);
      list.push({ taskId: item.taskId, botRole: item.botRole });
      if (list.length >= MAX_PROOF_CANDIDATES) break;
    }
    return JSON.stringify(list);
  }, [items]);
  const [state, setState] = useState<ProjectProofRows>({ rows: [], loading: false });

  useEffect(() => {
    if (!enabled || !projectId || rolesKey === "[]") {
      setState({ rows: [], loading: false });
      return;
    }
    const entries = JSON.parse(rolesKey) as { taskId: string; botRole: BotRole }[];
    const controller = new AbortController();
    const { signal } = controller;
    setState({ rows: [], loading: true });
    void (async () => {
      const found = await Promise.all(entries.map(async ({ taskId, botRole }): Promise<ProofCandidate | null> => {
        try {
          const run = await flowApi.run(taskId, signal);
          const pullNumber = run.pull?.number;
          if (typeof pullNumber !== "number" || !Number.isInteger(pullNumber) || pullNumber <= 0) return null;
          const [detail, gates, pull] = await Promise.all([
            flowApi.task(taskId, signal).catch(() => null),
            flowApi.gates(taskId, signal).catch(() => null),
            pullsApi.detail(projectId, pullNumber, signal).catch(() => null),
          ]);
          if (!detail || signal.aborted) return null;
          return { run, detail, gates: gates ?? null, currentHead: pull?.head_sha ?? null, botRole };
        } catch {
          return null;
        }
      }));
      if (signal.aborted) return;
      setState({ rows: buildProofRows(projectId, found.filter((one): one is ProofCandidate => one !== null)), loading: false });
    })();
    return () => controller.abort();
  }, [enabled, projectId, rolesKey]);

  return state;
}
