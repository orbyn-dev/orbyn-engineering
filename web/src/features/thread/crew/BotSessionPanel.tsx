import { FileDiff, Info, Square } from "lucide-react";
import { useEffect, useState } from "react";
import { useModelStore } from "../../../product/state/modelStore";
import { ProviderLogo } from "../../../product/ui/ProviderLogo";
import { IconButton } from "../../../ui/controls";
import { BotFace, formatCrewModelLabel, toWireProvider, useCrewProfiles } from "../../crew";
import {
  botDotClassOf,
  botFaceRoleOf,
  botFaceStateOf,
  botPillToneOf,
  botStatusLabelOf,
} from "./botMapping";
import { BotHelpersSection } from "./BotHelpersSection";
import { BotSessionComposer } from "./BotSessionComposer";
import { BotSessionTranscript } from "./BotSessionTranscript";
import {
  isBotActiveState,
  type BotSessionPanelProps,
  type BotSubWorkerItem,
  type BotToolCallItem,
  type DelegatedBotSummaryExt,
} from "./botSessionTypes";
import { useBotSessionTranscript } from "./useBotSessionTranscript";
import "./crewThread.css";

export type { BotSessionPanelProps, BotSubWorkerItem, BotToolCallItem, DelegatedBotSummaryExt };

/** Flush interactive Bot Session view rendered inside a `PanelHost` `bot:<botId>` tab. */
export function BotSessionPanel({
  bot,
  threadId,
  projectId,
  worktree,
  ownedPaths,
  contextPercent,
  subagents,
  helpers,
  subWorkers,
  toolCalls,
  onStop,
  onViewDiff,
}: BotSessionPanelProps) {
  const [detailsOpen, setDetailsOpen] = useState(false);
  const profile = useCrewProfiles((state) => state.projects[projectId]);
  const globalRoles = useCrewProfiles((state) => state.global.roles);
  const animated = useCrewProfiles((state) => state.global.botAnimations !== "off");
  const roleConfig = (profile?.roles ?? globalRoles).find(
    (entry) => entry.id === bot.bot_id || entry.name.toLowerCase() === bot.bot_name.toLowerCase(),
  );

  const transcript = useBotSessionTranscript(bot, toolCalls);

  const resolvedThreadId = threadId ?? bot.thread_id;

  useEffect(() => {
    setDetailsOpen(false);
  }, [resolvedThreadId, bot.bot_id]);
  const role = botFaceRoleOf(bot.role, bot.bot_id);
  const state = botFaceStateOf(bot);
  const statusLabel = botStatusLabelOf(bot);
  const tone = botPillToneOf(bot);
  const pillClass =
    tone === "err"
      ? "crew-fpill crew-fpill-err"
      : tone === "warn"
        ? "crew-fpill crew-fpill-warn"
        : tone === "idle"
          ? "crew-fpill crew-fpill-idle"
          : "crew-fpill";
  const roleWireProvider = roleConfig ? toWireProvider(roleConfig.provider) : null;
  const liveModels = useModelStore((state) =>
    roleWireProvider ? state.byEngine[roleWireProvider]?.models : undefined,
  );
  const formattedModel = roleConfig
    ? formatCrewModelLabel(roleConfig.model, liveModels)
    : null;
  const modelLabel = roleConfig
    ? `${roleConfig.provider} · ${formattedModel}`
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
  const resolvedSubagents = subagents !== undefined ? subagents : (bot.subagents ?? null);
  const resolvedHelpers = helpers !== undefined ? helpers : bot.helpers;
  const hasStructuredHelpers =
    (resolvedHelpers !== undefined && resolvedHelpers.length > 0) ||
    resolvedSubagents === "not_reported";

  return (
    <div className="crew-bpanel" role="region" aria-label={`${bot.bot_name} bot session`}>
      <div className="crew-dhd">
        <div className="crew-dhd-main">
          <BotFace role={role} state={state} size={24} halo animated={animated} />
          <span className="crew-dhd-name">{bot.bot_name}</span>
          <span className={pillClass}>
            <i className={botDotClassOf(role, bot)} aria-hidden="true" />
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
        </div>
      </div>

      <div className="crew-dstrip" aria-label="Session summary">
        <span className="crew-dstrip-chip">
          {roleConfig ? (
            <span className="crew-dstrip-model">
              <ProviderLogo provider={roleConfig.provider} size={14} decorative />
              <span>{formattedModel}</span>
            </span>
          ) : (
            modelLabel
          )}
        </span>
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
              <span className="crew-drow-val">
                {roleConfig ? (
                  <span className="crew-dmeta-model">
                    <ProviderLogo provider={roleConfig.provider} size={14} decorative />
                    <span>{`${formattedModel} · ${roleConfig.provider}`}</span>
                  </span>
                ) : (
                  modelLabel
                )}
              </span>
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

          <BotHelpersSection subagents={resolvedSubagents} helpers={resolvedHelpers} />

          {!hasStructuredHelpers && subWorkers && subWorkers.length > 0 ? (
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
        runs={transcript.runs}
        runningTools={transcript.runningTools}
        toolHeartbeat={transcript.toolHeartbeat}
        live={transcript.live}
        loading={transcript.loading}
        fallbackToolCalls={transcript.fallbackToolCalls}
        fallbackSummary={transcript.fallbackSummary}
        fallbackError={transcript.fallbackError}
      />

      <BotSessionComposer
        threadId={resolvedThreadId}
        projectId={projectId}
        bot={bot}
        onSent={transcript.addOptimisticMessage}
      />
    </div>
  );
}
