import { api } from "../../../api/client";
import { followThread } from "../../../api/sse";
import { deferNavigation } from "../../../product/state/navigationGuard";
import { navigate, parseRoute } from "../../../product/state/route";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { botTabId, useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { applyEvents, emptyLog } from "../../../product/timeline/projection";
import { verifySnapshotMode } from "../../snapshot";
import { rememberInitialThreadMode } from "../../thread";
import { checkDestination, inaccessible, type Destination } from "./destinations";
import { receiptStatus } from "../model";
import type { Receipt } from "./send";

export { listDestinations, type Destination } from "./destinations";
export { createDelivery, type Receipt } from "./send";

const origin = new WeakMap<Receipt, string>();

export async function openDelivery(receipt: Receipt) {
  const { threadId, botId } = receipt;
  const from = window.location.hash;
  const thread = await api.thread(threadId);
  if (thread.id !== threadId || window.location.hash !== from) throw new Error("Conversation changed.");
  useWorkspace.getState().putThread(thread);
  const open = () => {
    if (window.location.hash !== from) return;
    navigate({ name: "thread", id: threadId });
    const route = parseRoute(window.location.hash);
    if (route.name !== "thread" || route.id !== threadId) return;
    const ui = useUi.getState();
    const messageId = origin.get(receipt);
    if (messageId) ui.revealMessage(threadId, messageId);
    if (botId) {
      // Restore the destination layout first. Shell's later layout effect is then a no-op.
      ui.setLayoutKey(threadId);
      ui.openPanelTab(botTabId(botId));
    }
  };
  if (!deferNavigation(open)) open();
}

export async function openDestination(destination: Destination, current: () => boolean) {
  const { projectId, threadId, kind, engine, model } = destination;
  if (!threadId || destination.botId || destination.reason || (kind !== "solo" && kind !== "channel")) {
    throw new Error("Choose an existing conversation.");
  }
  const mode = kind === "solo" ? "solo" : "team";
  const [thread] = await Promise.all([api.thread(threadId), verifySnapshotMode(projectId, threadId, mode)]);
  if (destination.harness && await checkDestination(destination)) throw new Error("Choose another conversation.");
  if (!current() || thread.id !== threadId || thread.project_id !== projectId || inaccessible(thread) ||
      thread.scratch || thread.engine !== engine || thread.model !== model) throw new Error("Choose another conversation.");
  rememberInitialThreadMode(threadId, mode);
  useWorkspace.getState().putThread(thread);
  navigate({ name: "thread", id: threadId });
  return { projectId, threadId, engine, model, mode, harness: destination.harness } as const;
}

type Result = { phase: "reply" | "approval"; message: string; status?: import("../model").PointChatView["status"] };

// Core's pre-turn rejection uses engine_failed. Only recognize its complete fixed template.
const contextLimit = /^Message and attachments \(~[0-9]+ tokens\) exceed this model['’]s context window \([0-9]+ tokens\)\. Shorten the message or choose a larger-context model\.$/;

export async function watchDelivery(receipt: Receipt, signal: AbortSignal): Promise<Result> {
  const { threadId, runId, message } = receipt;
  signal.throwIfAborted();
  if (!runId) return { phase: "reply", status: receiptStatus(receipt),
    message: message ?? "Open the conversation to follow the reply." };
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
        if (run.outcome !== "success") {
          const notice = log.items.findLast((item) => item.runId === runId && item.kind === "notice" && item.tone === "error");
          const overflow = run.outcome === "failed" && notice?.kind === "notice" &&
            (["context_length_exceeded", "maximum_context_length", "prompt_too_long", "context_window_exceeded", "context_overflow"].includes(notice.code ?? "") ||
              (notice.code === "engine_failed" && contextLimit.test(notice.text)));
          finish({ phase: "reply", status: run.outcome === "failed" ? "Failed" : "Stopped",
            message: overflow ? "The conversation exceeded the model’s context limit. Open the thread and choose a model with a larger context window."
              : "Open the conversation for details." });
          return true;
        }
        const answer = log.items.findLast((item) => item.runId === runId && item.kind === "message" && item.role === "assistant");
        finish(answer?.kind === "message" && answer.text.trim()
          ? { phase: "reply", message: answer.text.slice(0, 600) }
          : { phase: "reply", status: "Completed", message: "No reply was returned. Open the conversation for details." });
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
        if (status === "failed") finish({ phase: "reply", status: "Sent", message: "Open the conversation to check progress." });
      },
    });
    if (closed) stop();
  });
}
