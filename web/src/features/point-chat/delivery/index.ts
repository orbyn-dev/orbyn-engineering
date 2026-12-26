import { api } from "../../../api/client";
import { followThread } from "../../../api/sse";
import { navigate } from "../../../product/state/route";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { botTabId, useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { applyEvents, emptyLog } from "../../../product/timeline/projection";
import { verifySnapshotMode } from "../../snapshot";
import { rememberInitialThreadMode } from "../../thread";
import { inaccessible, type Destination } from "./destinations";
import type { Receipt } from "./send";

export { listDestinations, type Destination } from "./destinations";
export { createDelivery, type Receipt } from "./send";

const origin = new WeakMap<Receipt, string>();

export async function openDelivery(receipt: Receipt) {
  const { threadId, botId } = receipt;
  const thread = await api.thread(threadId);
  useWorkspace.getState().putThread(thread);
  navigate({ name: "thread", id: threadId });
  const messageId = origin.get(receipt);
  if (messageId) useUi.getState().revealMessage(threadId, messageId);
  if (botId) useUi.getState().openPanelTab(botTabId(botId));
}

export async function openDestination(destination: Destination, current: () => boolean) {
  const { projectId, threadId, kind, engine, model } = destination;
  if (!threadId || destination.botId || destination.reason || (kind !== "solo" && kind !== "channel")) {
    throw new Error("Choose an existing conversation.");
  }
  const mode = kind === "solo" ? "solo" : "team";
  const [thread] = await Promise.all([api.thread(threadId), verifySnapshotMode(projectId, threadId, mode)]);
  if (!current() || thread.id !== threadId || thread.project_id !== projectId || inaccessible(thread) ||
      thread.scratch || thread.engine !== engine || thread.model !== model) throw new Error("Choose another conversation.");
  rememberInitialThreadMode(threadId, mode);
  useWorkspace.getState().putThread(thread);
  navigate({ name: "thread", id: threadId });
  return { projectId, threadId, engine, model, mode } as const;
}

type Result = { phase: "reply" | "approval"; message: string };

export async function watchDelivery(receipt: Receipt, signal: AbortSignal): Promise<Result> {
  const { threadId, runId, queued, message } = receipt;
  signal.throwIfAborted();
  if (!runId) return { phase: "reply", message: queued ? "Queued. Open the conversation to follow the reply." :
    message ?? "Sent. Open the conversation to follow the reply." };
  return new Promise((resolve, reject) => {
    let log = useThreadLogs.getState().logs[threadId] ?? emptyLog;
    let stop: (() => void) | undefined;
    let closed = false;
    function cleanup() {
      closed = true;
      stop?.();
      stop = undefined;
      signal.removeEventListener("abort", abort);
    }
    function abort() {
      cleanup();
      reject(signal.reason);
    }
    function finish(result: Result) {
      cleanup();
      resolve(result);
    }
    function check() {
      if (!origin.has(receipt)) {
        const prompt = log.items.findLast((item) => item.runId === runId && item.kind === "message" && item.role === "user");
        if (prompt) origin.set(receipt, prompt.key.replace(/^msg:/, ""));
      }
      const run = log.runs[runId!];
      if (run?.endedAt) {
        const answer = log.items.findLast((item) => item.runId === runId && item.kind === "message" && item.role === "assistant");
        finish({ phase: "reply", message: run.outcome !== "success" ? "The run stopped. Open the conversation for details."
          : answer?.kind === "message" && answer.text ? answer.text.slice(0, 600) : "Finished. Open the conversation for details." });
        return true;
      }
      if (log.items.some((item) => item.kind === "approval" && item.approval.run_id === runId && item.approval.state === "pending")) {
        finish({ phase: "approval", message: "Open the conversation to review the request." });
        return true;
      }
      return false;
    }
    if (check()) return;
    signal.addEventListener("abort", abort, { once: true });
    stop = followThread(threadId, {
      lastSeq: () => log.lastSeq,
      onEvents(events) { log = applyEvents(threadId, log, events); check(); },
      onResync() { log = emptyLog; },
      onStatus(status) {
        if (status === "failed") finish({ phase: "reply", message: "Sent. Open the conversation to check progress." });
      },
    });
    if (closed) stop();
  });
}
