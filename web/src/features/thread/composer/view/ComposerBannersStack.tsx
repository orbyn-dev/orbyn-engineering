import { useEffect, useRef, useState, type ReactNode } from "react";
import type { EngineStatus, QueuedMessage, Thread } from "../../../../api/types";
import { useFocusView } from "../../../../product/shell/focusView";
import { checkConnectionNow, useConnection, useConnectionKind, type ConnectionKind } from "../../../../product/state/connection";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import { SESSION_TAB, useUi, type StashedPrompt } from "../../../../product/state/ui";
import { ComposerHostLine, type HostLine } from "../../../enginehost";
import { QueuedMessages, type HeldTaskStatus } from "../../messages/QueuedMessages";
import { heldTaskOf, threadHeldByTask, useSessionTaskFocus } from "../../crew/session/sessionNotices";
import { useThreadSessionView, type ThreadSessionViewState } from "../../crew/session/useThreadSessionView";
import { QuestionCard } from "../../prompts/QuestionCard";
import { SubagentChips } from "../../prompts/SubagentBar";
import { CompactOffer, ComposerBanners, InlineLimits, StashDrawer, StopNotice } from "./ComposerExtras";

function resolveHeldTaskStatus(
  checkCrewHold: boolean,
  session: Pick<ThreadSessionViewState, "view" | "status">,
  connectionKind: ConnectionKind | null,
  reconfirming: boolean,
): HeldTaskStatus {
  if (!checkCrewHold) return "clear";
  if (connectionKind === "offline") return "offline";
  if (connectionKind === "service-down") return "disconnected";
  if (reconfirming) return "loading";
  if (session.status !== "ready") return session.status;
  if (!session.view) return "unavailable";
  return threadHeldByTask(session.view) ? "held" : "clear";
}

function useHeldGuardReconfirm(
  guardId: string,
  connectionKind: ConnectionKind | null,
  session: Pick<ThreadSessionViewState, "status" | "refreshing" | "refresh">,
): boolean {
  const { status, refreshing, refresh } = session;
  const prevRef = useRef({
    guardId: guardId && (connectionKind !== null || status !== "ready") ? guardId : "",
    connectionKind,
  });
  const seqRef = useRef(0);
  const [pending, setPending] = useState<{ guardId: string; seq: number; settled: boolean } | null>(null);
  const prev = prevRef.current;
  const entered = Boolean(guardId) && prev.guardId !== guardId;
  const reconnected = Boolean(guardId) && prev.connectionKind !== null && connectionKind === null;
  const needsReconfirm =
    connectionKind === null && (reconnected || (entered && (prev.guardId === "" || status !== "loading")));
  useEffect(() => {
    const previous = prevRef.current;
    prevRef.current = { guardId, connectionKind };
    if (!guardId || connectionKind !== null) {
      seqRef.current += 1;
      setPending(null);
      return;
    }
    const backOnline = previous.connectionKind !== null && connectionKind === null;
    const becameGuarded = previous.guardId !== guardId;
    if (!backOnline && !(becameGuarded && (previous.guardId === "" || status !== "loading"))) {
      if (becameGuarded) { seqRef.current += 1; setPending(null); }
      return;
    }
    const seq = ++seqRef.current;
    setPending({ guardId, seq, settled: false });
    void Promise.resolve(refresh()).finally(() => {
      if (seqRef.current === seq) setPending((c) => (c?.seq === seq ? { ...c, settled: true } : c));
    });
  }, [guardId, connectionKind, status, refresh]);
  useEffect(() => {
    if (pending?.settled && !refreshing) setPending(null);
  }, [pending, refreshing]);
  return Boolean(guardId) && connectionKind === null && (needsReconfirm || (pending?.guardId === guardId && (!pending.settled || refreshing)));
}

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
  // In Crew-enabled threads, only expose held-queue Resume / Send now once the session view
  // confirms no task or worker is held needs_person (never while loading, errored, or disconnected).
  const crewPreview = useConnection((state) => state.crewPreview);
  const crewPreviewUncertain = useConnection((state) => state.crewPreviewUncertain);
  const connectionKind = useConnectionKind();
  const wasCrewRef = useRef({ threadId: thread.id, active: crewPreview });
  if (wasCrewRef.current.threadId !== thread.id) wasCrewRef.current = { threadId: thread.id, active: crewPreview };
  else if (crewPreview) wasCrewRef.current.active = true;
  else if (connectionKind === null && !crewPreviewUncertain) wasCrewRef.current.active = false;
  const crewHoldActive = crewPreview || crewPreviewUncertain || (connectionKind !== null && wasCrewRef.current.active);
  const heldQueue = queued.some((item) => item.held);
  const checkCrewHold = crewHoldActive && heldQueue && !side && !thread.scratch;
  const guardId = checkCrewHold ? thread.id : "";
  const session = useThreadSessionView(guardId, "held-queue");
  const reconfirming = useHeldGuardReconfirm(guardId, connectionKind, session);

  const heldTaskStatus = resolveHeldTaskStatus(checkCrewHold, session, connectionKind, reconfirming);
  const heldByTask = heldTaskStatus === "held";
  const heldTask = heldByTask ? heldTaskOf(session.view) : null;
  const retryHeldTaskCheck = () => {
    if (connectionKind === "service-down") checkConnectionNow();
    void session.refresh();
  };
  const inspectHeldTask = () => {
    const trigger = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    if (useFocusView.getState().threadId === thread.id) useFocusView.getState().leave();
    if (heldTask) useSessionTaskFocus.getState().focus(thread.id, heldTask.id, trigger);
    useUi.getState().openPanelTab(crewHoldActive ? SESSION_TAB : "activity");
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
        heldTaskStatus={heldTaskStatus}
        heldTaskRefreshing={session.refreshing}
        onRetryHeldTaskCheck={retryHeldTaskCheck}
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
