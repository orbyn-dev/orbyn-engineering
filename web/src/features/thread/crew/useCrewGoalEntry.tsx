import { useState } from "react";
import type { Thread } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";
import { useConnection } from "../../../product/state/connection";
import { useThreadLogs } from "../../../product/state/threadLogs";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { startCrewGoal } from "../../crew";
import { recordUserPrompt } from "../../workspace";
import { CrewGoalDialog } from "./CrewGoalDialog";
import type { CrewMentionBot } from "./useComposerCrew";

/** A typed slash command opens a form. Only the explicit person action can opt in. */
export function useCrewGoalEntry({
  thread, draft, teamReady, bots, waiting, hasContext, offline, sending, setSending, beforeSend, onSendFailed, setError,
}: {
  thread: Thread;
  draft: string;
  teamReady: boolean;
  bots: CrewMentionBot[];
  waiting: boolean;
  hasContext: boolean;
  offline: boolean;
  sending: boolean;
  setSending(value: boolean): void;
  beforeSend?(): Promise<void>;
  onSendFailed?(): void;
  setError(message: string | null): void;
}) {
  const [owner, setOwner] = useState<string>();
  const [failure, setFailure] = useState<string | null>(null);
  const remote = useConnection((state) => state.remote);
  const blocked = remote
    ? "Start a Crew goal on the computer running Orbyn."
    : !teamReady || thread.lifecycle?.parent_thread_id || thread.scratch
      ? "Choose Team and finish project setup in a main thread to run a Crew goal."
      : waiting
        ? "Finish the current turn and any pending approvals before starting a goal."
        : hasContext
          ? "Remove attachments and context before starting a goal."
          : offline ? "Connect the engine and resolve its notices before starting a goal." : null;

  const submit = async (prompt: string) => {
    if (blocked || sending) return;
    setSending(true);
    setFailure(null);
    try {
      await beforeSend?.();
      const run = await startCrewGoal(thread.id, prompt);
      useThreadLogs.getState().addPrompt(thread.id, { runId: run.id, text: prompt });
      const ui = useUi.getState();
      if (ui.drafts[thread.id] === draft && /^\/[\w-]*\s*$/.test(draft)) ui.setDraft(thread.id, "");
      setOwner(undefined);
      recordUserPrompt();
    } catch (error) {
      onSendFailed?.();
      setFailure(toFailure(error).message);
    } finally {
      void useWorkspace.getState().refreshThread(thread.id);
      setSending(false);
    }
  };

  return {
    open() {
      setError(blocked);
      if (blocked) return;
      setFailure(null);
      setOwner(thread.id);
    },
    dialog: owner === thread.id ? (
      <CrewGoalDialog
        bots={bots}
        busy={sending}
        blocked={blocked}
        error={failure}
        onStart={(prompt) => void submit(prompt)}
        onClose={() => setOwner(undefined)}
      />
    ) : null,
  };
}
