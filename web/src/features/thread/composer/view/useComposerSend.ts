import type { Dispatch, SetStateAction } from "react";
import type { Approval, EngineStatus, Thread } from "../../../../api/types";
import { toFailure } from "../../../../lib/useAsync";
import { promptWithChips, type ComposerChip } from "../../../../product/composer/composerContext";
import { useComposerChips } from "../../../../product/state/composerChipStore";
import { navigate } from "../../../../product/state/route";
import { steerWithMark } from "../../../../product/state/steerMarks";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { cursorThreadApi, overrideRun } from "../../../cursorthread";
import { recordUserPrompt } from "../../../workspace";
import { api } from "../../api";
import type { ChannelRouteOutcome } from "../../crew/useComposerCrew";
import { openSideChat } from "../../view/sideChat";
import type { ShownAttachment } from "../attachments/AttachmentStrip";
import { localCommand, type RecallPosition } from "../input/composerInput";

export function useComposerSend({
  thread,
  engine,
  side,
  draft,
  chips,
  busy,
  canSteer,
  ready,
  canSend,
  hostSendBlocked,
  pendingHere,
  attachments,
  setAttachments,
  transcripts,
  routeChannelPost,
  gate,
  openGoal,
  beforeSend,
  onSendFailed,
  reloadQueue,
  setSending,
  setError,
  setRecall,
  setLimitsOpen,
}: {
  thread: Thread;
  engine: EngineStatus | null;
  side: boolean;
  draft: string;
  chips: readonly ComposerChip[];
  busy: boolean;
  canSteer: boolean;
  ready: boolean;
  canSend: boolean;
  hostSendBlocked: boolean;
  pendingHere: readonly Approval[];
  attachments: readonly ShownAttachment[];
  setAttachments: Dispatch<SetStateAction<ShownAttachment[]>>;
  transcripts: { ids: readonly string[]; consume: () => void };
  routeChannelPost: (prompt: string, hasOutboundAttachments: boolean) => Promise<ChannelRouteOutcome>;
  gate: { clear: () => void; onSendFailure: (failure: unknown) => boolean };
  openGoal: () => void;
  beforeSend?: () => Promise<void>;
  onSendFailed?: () => void;
  reloadQueue: () => void;
  setSending: (sending: boolean) => void;
  setError: (message: string | null) => void;
  setRecall: (recall: RecallPosition | null) => void;
  setLimitsOpen: (open: boolean) => void;
}) {
  const setDraft = useUi((state) => state.setDraft);
  const followUpBehavior = useUi((state) => state.followUpBehavior);
  const addPrompt = useThreadLogs((state) => state.addPrompt);
  const refreshThread = useWorkspace((state) => state.refreshThread);
  const consumeChips = useComposerChips((state) => state.consume);

  /** A terminal selection is evidence, not a command; it is never consumed by one. */
  const hasTerminalContext = chips.some((chip) => chip.kind === "terminal");
  const hasReviewContext = chips.some((chip) => chip.kind === "review");
  const contextName = hasTerminalContext ? "terminal context" : "review comments";

  /** Handles what the composer does itself; the agent never sees these. */
  const runLocal = (text: string): boolean => {
    const command = localCommand(text);
    if (!command) return false;
    if (hasTerminalContext || hasReviewContext) {
      setError(`Remove the ${contextName} before using /${command}. Your message stays here.`);
      return true;
    }
    if (command === "crew-goal") {
      openGoal();
      return true;
    }
    setDraft(thread.id, "");
    if (command === "usage-limits") setLimitsOpen(true);
    return true;
  };

  const send = async (followUp: "default" | "opposite" = "default", noticeAnswered = false, withoutApprovals = false) => {
    if (hostSendBlocked || !(noticeAnswered ? ready : canSend)) return false;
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
    if (pendingHere.length > 1) {
      setError("Review the pending requests individually before sending. Your message is kept.");
      return false;
    }
    const queued = followUpBehavior === "queue";
    const steering = busy && canSteer && (followUp === "default" ? !queued : queued);
    setSending(true);
    setError(null);
    if (!withoutApprovals) gate.clear();
    try {
      const hasOutboundAttachments = attachments.length > 0 || transcripts.ids.length > 0;
      const routeOutcome = await routeChannelPost(prompt.trim(), hasOutboundAttachments);
      if (routeOutcome === "blocked") return false;
      if (routeOutcome === "dispatched") {
        if (hasOutboundAttachments) {
          setError(
            "Message routed to a Crew bot without forwarding attachments. Your attachments were kept so you can send them to Chief of Staff.",
          );
        }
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
      const start = () =>
        withoutApprovals
          ? cursorThreadApi().sendWithoutApprovals(thread.id, { prompt: prompt.trim(), attachment_ids: ids }).then(overrideRun)
          : api.startRun(thread.id, prompt.trim(), ids);
      const run = busy ? null : await start();
      if (steering) {
        const steered = await steerWithMark(thread.id, prompt.trim());
        if (steered.state === "queued") useUi.getState().pushToast("This engine reads it on its next turn");
      } else if (busy) await api.enqueue(thread.id, prompt.trim(), ids);
      // Steering carries text only. A late acknowledgement must not consume the next draft.
      if (!steering) {
        const sentKeys = new Set(attachments.map((file) => file.key));
        setAttachments((current) => current.filter((file) => !sentKeys.has(file.key)));
        transcripts.consume();
      }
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

  return { runLocal, send };
}
