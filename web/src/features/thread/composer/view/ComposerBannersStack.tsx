import type { ReactNode } from "react";
import type { EngineStatus, QueuedMessage, Thread } from "../../../../api/types";
import { useFocusView } from "../../../../product/shell/focusView";
import { useConnection } from "../../../../product/state/connection";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import { SESSION_TAB, useUi, type StashedPrompt } from "../../../../product/state/ui";
import { ComposerHostLine, type HostLine } from "../../../enginehost";
import { QueuedMessages } from "../../messages/QueuedMessages";
import { heldTaskOf, threadHeldByTask, useSessionTaskFocus } from "../../crew/session/sessionNotices";
import { useThreadSessionView } from "../../crew/session/useThreadSessionView";
import { QuestionCard } from "../../prompts/QuestionCard";
import { SubagentChips } from "../../prompts/SubagentBar";
import { CompactOffer, ComposerBanners, InlineLimits, StashDrawer, StopNotice } from "./ComposerExtras";

export function ComposerBannersStack({
  thread,
  engine,
  error,
  busy,
  canSteer,
  runId,
  stoppedRun,
  queued,
  side,
  stashes,
  stashOpen,
  limitsOpen,
  hostLine,
  gateCards,
  harnessBanner,
  crewSetupBanner,
  pasteReview,
  secretBanner,
  onReloadQueue,
  onQueueSaved,
  onQueueReordered,
  onQueueClose,
  steeringQueue,
  isSteeringQueue,
  acquireSteerQueue,
  onEditingQueueChange,
  onReorderingQueueChange,
  onCloseLimits,
  onRestoreStash,
  onDeleteStash,
  onCloseStash,
}: {
  thread: Thread;
  engine: EngineStatus | null;
  error: string | null;
  busy: boolean;
  canSteer: boolean;
  runId: string | null;
  stoppedRun: string | null;
  queued: QueuedMessage[];
  side: boolean;
  stashes: readonly StashedPrompt[];
  stashOpen: boolean;
  limitsOpen: boolean;
  hostLine: HostLine | null;
  gateCards: ReactNode;
  harnessBanner?: ReactNode;
  crewSetupBanner: ReactNode;
  pasteReview?: ReactNode;
  secretBanner?: ReactNode;
  onReloadQueue: () => void;
  onQueueSaved: (saved: QueuedMessage) => void;
  onQueueReordered: (items: QueuedMessage[]) => void;
  onQueueClose: () => void;
  steeringQueue: boolean;
  isSteeringQueue: () => boolean;
  acquireSteerQueue: () => (() => void) | null;
  onEditingQueueChange: (editing: boolean) => void;
  onReorderingQueueChange: (reordering: boolean) => void;
  onCloseLimits: () => void;
  onRestoreStash: (id: string) => void;
  onDeleteStash: (id: string) => void;
  onCloseStash: () => void;
}) {
  const log = useThreadLogs((state) => state.logs[thread.id]);
  // Only a held queued prompt needs the session view: if the thread's task is held needs_person
  // (W3 crash-loop), the prompt must not offer a Resume that would bypass the held task.
  const crewPreview = useConnection((state) => state.crewPreview);
  const heldQueue = queued.some((item) => item.held);
  const session = useThreadSessionView(crewPreview && heldQueue ? thread.id : "", "held-queue");
  const heldTask = heldQueue ? heldTaskOf(session.view) : null;
  const heldByTask = heldQueue && threadHeldByTask(session.view);
  const inspectHeldTask = () => {
    const trigger = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    if (useFocusView.getState().threadId === thread.id) useFocusView.getState().leave();
    if (heldTask) useSessionTaskFocus.getState().focus(thread.id, heldTask.id, trigger);
    useUi.getState().openPanelTab(crewPreview ? SESSION_TAB : "activity");
  };

  return (
    <>
      {error ? (
        <p className="field-error composer-error" role="alert">
          {error}
        </p>
      ) : null}
      {busy ? <SubagentChips parentId={thread.id} agents={log?.subagents ?? []} /> : null}
      <QueuedMessages
        threadId={thread.id}
        items={queued}
        running={busy}
        canSteer={canSteer}
        heldByTask={heldByTask}
        onInspectHeldTask={inspectHeldTask}
        onChange={onReloadQueue}
        onSaved={onQueueSaved}
        onReordered={onQueueReordered}
        onClose={onQueueClose}
        steeringQueue={steeringQueue}
        isSteeringQueue={isSteeringQueue}
        acquireSteerQueue={acquireSteerQueue}
        onEditingChange={onEditingQueueChange}
        onReorderingChange={onReorderingQueueChange}
        key={thread.id}
        side={side}
      />
      <QuestionCard threadId={thread.id} waiting={thread.active_run?.state === "awaiting_approval"} />
      {gateCards}
      {hostLine ? <ComposerHostLine line={hostLine} /> : null}
      {harnessBanner}
      <ComposerBanners engine={engine} />
      <CompactOffer threadId={thread.id} engine={thread.engine} active={busy} items={log?.items ?? []} />
      {runId !== null && runId === stoppedRun ? <StopNotice threadId={thread.id} runId={runId} /> : null}
      {limitsOpen ? <InlineLimits threadId={thread.id} onClose={onCloseLimits} /> : null}
      {stashOpen ? (
        <StashDrawer entries={stashes} onRestore={onRestoreStash} onDelete={onDeleteStash} onClose={onCloseStash} />
      ) : null}
      {crewSetupBanner}
      {pasteReview}
      {secretBanner}
    </>
  );
}
