import { useLayoutEffect, useRef, type Dispatch, type SetStateAction } from "react";
import type { Approval, EngineStatus, Thread } from "../../../../api/types";
import { toFailure } from "../../../../lib/useAsync";
import { promptWithChips, type ComposerChip } from "../../../../product/composer/composerContext";
import { currentCaptureDestination } from "../../../../product/engines/harnessDestination";
import { useComposerChips } from "../../../../product/state/composerChipStore";
import { navigate, parseRoute } from "../../../../product/state/route";
import { steerWithMark } from "../../../../product/state/steerMarks";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { cursorThreadApi, overrideRun } from "../../../cursorthread";
import { snapshotSubmission, withSnapshotUploads } from "../../../snapshot";
import { recordUserPrompt } from "../../../workspace";
import { api, ApiFailure } from "../../api";
import type { ChannelRouteOutcome } from "../../crew/useComposerCrew";
import type { ShownAttachment } from "../attachments/AttachmentStrip";
import { harnessMediaError } from "../attachments/harnessSend";
import { localCommand, parseForkCommand, type RecallPosition } from "../input/composerInput";

export function useComposerSend({
  thread,
  inheritedModel,
  engine,
  side,
  draft,
  chips,
  busy,
  canSteer,
  ready,
  canSend,
  serviceDown,
  compacting,
  hostSendBlocked,
  pendingHere,
  attachments,
  setAttachments,
  getAttachments,
  transcripts,
  snapshotMode,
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
  inheritedModel?: string | null;
  engine: EngineStatus | null;
  side: boolean;
  draft: string;
  chips: readonly ComposerChip[];
  busy: boolean;
  canSteer: boolean;
  ready: boolean;
  canSend: boolean;
  serviceDown: boolean;
  compacting: boolean;
  hostSendBlocked: boolean;
  pendingHere: readonly Approval[];
  attachments: readonly ShownAttachment[];
  getAttachments: () => readonly ShownAttachment[];
  setAttachments: Dispatch<SetStateAction<ShownAttachment[]>>;
  transcripts: { ids: readonly string[]; consume: () => void };
  snapshotMode?: "solo" | "team";
  routeChannelPost: (prompt: string, capture?: { mode: "solo" | "team"; pinned: boolean }) => Promise<ChannelRouteOutcome>;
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

  const forkingRef = useRef(false);
  const sendingRef = useRef(false);
  const currentMode = useRef(snapshotMode);
  useLayoutEffect(() => { currentMode.current = snapshotMode; }, [snapshotMode]);

  const forkFromLatestTurn = async (typed: string, title: string | null) => {
    if (forkingRef.current) return;
    if (side) {
      setError("Fork from the main chat. Your side draft is kept.");
      return;
    }
    if (serviceDown) {
      setError("The Orbyn service is unavailable. Your draft is kept.");
      return;
    }
    if (compacting) {
      setError("Wait for compaction to finish before forking. Your draft is kept.");
      return;
    }
    const items = useThreadLogs.getState().logs[thread.id]?.items ?? [];
    const lastAssistantRun = items.findLast(
      (item) => item.kind === "message" && item.role === "assistant" && item.runId !== null,
    )?.runId ?? null;
    const targetRunId = lastAssistantRun ?? items.findLast((item) => item.runId !== null)?.runId ?? null;
    if (!targetRunId) {
      setError("There is no turn to fork from yet. Your draft is kept.");
      return;
    }
    forkingRef.current = true;
    setSending(true);
    setError(null);
    try {
      let forked = await api.forkThread(thread.id, targetRunId);
      if (title) {
        try {
          forked = await api.patchThread(forked.id, { title });
        } catch (renameFailure) {
          useUi.getState().pushToast(`Forked thread, but couldn't rename it. ${toFailure(renameFailure).message}`);
        }
      }
      useWorkspace.getState().putThread(forked);
      const current = useUi.getState().drafts[thread.id] ?? "";
      if (current === typed) {
        setRecall(null);
        setDraft(thread.id, "");
      }
      const route = parseRoute(window.location.hash);
      if (route.name === "thread" && route.id === thread.id) {
        navigate({ name: "thread", id: forked.id });
      }
    } catch (failure) {
      const message = `Couldn't fork. ${toFailure(failure).message}`;
      setError(message);
      useUi.getState().pushToast(message);
    } finally {
      forkingRef.current = false;
      setSending(false);
    }
  };

  /** Handles what the composer does itself; the agent never sees these. */
  const runLocal = (text: string): boolean => {
    const fork = parseForkCommand(text);
    const command = fork ? "fork" : localCommand(text);
    if (!command) return false;
    if (hasTerminalContext || hasReviewContext) {
      setError(`Remove the ${contextName} before using /${command}. Your message stays here.`);
      return true;
    }
    if (command === "crew-goal") {
      openGoal();
      return true;
    }
    if (command === "fork") {
      void forkFromLatestTurn(draft, fork?.title ?? null);
      return true;
    }
    setDraft(thread.id, "");
    if (command === "usage-limits") setLimitsOpen(true);
    return true;
  };

  const send = async (followUp: "default" | "opposite" = "default", noticeAnswered = false, withoutApprovals = false) => {
    if (sendingRef.current || hostSendBlocked || !(noticeAnswered ? ready : canSend)) return false;
    const typed = draft;
    const prompt = promptWithChips(draft, chips);
    const serviceCommand = /^\/(compact|goal)(?:\s|$)/.exec(typed.trim());
    if ((hasTerminalContext || hasReviewContext) && serviceCommand) {
      setError(`Remove the ${contextName} before using /${serviceCommand[1]}. Your message stays here.`);
      return false;
    }
    if (runLocal(typed)) return false;
    const mediaError = harnessMediaError(thread, attachments, transcripts.ids.length > 0, inheritedModel);
    if (mediaError) {
      setError(mediaError);
      return false;
    }
    if ((side && thread.lifecycle?.relation !== "side_chat") || /^\/(?:side|btw)(?:\s|$)/.test(typed.trim())) {
      setError("Open Side chat from the panel’s + menu. Your draft is kept.");
      return false;
    }
    if ((hasTerminalContext || hasReviewContext) && pendingHere.length > 0) {
      setError(`Remove the ${contextName} before replying to an approval. Your message stays here.`);
      return false;
    }
    if (pendingHere.length > 1) {
      setError("Review the pending requests individually before sending. Your message is kept.");
      return false;
    }
    const request = pendingHere[0];
    if (request && typed.trim() === "") {
      setError(
        engine?.capabilities.decline_feedback
          ? "Type a reason to decline with feedback. Your draft and attached context stay here."
          : "Type a reply to decline and redirect. Your draft and attached context stay here.",
      );
      return false;
    }
    const checkStatus = "Check the decision status before sending. Your draft is kept.";
    if (request && useWorkspace.getState().decisions[request.id]) {
      setError(checkStatus);
      return false;
    }
    const includeText = useUi.getState().snapshotIncludeAccessibility;
    const snapshots = attachments.filter((entry) => entry.snapshot);
    if (snapshots.length && pendingHere.length > 0) {
      setError("Review the pending request before sending your snapshot. Your draft is kept.");
      return false;
    }
    const recipients = snapshots.flatMap(({ snapshot }) => snapshot?.recipient ?? []);
    if (recipients.some((to) => to.threadId !== thread.id || to.projectId !== thread.project_id ||
        to.mode !== snapshotMode || to.engine !== thread.engine || to.model !== thread.model)) {
      setError("Return to the conversation and mode you selected, or remove the capture. Your draft is kept.");
      return false;
    }
    async function verifyRecipient() {
      const live = await api.thread(thread.id).catch(() => null);
      if (!live || live.scratch || live.project_removed || live.lifecycle?.archived_at ||
          (live.lifecycle?.relation && live.lifecycle.relation !== "fork") ||
          recipients.some((to) => to.threadId !== live.id || to.projectId !== live.project_id ||
            to.engine !== live.engine || to.model !== live.model) || !await currentCaptureDestination(recipients)) {
        throw new ApiFailure("destination_changed", "Couldn’t verify the selected conversation and model. Review them before sending.", 409);
      }
    }
    if (snapshots.length && snapshotMode && withoutApprovals && !busy) {
      setError("Send with approvals so the conversation mode can be checked. Your draft is kept.");
      return false;
    }
    const queued = followUpBehavior === "queue";
    const steering = !snapshots.length && !(thread.engine === "orbyn-harness" && attachments.length) && busy && canSteer && (followUp === "default" ? !queued : queued);
    setSending(true);
    setError(null);
    sendingRef.current = true;
    if (!withoutApprovals) gate.clear();
    try {
      const shots = snapshots.map(({ file, snapshot }) => ({ file, source: snapshot!.source }));
      const stillCurrent = () => currentMode.current === snapshotMode &&
        attachments.every((file) => getAttachments().includes(file));
      const submission = shots.length ? snapshotSubmission(
        shots, prompt.trim(), snapshotMode,
        [thread.id, thread.project_id, thread.engine, thread.model, attachments.map((file) => file.id), transcripts.ids],
        attachments.map((entry) => entry.file), stillCurrent, includeText, recipients[0]?.harness,
      ) : null;
      const capture = shots.length && snapshotMode ? { mode: snapshotMode, pinned: recipients.length > 0 } : undefined;
      if (!submission?.replay && recipients.some((to) => to.harness)) await verifyRecipient();
      const routeOutcome = submission?.replay ? "admit" : await routeChannelPost(prompt.trim(), capture);
      if (routeOutcome === "blocked") return false;
      if (!submission?.replay) await beforeSend?.();
      if (request) {
        const feedback = engine?.capabilities.decline_feedback;
        const result = await useWorkspace.getState().decideRequest(request, false, false, feedback ? typed.trim() : undefined);
        if (result !== "confirmed") {
          setError(result === "already" ? "Already decided. Your draft is kept." : checkStatus);
          return false;
        }
        // Claude hears a typed reply as the reason it was declined, so nothing is queued.
        if (feedback) {
          if (useUi.getState().drafts[thread.id] === typed) setDraft(thread.id, "");
          setRecall(null);
          void refreshThread(thread.id);
          recordUserPrompt();
          return true;
        }
      }
      // A retry can be the first request to reach the service. Check it outside
      // upload cleanup because a previous attempt may already own the files.
      if (submission?.replay && recipients.length) await verifyRecipient();
      const run = submission?.replay ? await submission.replay.send() : await withSnapshotUploads(
        thread.id,
        shots,
        async (shotIds) => {
          let next = 0;
          const ids = [...attachments.flatMap((file) => file.snapshot ? shotIds[next++]! : file.id ?? []), ...transcripts.ids];
          if (submission) {
            // A failed first check is a definite refusal, so the new uploads can be removed.
            if (recipients.length) await verifyRecipient();
            const override = !busy && withoutApprovals;
            return submission.submit(
              { thread, ids, route: busy ? "queue" : override ? "override" : "run" },
              override ? () => cursorThreadApi().sendWithoutApprovals(thread.id, { prompt: prompt.trim(), attachment_ids: ids }).then(overrideRun) : undefined,
            );
          }
          if (!busy) {
            return withoutApprovals
              ? cursorThreadApi().sendWithoutApprovals(thread.id, { prompt: prompt.trim(), attachment_ids: ids }).then(overrideRun)
              : api.startRun(thread.id, prompt.trim(), ids);
          }
          if (steering) {
            const steered = await steerWithMark(thread.id, prompt.trim());
            if (steered.state === "queued") useUi.getState().pushToast("This engine reads it on its next turn");
          } else await api.enqueue(thread.id, prompt.trim(), ids);
          return null;
        },
        stillCurrent,
        includeText,
      );
      // Steering carries text only. A late acknowledgement must not consume the next draft.
      if (!steering) {
        setAttachments((current) => current.filter((file) => !attachments.includes(file) &&
          !snapshots.some((sent) => sent.file === file.file && sent.snapshot!.captureId === file.snapshot?.captureId)));
        for (const shot of snapshots) {
          if (shot.preview && !getAttachments().some((file) => file.preview === shot.preview)) URL.revokeObjectURL(shot.preview);
        }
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
      sendingRef.current = false;
      setSending(false);
    }
  };

  return { runLocal, send };
}
