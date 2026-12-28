import { readFamily } from "../../family";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { findSubagentForCall } from "../../../product/timeline/subagent";
import type { BackgroundWorkTarget } from "./backgroundWorkModel";

type WorkerTarget = Extract<BackgroundWorkTarget, { kind: "subagent" }>;

/** Engine ids and transcript paths alone do not establish an accessible Orbyn child. */
export async function resolveWorker(
  parentId: string,
  projectId: string,
  target: WorkerTarget,
  signal: AbortSignal,
): Promise<string | null> {
  const childId = target.agentThreadId;
  const callId = target.parentToolCallId ?? target.subagentId;
  if (!parentId || !projectId || !childId || childId === parentId || !callId) return null;
  const matches = () => {
    const agent = findSubagentForCall(useThreadLogs.getState().logs[parentId]?.subagents, callId);
    return agent?.id === target.subagentId && agent.agentThreadId === childId;
  };
  if (!matches()) return null;
  const family = await readFamily(parentId, signal).catch(() => null);
  if (signal.aborted || family?.thread_id !== parentId || !matches()) return null;
  const parent = family.threads.find((row) => row.id === parentId);
  const child = family.threads.find((row) => row.id === childId);
  if (parent?.project_id !== projectId || parent.project_removed || child?.project_id !== projectId ||
      child.project_removed || child.lifecycle?.parent_thread_id !== parentId || child.lifecycle.relation !== "subagent") {
    return null;
  }
  return childId;
}
