import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, type ReactNode } from "react";
import type { Thread } from "../../../api/types";
import type { BotFaceShape } from "../../../generated/BotFaceShape";
import type { BotSessionState } from "../../../generated/BotSessionState";
import type { CrewBotRole } from "../../../generated/CrewBotRole";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import { botTabId, parseBotTab, useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import {
  BotFace,
  DEFAULT_BOT_FACE_STYLE,
  canonicalBotIdMatches,
  normalizeBotSilhouette,
  resolveBotColor,
  resolveConfiguredBotAvatar,
  resolveConfiguredFaceStyle,
  resolveCrewSubagentBot,
  resolveEffectiveRoles,
  stopThreadBot,
  useBotSessionFocus,
  useCrewFlag,
  useCrewProfiles,
  type BotRole,
  type BotState,
  type CrewGlobalDefaults,
  type CrewRosterEntryLike,
  type FocusedBotSession,
  type ProjectCrewProfile,
} from "../../crew";
import { botFaceRoleOf, botFaceStateOf, isDelegatedBotLive } from "./botMapping";
import { useBotStopDelivery } from "./continuity/useCrewStopQueue";
import { useConnection } from "../../../product/state/connection";
import { canAskChief } from "./AskChief";
import { BotSessionPanel } from "./BotSessionPanel";
import { isBotActiveState } from "./botSessionTypes";

const FACE_TO_WIRE_ROLE: Record<BotRole, CrewBotRole> = {
  builder: "builder",
  reviewer: "reviewer",
  designer: "designer",
  qa: "tester",
  researcher: "researcher",
  chief_of_staff: "architect",
  custom: "custom",
};

const ROLE_DEFAULT_SHAPE: Record<CrewBotRole, BotFaceShape> = {
  builder: "squircle",
  reviewer: "hex",
  researcher: "circle",
  designer: "circle",
  tester: "hex",
  architect: "arch",
  custom: "circle",
};

const ROLE_DEFAULT_COLOR: Record<CrewBotRole, string> = {
  builder: "#4F8EF7",
  reviewer: "#22C55E",
  researcher: "#0EA5E9",
  designer: "#A855F7",
  tester: "#F59E0B",
  architect: "#8B5CF6",
  custom: "#64748B",
};

function findBotInList(
  bots: readonly DelegatedBotSummary[],
  botId: string,
): DelegatedBotSummary | undefined {
  const exact = bots.find(
    (entry) => entry.bot_id === botId || entry.worker_thread_id === botId,
  );
  if (exact) return exact;
  const lower = botId.trim().toLowerCase();
  return bots.find((entry) => entry.bot_id.toLowerCase() === lower);
}

function sessionStateFromThread(thread: Thread): { state: BotSessionState; statusLabel: string } {
  const active = thread.active_run;
  if (active) {
    if (active.state === "awaiting_approval") {
      return { state: "paused", statusLabel: "Waiting on approval" };
    }
    if (active.state === "admitted") return { state: "queued", statusLabel: "Queued" };
    if (active.state === "starting") return { state: "acquiring", statusLabel: "Starting" };
    return { state: "executing", statusLabel: "Working" };
  }
  if (thread.last_run_state === "completed") return { state: "dormant", statusLabel: "Done" };
  if (thread.last_run_state === "failed") return { state: "dormant", statusLabel: "Failed" };
  if (thread.last_run_state === "cancelled" || thread.last_run_state === "interrupted") {
    return { state: "dormant", statusLabel: "Stopped" };
  }
  return { state: "dormant", statusLabel: "Idle" };
}

function sessionStateFromFocus(state: BotState | undefined, statusLabel?: string): {
  state: BotSessionState;
  statusLabel: string;
} {
  if (state === "working") return { state: "executing", statusLabel: statusLabel || "Working" };
  if (state === "thinking") return { state: "acquiring", statusLabel: statusLabel || "Starting" };
  if (state === "compacting") return { state: "compacting", statusLabel: statusLabel || "Compacting" };
  if (state === "waiting") return { state: "paused", statusLabel: statusLabel || "Waiting on you" };
  if (state === "failed") return { state: "dormant", statusLabel: statusLabel || "Failed" };
  return { state: "dormant", statusLabel: statusLabel || "Done" };
}

function synthesizeFromWorkspaceThread(
  parentThreadId: string,
  botId: string,
  workspaceThreads: Readonly<Record<string, Thread>>,
  focusedBot: FocusedBotSession | null,
  roster: readonly CrewRosterEntryLike[],
  global: CrewGlobalDefaults,
  projectProfile: ProjectCrewProfile | undefined,
): DelegatedBotSummary | null {
  const focusedWorkerId =
    focusedBot &&
    (focusedBot.id === botId || focusedBot.workerThreadId === botId) &&
    focusedBot.workerThreadId
      ? focusedBot.workerThreadId
      : null;

  let best: { thread: Thread; botId: string; botName: string; role: CrewBotRole } | null = null;
  for (const candidate of Object.values(workspaceThreads)) {
    if (
      candidate.lifecycle?.relation !== "subagent" ||
      candidate.lifecycle?.parent_thread_id !== parentThreadId ||
      candidate.lifecycle?.archived_at
    ) {
      continue;
    }
    const resolved = resolveCrewSubagentBot(candidate.title, roster);
    if (resolved?.isChief) continue;

    const directMatch =
      candidate.id === botId || (focusedWorkerId !== null && candidate.id === focusedWorkerId);
    const mentionMatch =
      resolved !== null &&
      (resolved.botId.toLowerCase() === botId.toLowerCase() ||
        canonicalBotIdMatches(resolved.botId, botId));

    if (!directMatch && !mentionMatch) continue;

    const replace =
      !best ||
      (candidate.active_run !== null && best.thread.active_run === null) ||
      (Boolean(candidate.active_run) === Boolean(best.thread.active_run) &&
        candidate.updated_at > best.thread.updated_at);
    if (replace) {
      best = {
        thread: candidate,
        botId: resolved ? resolved.botId : botId,
        botName: resolved ? resolved.botName : candidate.title || botId,
        role: resolved ? resolved.wireRole : "custom",
      };
    }
  }

  if (best) {
    const { state, statusLabel } = sessionStateFromThread(best.thread);
    return {
      thread_id: parentThreadId,
      bot_id: best.botId,
      bot_name: best.botName,
      role: best.role,
      face_shape: ROLE_DEFAULT_SHAPE[best.role],
      face_style: resolveConfiguredFaceStyle(global, projectProfile, botFaceRoleOf(best.role, best.botId), best.botId),
      face_color: ROLE_DEFAULT_COLOR[best.role],
      state,
      status_label: statusLabel,
      active_task_id: null,
      queue_depth: 0,
      worker_thread_id: best.thread.id,
      worktree: best.thread.worktree?.branch ?? null,
    };
  }

  if (
    focusedWorkerId &&
    focusedBot &&
    (!focusedBot.threadId || focusedBot.threadId === parentThreadId)
  ) {
    const wireRole = FACE_TO_WIRE_ROLE[focusedBot.role] ?? "custom";
    const { state, statusLabel } = sessionStateFromFocus(focusedBot.state, focusedBot.statusLabel);
    return {
      thread_id: parentThreadId,
      bot_id: focusedBot.id,
      bot_name: focusedBot.label ?? focusedBot.name ?? focusedBot.id,
      role: wireRole,
      face_shape: ROLE_DEFAULT_SHAPE[wireRole],
      face_style: focusedBot.faceStyle ?? resolveConfiguredFaceStyle(global, projectProfile, focusedBot.role, focusedBot.id),
      face_color: ROLE_DEFAULT_COLOR[wireRole],
      state,
      status_label: statusLabel,
      active_task_id: null,
      queue_depth: 0,
      worker_thread_id: focusedWorkerId,
      worktree: focusedBot.worktree ?? null,
    };
  }

  return null;
}

/**
 * Connects Crew bot sessions on a thread to native `bot:<botId>` tabs in `PanelHost`,
 * including sidebar focus navigation (`useBotSessionFocus`), TopBar bot strip selection,
 * and delegation card clicks.
 */
export function useThreadBotPanelTabs({
  threadId,
  thread,
  bots,
  onRefreshThread,
  onRefreshBots,
  onStopBot,
  goalActive = false,
}: {
  threadId: string;
  thread: Thread | undefined;
  bots: readonly DelegatedBotSummary[];
  onRefreshThread: (id: string) => Promise<void>;
  onRefreshBots?: () => void;
  onStopBot?: (botId: string, afterConfirmation: () => void) => Promise<unknown> | void;
  goalActive?: boolean;
}) {
  const deliver = useBotStopDelivery();
  const panelOpen = useUi((state) => state.panelOpen);
  const panelTab = useUi((state) => state.panelTab);
  const openPanelTab = useUi((state) => state.openPanelTab);
  const focusedBot = useBotSessionFocus((state) => state.focused);
  const workspaceThreads = useWorkspace((state) => state.threads);
  const crewEnabled = useCrewFlag();
  const global = useCrewProfiles((state) => state.global);
  const animated = global.botAnimations !== "off";
  const projectProfile = useCrewProfiles((state) =>
    thread?.project_id ? state.projects[thread.project_id] : undefined,
  );
  const roster = useMemo(
    () => resolveEffectiveRoles(global, projectProfile),
    [global, projectProfile],
  );
  const consumedFocusRef = useRef<typeof focusedBot>(null);
  const lastRefreshKeyRef = useRef<string | null>(null);
  const lastKnownBotsRef = useRef<{
    threadId: string;
    byKey: Map<string, DelegatedBotSummary>;
  }>({ threadId, byKey: new Map() });

  useEffect(() => {
    if (lastKnownBotsRef.current.threadId !== threadId) {
      lastKnownBotsRef.current = { threadId, byKey: new Map() };
    }
    const cache = lastKnownBotsRef.current.byKey;
    for (const entry of bots) {
      cache.set(entry.bot_id, entry);
      cache.set(entry.bot_id.toLowerCase(), entry);
      if (entry.worker_thread_id) cache.set(entry.worker_thread_id, entry);
    }
  }, [threadId, bots]);

  const activeBotId = panelOpen && panelTab ? parseBotTab(panelTab) : null;
  const activeBot = activeBotId ? findBotInList(bots, activeBotId) : undefined;
  const hasFocusedBot = focusedBot ? Boolean(findBotInList(bots, focusedBot.id)) : false;

  const recovery = focusedBot?.parentThreadId === threadId ? focusedBot.recovery : undefined;
  const connected = useConnection((state) => !state.remote && !state.offline && !state.serviceDown);
  const allowed = useWorkspace((state) => Boolean(recovery && focusedBot?.workerThreadId &&
    !state.missingThreads[focusedBot.workerThreadId] &&
    canAskChief(state, threadId, recovery.projectId, focusedBot.workerThreadId)));
  const current = recovery && focusedBot && bots.find((bot) => bot.bot_id === focusedBot.id);
  const expired = Boolean(recovery && (!connected || !allowed || thread?.project_id !== recovery.projectId ||
    !current || current.thread_id !== threadId || current.state === "retired" ||
    current.worker_thread_id !== focusedBot?.workerThreadId || current.attempt_id !== recovery.attemptId ||
    (current.active_task_id && current.active_task_id !== recovery.attemptId)));

  useLayoutEffect(() => {
    if (!recovery || !focusedBot || (!expired && activeBotId === focusedBot.id)) return;
    const ui = useUi.getState();
    const tab = botTabId(focusedBot.id);
    const closed = !ui.panelTabOrder.includes(tab) || !ui.panelOpen;

    if (useBotSessionFocus.getState().focused === focusedBot) useBotSessionFocus.getState().clear();
    if (ui.layoutKey === recovery.layoutKey && (activeBotId === focusedBot.id || closed)) recovery.returnFocus();
  }, [recovery, focusedBot, expired, activeBotId]);

  const resolveBotForTab = useCallback(
    (botId: string): DelegatedBotSummary | undefined => {
      if (recovery && focusedBot?.id === botId) return expired ? undefined : current ?? undefined;
      const live = findBotInList(bots, botId);
      if (live) return live;
      if (lastKnownBotsRef.current.threadId === threadId) {
        const cached =
          lastKnownBotsRef.current.byKey.get(botId) ??
          lastKnownBotsRef.current.byKey.get(botId.toLowerCase());
        if (cached) return cached;
      }
      return (
        synthesizeFromWorkspaceThread(threadId, botId, workspaceThreads, focusedBot, roster, global, projectProfile) ??
        undefined
      );
    },
    [bots, threadId, workspaceThreads, focusedBot, roster, global, projectProfile, recovery, expired, current],
  );

  useEffect(() => {
    if (expired || !activeBotId || !onRefreshBots) {
      lastRefreshKeyRef.current = null;
      return;
    }
    const needsRefresh =
      !activeBot || (!activeBot.worker_thread_id && isBotActiveState(activeBot.state));
    if (!needsRefresh) {
      lastRefreshKeyRef.current = null;
      return;
    }
    const refreshKey = `${threadId}:${activeBotId}:${activeBot ? activeBot.state : "missing"}`;
    if (lastRefreshKeyRef.current === refreshKey) return;
    lastRefreshKeyRef.current = refreshKey;
    onRefreshBots();
  }, [activeBotId, activeBot, threadId, onRefreshBots, expired]);

  useEffect(() => {
    if (!focusedBot || !focusedBot.id || focusedBot.recovery) {
      consumedFocusRef.current = null;
      return;
    }
    const targetThread = focusedBot.threadId ?? focusedBot.parentThreadId;
    if (targetThread === threadId && (crewEnabled || hasFocusedBot)) {
      consumedFocusRef.current = focusedBot;
      openPanelTab(botTabId(focusedBot.id));
    }
  }, [focusedBot, threadId, crewEnabled, hasFocusedBot, openPanelTab]);

  useEffect(() => {
    if (!focusedBot || consumedFocusRef.current !== focusedBot) return;
    const targetThread = focusedBot.threadId ?? focusedBot.parentThreadId;
    if (targetThread !== threadId) return;
    const { panelOpen: liveOpen, panelTab: liveTab } = useUi.getState();
    const liveBotId = liveOpen && liveTab ? parseBotTab(liveTab) : null;
    if (liveBotId !== focusedBot.id) {
      consumedFocusRef.current = null;
      useBotSessionFocus.getState().clear();
    }
  }, [activeBotId, focusedBot, threadId]);

  const openBotTab = useCallback(
    (botId: string) => {
      openPanelTab(botTabId(botId));
    },
    [openPanelTab],
  );

  const botTabMeta = useCallback(
    (botId: string): { label: string; icon: ReactNode } | null => {
      const bot = resolveBotForTab(botId);
      if (bot) {
        const role = botFaceRoleOf(bot.role, bot.bot_id);
        const state = botFaceStateOf(bot);
        const avatar = resolveConfiguredBotAvatar(global, projectProfile, role, bot.bot_id, {
          face_shape: bot.face_shape,
          face_color: bot.face_color,
          face_style: bot.face_style ?? undefined,
          botName: bot.bot_name,
        });
        return {
          label: bot.bot_name,
          icon: (
            <BotFace
              role={role}
              faceStyle={avatar.faceStyle}
              shape={avatar.silhouetteShape}
              color={avatar.colorHex}
              phaseSeed={bot.bot_id}
              state={state}
              size={16}
              animated={animated}
            />
          ),
        };
      }
      if (focusedBot && !focusedBot.recovery && (focusedBot.id === botId || focusedBot.workerThreadId === botId)) {
        const focusedStyle = focusedBot.faceStyle ?? DEFAULT_BOT_FACE_STYLE;
        const focusedColor = resolveBotColor(focusedBot.color, focusedBot.role);
        return {
          label: focusedBot.label ?? focusedBot.name ?? botId,
          icon: (
            <BotFace
              role={focusedBot.role}
              faceStyle={focusedStyle}
              shape={focusedStyle === "mochi" ? normalizeBotSilhouette(focusedBot.shape, focusedBot.role) : undefined}
              color={focusedColor.bg}
              phaseSeed={focusedBot.id}
              state={focusedBot.state ?? "idle"}
              size={16}
              animated={animated}
            />
          ),
        };
      }
      return null;
    },
    [resolveBotForTab, focusedBot, animated, global, projectProfile],
  );

  const renderBotTab = useCallback(
    (botId: string): ReactNode => {
      if (!thread) return null;
      const bot = resolveBotForTab(botId);
      if (!bot) {
        return (
          <div className="crew-bpanel" role="region" aria-label="Bot session">
            <div className="crew-dbody">
              <div className="crew-bskel" role="status" aria-busy="true" aria-label="Loading bot session">
                <span className="crew-bskel-line" aria-hidden="true" />
                <span className="crew-bskel-line crew-bskel-line-short" aria-hidden="true" />
              </div>
            </div>
          </div>
        );
      }
      return (
        <BotSessionPanel
          key={`${thread.id}:${bot.bot_id}`}
          bot={bot}
          threadId={thread.id}
          projectId={thread.project_id}
          worktree={bot.worktree ?? thread.worktree?.branch ?? null}
          subagents={bot.subagents}
          helpers={bot.helpers}
          onStop={bots.includes(bot) && isDelegatedBotLive(bot) ? (targetBotId) => {
            const failed = () => useUi.getState().pushToast("Couldn’t stop " + bot.bot_name + ". Try again.");
            const refresh = async () => {
              try {
                onRefreshBots?.();
                await onRefreshThread(thread.id);
              } catch {
                useUi.getState().pushToast("Couldn’t refresh this chat.");
              }
            };
            const stop = onStopBot
              ? onStopBot(targetBotId, refresh)
              : deliver(thread.id, targetBotId, () => stopThreadBot(thread.id, targetBotId));
            if (stop) void stop.then(refresh, failed);
          } : undefined}
          onRefreshBots={onRefreshBots}
          onViewDiff={() => openPanelTab("diff")}
          goalActive={goalActive}
        />
      );
    },
    [resolveBotForTab, thread, bots, deliver, onStopBot, onRefreshBots, onRefreshThread, openPanelTab, goalActive],
  );

  return {
    activeBotId,
    openBotTab,
    botTabMeta,
    renderBotTab,
  };
}
