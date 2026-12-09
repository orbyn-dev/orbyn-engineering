import { useMemo, type Dispatch, type SetStateAction } from "react";
import type { EngineStatus, Thread } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { promptWithChips, type ComposerChip } from "../../../product/composer/composerContext";
import { navigate } from "../../../product/state/route";
import { steerWithMark } from "../../../product/state/steerMarks";
import type { LocalPrompt } from "../../../product/state/threadLogs";
import { useUi } from "../../../product/state/ui";
import type { Prefs } from "../../../product/state/ui/types";
import { useWorkspace } from "../../../product/state/workspace";
import { cursorThreadApi, overrideRun } from "../../cursorthread";
import { recordUserPrompt } from "../../workspace";
import { api } from "../api";
import type { ChannelRouteOutcome } from "../crew/useComposerCrew";
import { openSideChat } from "../sideChat";
import type { ShownAttachment } from "./AttachmentStrip";
import type { RecallPosition } from "./composerInput";

/**
 * What Send does, from the draft to the run: the local commands and side chats the composer keeps to itself, the approvals it
 * answers first, the Crew channel route, steering or queueing on a busy thread, and the failure sentences that keep the
 * message. `pendingHere` is the approvals waiting on this thread, which the box shows while they are open.
 */
export function useComposerSend({
  thread,
  engine,
  side,
  beforeSend,
  onSendFailed,
  draft,
  chips,
  attachments,
  transcripts,
  busy,
  ready,
  canSend,
  hostLine,
  gate,
  crew,
  followUpBehavior,
  hasTerminalContext,
  hasReviewContext,
  contextName,
  runLocal,
  setSending,
  setError,
  setAttachments,
  setRecall,
  setDraft,
  consumeChips,
  addPrompt,
  refreshThread,
  reloadQueue,
}: {
  thread: Thread;
  engine: EngineStatus | null;
  side: boolean;
  /** Runs first and may hold the send, as the hero transition does. */
  beforeSend?(): Promise<void>;
  onSendFailed?(): void;
  draft: string;
  chips: readonly ComposerChip[];
  attachments: readonly ShownAttachment[];
  transcripts: { ids: string[]; consume(): void };
  busy: boolean;
  ready: boolean;
  canSend: boolean;
  hostLine: { sendBlocked: boolean };
  gate: { clear(): void; onSendFailure(failure: unknown): boolean };
  crew: { routeChannelPost(text: string): Promise<ChannelRouteOutcome> };
  followUpBehavior: Prefs["followUpBehavior"];
  hasTerminalContext: boolean;
  hasReviewContext: boolean;
  contextName: string;
  runLocal(text: string): boolean;
  /** The composer's own "a send is in flight", which its ready state also reads. */
  setSending: Dispatch<SetStateAction<boolean>>;
  setError: (message: string | null) => void;
  setAttachments: Dispatch<SetStateAction<ShownAttachment[]>>;
  setRecall: (position: RecallPosition | null) => void;
  setDraft(threadId: string, text: string): void;
  consumeChips(threadId: string, captured: readonly ComposerChip[]): void;
  addPrompt(threadId: string, prompt: LocalPrompt): void;
  refreshThread(id: string): Promise<void>;
  reloadQueue(): void;
}) {
  const approvals = useWorkspace((state) => state.approvals.data);
  const pendingHere = useMemo(
    () => (approvals ?? []).filter((approval) => approval.thread_id === thread.id),
    [approvals, thread.id],
  );

  const send = async (followUp: "default" | "opposite" = "default", noticeAnswered = false, withoutApprovals = false) => {
    if (hostLine.sendBlocked || !(noticeAnswered ? ready : canSend)) return false;
    const typed = draft;
    const prompt = promptWithChips(draft, chips);
    const serviceCommand = /^\/(compact|goal)(?:\s|$)/.exec(typed.trim());
    if ((hasTerminalContext || hasReviewContext) && serviceCommand) {
      setError(`Remove the ${contextName} before using /${serviceCommand[1]}. Your message stays here.`);
      return false;
    }
    if (runLocal(typed)) return false;
    const sideChat = side ? null : /^\/(?:side|btw)(?:\s+([\s\S]*))?$/.exec(typed.trim());
    if ((hasTerminalContext || hasReviewContext) && (sideChat || pendingHere.length > 0)) {
      setError(
        sideChat
          ? `Side chats take text only. Remove the ${contextName}, then send again.`
          : `Remove the ${contextName} before replying to an approval. Your message stays here.`,
      );
      return false;
    }
    if (sideChat) {
      setDraft(thread.id, "");
      void openSideChat(thread, sideChat[1]?.trim() || null);
      return false;
    }
    const queued = followUpBehavior === "queue";
    const steering = busy && (followUp === "default" ? !queued : queued);
    setSending(true);
    setError(null);
    if (!withoutApprovals) gate.clear();
    try {
      const routeOutcome = await crew.routeChannelPost(prompt.trim());
      if (routeOutcome === "blocked") return false;
      if (routeOutcome === "dispatched") {
        setAttachments([]);
        transcripts.consume();
        consumeChips(thread.id, chips);
        setRecall(null);
        const current = useUi.getState().drafts[thread.id] ?? "";
        setDraft(thread.id, current === typed ? "" : current);
        void refreshThread(thread.id);
        recordUserPrompt();
        return true;
      }
      await beforeSend?.();
      // Claude hears a typed reply as the reason it was declined, so nothing is queued.
      if (pendingHere.length > 0 && engine?.capabilities.decline_feedback) {
        await Promise.all(pendingHere.map((approval) => api.decideApproval(approval.id, false, false, typed.trim())));
        setDraft(thread.id, "");
        void refreshThread(thread.id);
        recordUserPrompt();
        return true;
      }
      await Promise.all(pendingHere.map((approval) => api.decideApproval(approval.id, false, false)));
      const ids = [...attachments.flatMap((file) => file.id ?? []), ...transcripts.ids];
      const start = () => withoutApprovals ? cursorThreadApi().sendWithoutApprovals(thread.id, { prompt: prompt.trim(), attachment_ids: ids }).then(overrideRun) : api.startRun(thread.id, prompt.trim(), ids);
      const run = busy ? null : await start();
      if (steering) {
        const steered = await steerWithMark(thread.id, prompt.trim());
        if (steered.state === "queued") useUi.getState().pushToast("This engine reads it on its next turn");
      } else if (busy) await api.enqueue(thread.id, prompt.trim(), ids);
      setAttachments([]);
      transcripts.consume();
      consumeChips(thread.id, chips);
      setRecall(null);
      // Text typed after pressing Send stays; only what was sent is removed.
      const current = useUi.getState().drafts[thread.id] ?? "";
      setDraft(thread.id, current === typed ? "" : current);
      if (run) addPrompt(thread.id, { runId: run.id, text: prompt.trim() });
      if (busy) reloadQueue();
      void refreshThread(thread.id);
      recordUserPrompt();
      return true;
    } catch (failure) {
      onSendFailed?.();
      if (gate.onSendFailure(failure)) return false;
      const known = toFailure(failure);
      if (known.code === "folder_untrusted") {
        navigate({ name: "trust", projectId: thread.project_id, threadId: thread.id });
        return false;
      }
      setError(
        known.code === "thread_busy"
          ? "A run started first. Your message is kept, so send it again to queue it."
          : steering
            ? `Couldn't steer. ${known.message} Your message is kept.`
            : `Couldn't start the run. ${known.message} Your message is kept.`,
      );
      void refreshThread(thread.id);
      return false;
    } finally {
      setSending(false);
    }
  };

  return { send, pendingHere };
}
