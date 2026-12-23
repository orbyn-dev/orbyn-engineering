import { ChevronRight, Square, Target } from "lucide-react";
import { useId, useState } from "react";
import type { Thread } from "../../../api/types";
import { routeHref } from "../../../product/state/route";
import { LinkButton } from "../../../ui/controls";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { CrewPolicyRead } from "../../../generated/CrewPolicyRead";
import { BotFace, DEFAULT_BOT_FACE_STYLE, botAllStopKey, botStopKey, isPendingStop, resolveConfiguredBotAvatar, useCrewFlag, useCrewProfiles, usePendingStop, usePendingStopsRevision } from "../../crew";
import { useWorkspace } from "../../../product/state/workspace";
import {
  botDotClassOf,
  botFaceRoleOf,
  botFaceStateOf,
  botPillToneOf,
  isDelegatedBotLive,
  botStatusLabelOf,
} from "./botMapping";
import { useConnectionKind } from "../../../product/state/connection";
import { useUi } from "../../../product/state/ui";
import { useStripHandoff } from "./useStripHandoff";
import type { LiveHandoff } from "./liveHandoff";
import { useSessionReactions } from "./session/sessionMotion";
import { useThreadSessionView } from "./session/useThreadSessionView";
import { workerSummary } from "./delegation/workerSummary";
import { RunStateCard, type WorkerRunRead } from "./continuity/RunStateCard";
import { BotMentionText } from "./studio/BotMentionText";
import "./crewThread.css";
import "./studio/studioTimeline.css";

export function CrewGoalLink({ thread, state }: { thread: Thread; state: string }) {
  return (
    <LinkButton
      small
      tone="quiet"
      href={routeHref({ name: "crew", tab: "activity", repo: thread.project_id, goal: thread.id })}
      icon={<Target size={14} aria-hidden />}
    >
      See parallel runs · {state === "plan_failed" ? "planning failed" : state}
    </LinkButton>
  );
}

/** One live disclosure. Expanded participants open their existing session in the side panel. */
export function ThreadDelegationCard({
  bots,
  threadId,
  worktreeByBotId,
  handoff,
  selectedBotId,
  onSelectBot,
  onStopAll,
  onStopBot,
  onContinueBot,
  policy,
  goalState,
}: {
  bots: readonly DelegatedBotSummary[];
  /** The parent thread; when given, session-view transitions drive row reactions (attempt/question/failure/verified ids). */
  threadId?: string;
  handoff?: LiveHandoff;
  selectedBotId?: string | null;
  worktreeByBotId?: Readonly<Record<string, string | null | undefined>>;
  onSelectBot: (botId: string) => void;
  onStopAll?: () => Promise<unknown> | void;
  onStopBot?: (botId: string) => Promise<unknown> | void;
  onContinueBot?: (worker: WorkerRunRead) => void;
  /** P0 A thread policy when the bots read answered; the session view policy is the fallback. */
  policy?: CrewPolicyRead | null;
  /** Goal state for the run-state card copy. */
  goalState?: string | null;
}) {
  const id = useId();
  const [expanded, setExpanded] = useState(false);
  usePendingStopsRevision();
  const pendingStopAll = usePendingStop(threadId ? botAllStopKey(threadId) : null);
  const [localStoppingAll, setLocalStoppingAll] = useState(false);
  const stoppingAll = pendingStopAll || localStoppingAll;
  const [stopFailed, setStopFailed] = useState(false);
  const crewPreview = useCrewFlag();
  const globalProfile = useCrewProfiles((state) => state.global);
  const projectId = useWorkspace((state) => (threadId ? state.threads[threadId]?.project_id : undefined));
  const projectProfile = useCrewProfiles((state) => (projectId ? state.projects[projectId] : undefined));
  const profileMotion = globalProfile.botAnimations !== "off";
  const uiMotion = useUi((state) => state.botAnimations && state.botAnimMode !== "off");
  const offline = useConnectionKind();
  const animated = profileMotion && uiMotion && !offline;
  const { workers, primary, label, waiting, live } = workerSummary(bots);
  const { root, reaction } = useStripHandoff(bots, handoff, animated && expanded);
  // Refresh the session view when a bot state changes so attempt/question/failure ids arrive promptly.
  const sessionToken = bots.map((bot) => bot.bot_id + ":" + bot.state + ":" + (bot.active_task_id ?? "")).join("|");
  // Only Crew threads with bots read the session view; an ordinary thread never polls a Crew route.
  const sessionRead = useThreadSessionView(crewPreview && bots.length > 0 && threadId ? threadId : "", sessionToken);
  const sessionReactions = useSessionReactions(threadId ?? "", sessionRead.view);
  const openPanelTab = useUi((state) => state.openPanelTab);
  if (!primary) return null;

  const handleStopAll = async () => {
    if (!onStopAll || stoppingAll || offline) return;
    setLocalStoppingAll(true);
    setStopFailed(false);
    try {
      await onStopAll();
    } catch {
      setStopFailed(true);
    } finally {
      setLocalStoppingAll(false);
    }
  };
  const primaryRole = botFaceRoleOf(primary.role, primary.bot_id);
  const primaryAvatar = resolveConfiguredBotAvatar(globalProfile, projectProfile, primaryRole, primary.bot_id, {
    face_shape: primary.face_shape,
    face_color: primary.face_color,
    face_style: primary.face_style ?? DEFAULT_BOT_FACE_STYLE,
    botName: primary.bot_name,
  });
  const action = primary.active_tool_calls?.find((tool) => tool.running);
  const headline = botFaceStateOf(primary) === "working"
    ? primary.bot_name + " · " + (action?.label || botStatusLabelOf(primary))
    : primary.bot_name;
  return (
    <>
    <RunStateCard
      policy={policy ?? sessionRead.view?.policy ?? null}
      workers={sessionRead.view?.workers ?? []}
      goalState={goalState}
      live={live > 0}
      onContinue={onContinueBot ?? ((worker) => { if (worker.bot_id) onSelectBot(worker.bot_id); })}
      canStop={(worker) => !offline && bots.some((bot) =>
        bot.bot_id === worker.bot_id && isDelegatedBotLive(bot)
        && (!threadId || bot.thread_id === threadId)
        && (!worker.worker_thread_id || bot.worker_thread_id === worker.worker_thread_id)
        && (!worker.task_id || bot.active_task_id === worker.task_id || (bot.state === "paused" && !bot.active_task_id))
      )}
      stopPending={(worker) =>
        Boolean(threadId && (isPendingStop(botAllStopKey(threadId)) || (worker.bot_id && isPendingStop(botStopKey(threadId, worker.bot_id)))))
      }
      onStop={onStopBot ? async (worker) => {
        if (!worker.bot_id) return;
        try {
          await onStopBot(worker.bot_id);
        } catch {
          useUi.getState().pushToast("Couldn’t stop " + (worker.bot_name ?? "this worker") + ". Try again.");
        }
      } : undefined}
      onReviewChanges={() => openPanelTab("diff")}
    />
    <div className="crew-delcard" role="region" aria-label="Delegated bots">
      <div className="crew-delhead">
        <button type="button" className="crew-disclosure" aria-expanded={expanded} aria-controls={id}
          aria-label={headline + " · " + label} onClick={() => setExpanded(!expanded)}>
          <BotFace role={primaryRole} faceStyle={primaryAvatar.faceStyle} shape={primaryAvatar.silhouetteShape} color={primaryAvatar.colorHex} state={botFaceStateOf(primary)}
            size={28} halo phaseSeed={primary.bot_id} animated={animated && !expanded} activity={action?.kind}
            reaction={sessionReactions[primary.bot_id]} />
          <span className="crew-delhead-title">{headline}</span>
          <span className="crew-run-counts" role="status" aria-atomic="true">{label}</span>
          <ChevronRight size={14} aria-hidden />
        </button>
        {waiting ? (
          <button type="button" className="text-action" aria-label={"Review " + waiting.bot_name}
            onClick={() => onSelectBot(waiting.bot_id)}>Review</button>
        ) : null}
        {onStopAll && live > 0 ? (
          <button type="button" className="crew-stop-all" disabled={stoppingAll || !!offline}
            title={"Stop all delegated bots (" + live + ")"} onClick={() => void handleStopAll()}>
            <Square size={11} aria-hidden />
            <span>{stoppingAll ? "Stopping…" : "Stop all"}</span>
          </button>
        ) : null}
      </div>
      {stopFailed && live > 0 ? <p className="field-error" role="alert">Couldn’t stop all bots. Try Stop all again.</p> : null}
      <div id={id} ref={root} hidden={!expanded}>
        {expanded && workers.map((bot) => {
          const gesture = reaction(bot.bot_id) ?? sessionReactions[bot.bot_id];
          const selected = bot.bot_id === selectedBotId;
          const active = bot.active_tool_calls?.find((tool) => tool.running);
          const detail = botFaceStateOf(bot) === "working" ? active?.label : !isDelegatedBotLive(bot) ? bot.last_summary : null;
          const role = botFaceRoleOf(bot.role, bot.bot_id);
          const botAvatar = resolveConfiguredBotAvatar(globalProfile, projectProfile, role, bot.bot_id, {
            face_shape: bot.face_shape,
            face_color: bot.face_color,
            face_style: bot.face_style ?? DEFAULT_BOT_FACE_STYLE,
            botName: bot.bot_name,
          });
          const state = botFaceStateOf(bot);
          const statusLabel = botStatusLabelOf(bot);
          const tone = botPillToneOf(bot);
          const pillClass =
            tone === "err"
              ? "crew-fpill crew-fpill-err crew-fpill-end"
              : tone === "warn"
                ? "crew-fpill crew-fpill-warn crew-fpill-end"
                : tone === "idle"
                  ? "crew-fpill crew-fpill-idle crew-fpill-end"
                  : "crew-fpill crew-fpill-end";
          const rawWorktree = worktreeByBotId?.[bot.bot_id] ?? bot.worktree ?? null;
          const worktree =
            rawWorktree && (/^(\/|[A-Za-z]:[\\/])/.test(rawWorktree))
              ? (rawWorktree.split(/[\\/]/).filter(Boolean).pop() ?? rawWorktree)
              : rawWorktree;
          return (
            <button
              key={bot.bot_id}
              type="button"
              className="crew-delrow"
              aria-current={selected || undefined}
              aria-label={"Open " + bot.bot_name + " session · " + statusLabel}
              aria-description={[detail, worktree].filter(Boolean).join(" · ") || undefined}
              data-bot-strip-id={bot.bot_id}
              onClick={() => onSelectBot(bot.bot_id)}
            >
              <BotFace role={role} faceStyle={botAvatar.faceStyle} shape={botAvatar.silhouetteShape} color={botAvatar.colorHex} state={state} size={28} halo phaseSeed={bot.bot_id}
                reaction={gesture} activity={active?.kind}
                animated={animated && (Boolean(gesture) || (selectedBotId ?? primary.bot_id) === bot.bot_id)} />
              <span className="crew-delrow-name">{bot.bot_name}</span>
              {detail && detail !== statusLabel ? <span className="crew-delrow-task"><BotMentionText text={detail} /></span> : null}
              {worktree ? <span className="crew-worktree-pill">{worktree}</span> : null}
              <span className={pillClass}>
                <i className={botDotClassOf(role, bot)} aria-hidden="true" />
                {statusLabel}
              </span>
            </button>
          );
        })}
      </div>
    </div>
    </>
  );
}
