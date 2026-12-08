import { Eye, FileEdit, Square, X } from "lucide-react";
import { useEffect, useRef } from "react";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import { Button, IconButton } from "../../../ui/controls";
import { useEscapeClose } from "../../../ui/useEscapeClose";
import { BotFace, useCrewProfiles } from "../../crew";
import {
  botDotClassOf,
  botFaceRoleOf,
  botFaceStateOf,
  botPillToneOf,
  botStatusLabelOf,
} from "./botMapping";
import "./crewThread.css";

export interface BotToolCallItem {
  id: string;
  kind: "read" | "edit" | "run";
  label: string;
  running?: boolean;
}

export interface BotSubWorkerItem {
  id: string;
  label: string;
  status: string;
  depth: 1;
}

/** 320px slide-over Bot Session drawer mounted in ThreadView `.thread-layout`. */
export function BotSessionDrawer({
  bot,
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
  bot: DelegatedBotSummary;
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
  const profile = useCrewProfiles((state) => state.projects[projectId]);
  const globalRoles = useCrewProfiles((state) => state.global.roles);
  const animated = useCrewProfiles((state) => state.global.botAnimations !== "off");
  const roleConfig = (profile?.roles ?? globalRoles).find(
    (entry) => entry.id === bot.bot_id || entry.name.toLowerCase() === bot.bot_name.toLowerCase(),
  );

  useEffect(() => {
    closeButtonRef.current?.focus();
  }, [bot.bot_id]);

  useEscapeClose(true, onClose, () =>
    document.querySelector<HTMLElement>(`[data-bot-strip-id="${bot.bot_id}"]`),
  );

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
  const scopeLabel =
    worktree ??
    (ownedPaths && ownedPaths.length > 0 ? ownedPaths.join(", ") : roleConfig?.isolatedWorktree ? "Isolated worktree" : "Shared workspace");
  const pct =
    typeof contextPercent === "number" && Number.isFinite(contextPercent)
      ? Math.min(100, Math.max(0, Math.round(contextPercent)))
      : null;
  const contextFallback =
    bot.state === "queued" || bot.state === "dormant" ? "Waiting to start" : "Not reported yet";
  const calls: readonly BotToolCallItem[] =
    toolCalls && toolCalls.length > 0
      ? toolCalls
      : bot.state === "executing"
        ? [
            { id: "tc-active", kind: "run", label: bot.active_task_id ?? statusLabel, running: true },
          ]
        : [];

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
        <BotFace role={role} state={state} size={40} halo animated={animated} />
        <span className="crew-dhd-name">{bot.bot_name}</span>
        <span className={pillClass}>
          <i className={botDotClassOf(role, bot.state)} aria-hidden="true" />
          {statusLabel}
        </span>
        <span className="crew-dhd-close">
          <IconButton ref={closeButtonRef} label="Close drawer" onClick={onClose}>
            <X size={15} aria-hidden />
          </IconButton>
        </span>
      </div>

      <div className="crew-dbody">
        <div className="crew-dmeta">
          <div className="crew-drow">
            <span>Model</span>
            <span className="crew-drow-val">{modelLabel}</span>
          </div>
          <div className="crew-drow">
            <span>{ownedPaths && ownedPaths.length > 0 ? "Owned paths" : "Worktree"}</span>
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
            <div className="crew-dmeter" role="progressbar" aria-valuenow={pct} aria-valuemin={0} aria-valuemax={100} aria-label="Context usage">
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

        <span className="crew-dlabel">Tool calls</span>
        <div className="crew-tcalls">
          {calls.length === 0 ? (
            <div className="crew-tc">
              <span>No active tool calls</span>
            </div>
          ) : (
            calls.map((call) => (
              <div key={call.id} className="crew-tc">
                {call.running ? (
                  <span className="crew-spin-sm" aria-hidden="true" />
                ) : call.kind === "edit" ? (
                  <FileEdit size={13} aria-hidden />
                ) : (
                  <Eye size={13} aria-hidden />
                )}
                <code className="crew-tc-code">{call.label}</code>
              </div>
            ))
          )}
        </div>
      </div>

      <div className="crew-dfoot">
        <Button
          tone="danger"
          small
          disabled={!onStop}
          icon={<Square size={12} aria-hidden />}
          className="crew-dfoot-btn"
          onClick={() => onStop?.(bot.bot_id)}
        >
          Stop
        </Button>
        <Button
          tone="primary"
          small
          className="crew-dfoot-btn"
          onClick={() => onViewDiff?.()}
        >
          View diff
        </Button>
      </div>
    </aside>
    </>
  );
}
