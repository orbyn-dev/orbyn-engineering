import type { ReactNode } from "react";
import type { EngineStatus, QueuedMessage, Thread } from "../../../../api/types";
import { isClaudeEngine } from "../../../../product/engines/claudePath";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import type { StashedPrompt } from "../../../../product/state/ui";
import { ClaudePathLine, ComposerHostLine, type HostLine } from "../../../enginehost";
import { QueuedMessages } from "../../messages/QueuedMessages";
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
  draft,
  stashes,
  stashOpen,
  limitsOpen,
  hostLine,
  gateCards,
  crewSetupBanner,
  crewReplyBanner,
  onReloadQueue,
  onEditQueued,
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
  draft: string;
  stashes: readonly StashedPrompt[];
  stashOpen: boolean;
  limitsOpen: boolean;
  hostLine: HostLine | null;
  gateCards: ReactNode;
  crewSetupBanner: ReactNode;
  crewReplyBanner: ReactNode;
  onReloadQueue: () => void;
  onEditQueued: (nextDraft: string) => void;
  onCloseLimits: () => void;
  onRestoreStash: (id: string) => void;
  onDeleteStash: (id: string) => void;
  onCloseStash: () => void;
}) {
  const log = useThreadLogs((state) => state.logs[thread.id]);

  return (
    <>
      {error ? (
        <p className="field-error composer-error" role="alert">
          {error}
        </p>
      ) : null}
      {busy ? <SubagentChips agents={log?.subagents ?? []} /> : null}
      <QueuedMessages
        threadId={thread.id}
        items={queued}
        running={busy}
        canSteer={canSteer}
        onChange={onReloadQueue}
        onEdit={(prompt) => onEditQueued(draft.trim() ? `${draft}\n\n${prompt}` : prompt)}
      />
      <QuestionCard threadId={thread.id} waiting={thread.active_run?.state === "awaiting_approval"} />
      {gateCards}
      {hostLine ? <ComposerHostLine line={hostLine} /> : null}
      <ComposerBanners engine={engine} />
      <CompactOffer threadId={thread.id} engine={thread.engine} active={busy} items={log?.items ?? []} />
      {runId !== null && runId === stoppedRun ? <StopNotice threadId={thread.id} runId={runId} /> : null}
      {limitsOpen ? <InlineLimits threadId={thread.id} onClose={onCloseLimits} /> : null}
      {stashOpen ? (
        <StashDrawer entries={stashes} onRestore={onRestoreStash} onDelete={onDeleteStash} onClose={onCloseStash} />
      ) : null}
      {isClaudeEngine(thread.engine, engine?.instance_of) ? (
        <ClaudePathLine engineId={thread.engine} instanceOf={engine?.instance_of} />
      ) : null}
      {crewSetupBanner}
      {crewReplyBanner}
    </>
  );
}
