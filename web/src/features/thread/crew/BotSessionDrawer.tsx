import { FileDiff, Info, Square, X } from "lucide-react";
import { useEffect, useRef, useState } from "react";
import { IconButton } from "../../../ui/controls";
import { useEscapeClose } from "../../../ui/useEscapeClose";
import { BotFace, useCrewProfiles } from "../../crew";
import {
  botDotClassOf,
  botFaceRoleOf,
  botFaceStateOf,
  botPillToneOf,
  botStatusLabelOf,
} from "./botMapping";
import { BotSessionComposer } from "./BotSessionComposer";
import { BotSessionTranscript } from "./BotSessionTranscript";
import {
  isBotActiveState,
  type BotSubWorkerItem,
  type BotToolCallItem,
  type DelegatedBotSummaryExt,
} from "./botSessionTypes";
import { useBotSessionTranscript } from "./useBotSessionTranscript";
import "./crewThread.css";

export type { BotSubWorkerItem, BotToolCallItem, DelegatedBotSummaryExt };

/** 380px far-right docked/overlay interactive Bot Session drawer mounted in ThreadView `.thread-layout`. */
export function BotSessionDrawer({
  bot,
  threadId,
  projectId,
  worktree,
  ownedPaths,
  contextPercent,
  subWorkers,
  toolCalls,
  overlay = false,
  onClose,
  onStop,
  onViewDiff,
}: {
  bot: DelegatedBotSummaryExt;
  threadId?: string;
  projectId: string;
  worktree?: string | null;
  ownedPaths?: readonly string[];
  contextPercent?: number | null;
  subWorkers?: readonly BotSubWorkerItem[];
  toolCalls?: readonly BotToolCallItem[];
  overlay?: boolean;
  onClose: () => void;
  onStop?: (botId: string) => void;
  onViewDiff?: () => void;
}) {
  const closeButtonRef = useRef<HTMLButtonElement>(null);
  const [detailsOpen, setDetailsOpen] = useState(false);
  const profile = useCrewProfiles((state) => state.projects[projectId]);
  const globalRoles = useCrewProfiles((state) => state.global.roles);
  const animated = useCrewProfiles((state) => state.global.botAnimations !== "off");
  const roleConfig = (profile?.roles ?? globalRoles).find(
    (entry) => entry.id === bot.bot_id || entry.name.toLowerCase() === bot.bot_name.toLowerCase(),
  );

  const transcript = useBotSessionTranscript(bot, toolCalls);

  useEffect(() => {
    setDetailsOpen(false);
    closeButtonRef.current?.focus();
  }, [bot.bot_id]);

  useEscapeClose(true, onClose, () =>
    document.querySelector<HTMLElement>(`[data-bot-strip-id="${bot.bot_id}"]`),
  );

  const resolvedThreadId = threadId ?? bot.thread_id;
  const role = botFaceRoleOf(bot.role, bot.bot_id);
  const state = botFaceStateOf(bot.state);
  const statusLabel = botStatusLabelOf(bot);
  const tone = botPillToneOf(bot.state);
  const pillClass =
    tone === "warn"
      ? "crew-fpill crew-fpill-warn"
      : tone === "idle"
        ? "crew-fpill crew-fpill-idle"
        : "crew-fpill";
  const modelLabel = roleConfig
    ? `${roleConfig.provider} · ${roleConfig.model}`
    : "Configured by profile";
  const resolvedWorktree = worktree ?? bot.worktree ?? transcript.threadMeta?.worktree?.branch ?? null;
  const resolvedOwnedPaths =
    ownedPaths && ownedPaths.length > 0
      ? ownedPaths
      : bot.owned_paths && bot.owned_paths.length > 0
        ? bot.owned_paths
        : undefined;
  const scopeLabel =
    resolvedWorktree ??
    (resolvedOwnedPaths && resolvedOwnedPaths.length > 0
      ? resolvedOwnedPaths.join(", ")
      : roleConfig?.isolatedWorktree
        ? "Isolated worktree"
        : "Shared workspace");
  const rawContextPercent = contextPercent ?? bot.context_percent ?? null;
  const pct =
    typeof rawContextPercent === "number" && Number.isFinite(rawContextPercent)
      ? Math.min(100, Math.max(0, Math.round(rawContextPercent)))
      : null;
  const waitingToStart = bot.state === "queued" || bot.state === "dormant";
  const contextFallback = waitingToStart ? "Waiting to start" : "Not reported yet";
  const stripContextChip =
    pct !== null ? `Context ${pct}%` : waitingToStart ? "Waiting to start" : null;
  const canStop = Boolean(onStop && isBotActiveState(bot.state));

  return (
    <>
      {overlay ? (
        <button
          type="button"
          className="crew-drawer-scrim"
          tabIndex={-1}
          aria-label="Dismiss bot session drawer"
          onClick={onClose}
        />
      ) : null}
      <aside
        className={overlay ? "crew-drawer crew-drawer-overlay" : "crew-drawer"}
        aria-label={`${bot.bot_name} bot session drawer`}
      >
        <div className="crew-dhd">
          <div className="crew-dhd-main">
            <BotFace role={role} state={state} size={24} halo animated={animated} />
            <span className="crew-dhd-name">{bot.bot_name}</span>
            <span className={pillClass}>
              <i className={botDotClassOf(role, bot.state)} aria-hidden="true" />
              {statusLabel}
            </span>
          </div>
          <div className="crew-dhd-actions">
            <IconButton
              label="Toggle session details"
              aria-expanded={detailsOpen}
              pressed={detailsOpen}
              onClick={() => setDetailsOpen((open) => !open)}
            >
              <Info size={15} aria-hidden />
            </IconButton>
            <IconButton label="View diff" onClick={() => onViewDiff?.()}>
              <FileDiff size={15} aria-hidden />
            </IconButton>
            {canStop ? (
              <IconButton
                label="Stop bot"
                className="crew-dhd-stop"
                onClick={() => onStop?.(bot.bot_id)}
              >
                <Square size={13} aria-hidden />
              </IconButton>
            ) : null}
            <IconButton ref={closeButtonRef} label="Close drawer" onClick={onClose}>
              <X size={15} aria-hidden />
            </IconButton>
          </div>
        </div>

        <div className="crew-dstrip" aria-label="Session summary">
          <span className="crew-dstrip-chip">{modelLabel}</span>
          <span className="crew-dstrip-sep" aria-hidden="true">·</span>
          <span className="crew-dstrip-chip">{scopeLabel}</span>
          {stripContextChip ? (
            <>
              <span className="crew-dstrip-sep" aria-hidden="true">·</span>
              <span className="crew-dstrip-chip">{stripContextChip}</span>
            </>
          ) : null}
        </div>

        {detailsOpen ? (
          <div className="crew-ddetails">
            <div className="crew-dmeta">
              <div className="crew-drow">
                <span>Model</span>
                <span className="crew-drow-val">{modelLabel}</span>
              </div>
              <div className="crew-drow">
                <span>{resolvedOwnedPaths ? "Owned paths" : "Worktree"}</span>
                <span className="crew-drow-val crew-drow-mono">{scopeLabel}</span>
              </div>
              <div className="crew-drow">
                <span>Queue depth</span>
                <span className="crew-drow-val crew-drow-mono">{bot.queue_depth}</span>
              </div>
              <div className="crew-drow">
                <span>Context</span>
                <span className="crew-drow-val">{pct !== null ? `${pct}%` : contextFallback}</span>
              </div>
              {pct !== null ? (
                <div
                  className="crew-dmeter"
                  role="progressbar"
                  aria-valuenow={pct}
                  aria-valuemin={0}
                  aria-valuemax={100}
                  aria-label="Context usage"
                >
                  <span className="crew-dmeter-bar" style={{ width: `${pct}%` }} />
                </div>
              ) : null}
            </div>

            {subWorkers && subWorkers.length > 0 ? (
              <div className="crew-dsub">
                <span className="crew-dlabel">Sub-workers (max depth 1)</span>
                <div className="crew-tcalls">
                  {subWorkers.map((worker) => (
                    <div key={worker.id} className="crew-tc">
                      <span className="crew-tc-code">{worker.label}</span>
                      <span>{worker.status}</span>
                    </div>
                  ))}
                </div>
              </div>
            ) : null}
          </div>
        ) : null}

        <BotSessionTranscript
          bot={bot}
          entries={transcript.entries}
          decidingApprovalIds={transcript.decidingApprovalIds}
          approvalErrors={transcript.approvalErrors}
          onDecideApproval={(id, allow) => void transcript.decideApproval(id, allow)}
        />

        <BotSessionComposer
          threadId={resolvedThreadId}
          projectId={projectId}
          bot={bot}
          onSent={transcript.addOptimisticMessage}
        />
      </aside>
    </>
  );
}
