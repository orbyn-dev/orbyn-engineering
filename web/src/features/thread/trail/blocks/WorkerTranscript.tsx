import { useLayoutEffect, useRef, useState } from "react";
import { parseRoute } from "../../../../product/state/route";
import { useWorkspace } from "../../../../product/state/workspace";
import type { SubagentActivity } from "../../../../product/timeline/types";
import { resolveWorker } from "../../background/workerNavigation";
import { openWorkerTranscript } from "../../background/workerReturn";

// A later sibling selection supersedes any pending navigation from this thread.
const pending = new Map<string, AbortController>();

type Props = { parentId: string; callId: string; agent?: SubagentActivity; task: string };

export function WorkerTranscript({ parentId, callId, agent, task }: Props) {
  const child = agent?.agentThreadId;
  const projectId = useWorkspace((state) => {
    const parent = state.threads[parentId];
    if (!child || !parent || parent.project_removed || state.missingThreads[parentId] || state.missingThreads[child]) return null;
    const known = state.threads[child];
    if (known && (known.project_removed || known.project_id !== parent.project_id)) return null;
    return parent.project_id;
  });
  const worker = agent?.id;
  const [status, setStatus] = useState<"loading" | "ready" | "unavailable">("loading");
  const checking = useRef<AbortController | null>(null);
  useLayoutEffect(() => {
    if (!worker || !child || !projectId) {
      setStatus("unavailable");
      return;
    }
    const controller = new AbortController();
    setStatus("loading");
    void resolveWorker(parentId, projectId, {
      kind: "subagent", subagentId: worker, agentThreadId: child, parentToolCallId: callId,
    }, controller.signal).then((id) => {
      if (!controller.signal.aborted) setStatus(id ? "ready" : "unavailable");
    });
    return () => {
      controller.abort();
      if (pending.get(parentId) === checking.current) pending.delete(parentId);
      checking.current?.abort();
      checking.current = null;
    };
  }, [parentId, projectId, worker, child, callId]);

  const origin = { "data-worker-call": callId, "data-worker-child": child };
  if (status === "loading") return null;
  if (status === "unavailable" || !worker || !child || !projectId) {
    return <span {...origin} tabIndex={-1} role="status">Transcript unavailable.</span>;
  }
  return <button {...origin} type="button" className="bt tool-inspect"
    aria-label={task ? `Open transcript for ${task}` : "Open transcript"}
    onClick={async ({ currentTarget }) => {
      if (checking.current && !checking.current.signal.aborted) return;
      pending.get(parentId)?.abort();
      const controller = new AbortController();
      checking.current = controller;
      pending.set(parentId, controller);
      const id = await resolveWorker(parentId, projectId, {
        kind: "subagent", subagentId: worker, agentThreadId: child, parentToolCallId: callId,
      }, controller.signal);
      if (controller.signal.aborted) return;
      checking.current = null;
      pending.delete(parentId);
      const route = parseRoute(window.location.hash);
      if (route.name !== "thread" || route.id !== parentId || !currentTarget.isConnected) return;
      if (id) openWorkerTranscript(parentId, callId, id, currentTarget);
      else setStatus("unavailable");
    }}>Open transcript</button>;
}
