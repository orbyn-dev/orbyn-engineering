import { useCallback, useEffect, useRef, type ReactNode } from "react";
import type { Thread } from "../../../api/types";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import { botTabId, parseBotTab, useUi } from "../../../product/state/ui";
import {
  BotFace,
  stopThreadBot,
  useBotSessionFocus,
  useCrewFlag,
  useCrewProfiles,
} from "../../crew";
import { botFaceRoleOf, botFaceStateOf } from "./botMapping";
import { BotSessionPanel } from "./BotSessionPanel";
import { isBotActiveState } from "./botSessionTypes";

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
}: {
  threadId: string;
  thread: Thread | undefined;
  bots: readonly DelegatedBotSummary[];
  onRefreshThread: (id: string) => Promise<void>;
  onRefreshBots?: () => void;
  onStopBot?: (botId: string) => Promise<unknown> | void;
}) {
  const panelOpen = useUi((state) => state.panelOpen);
  const panelTab = useUi((state) => state.panelTab);
  const openPanelTab = useUi((state) => state.openPanelTab);
  const togglePanel = useUi((state) => state.togglePanel);
  const focusedBot = useBotSessionFocus((state) => state.focused);
  const crewEnabled = useCrewFlag();
  const animated = useCrewProfiles((state) => state.global.botAnimations !== "off");
  const consumedFocusRef = useRef<typeof focusedBot>(null);
  const lastRefreshKeyRef = useRef<string | null>(null);

  const activeBotId = panelOpen && panelTab ? parseBotTab(panelTab) : null;
  const activeBot = activeBotId ? bots.find((entry) => entry.bot_id === activeBotId) : undefined;
  const hasFocusedBot = focusedBot ? bots.some((entry) => entry.bot_id === focusedBot.id) : false;

  useEffect(() => {
    if (!activeBotId || !onRefreshBots) {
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
  }, [activeBotId, activeBot, threadId, onRefreshBots]);

  useEffect(() => {
    if (!focusedBot || !focusedBot.id) {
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

  const selectStripBot = useCallback(
    (botId: string | null) => {
      if (botId === null) {
        if (activeBotId) togglePanel(botTabId(activeBotId));
        return;
      }
      openPanelTab(botTabId(botId));
    },
    [activeBotId, openPanelTab, togglePanel],
  );

  const botTabMeta = useCallback(
    (botId: string): { label: string; icon: ReactNode } | null => {
      const bot = bots.find((entry) => entry.bot_id === botId);
      if (bot) {
        const role = botFaceRoleOf(bot.role, bot.bot_id);
        const state = botFaceStateOf(bot);
        return {
          label: bot.bot_name,
          icon: <BotFace role={role} state={state} size={16} animated={animated} />,
        };
      }
      if (focusedBot && focusedBot.id === botId) {
        return {
          label: focusedBot.label ?? focusedBot.name ?? botId,
          icon: (
            <BotFace
              role={focusedBot.role}
              state={focusedBot.state ?? "idle"}
              size={16}
              animated={animated}
            />
          ),
        };
      }
      return null;
    },
    [bots, focusedBot, animated],
  );

  const renderBotTab = useCallback(
    (botId: string): ReactNode => {
      if (!thread) return null;
      const bot = bots.find((entry) => entry.bot_id === botId);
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
          onStop={(targetBotId) => {
            const stop = onStopBot
              ? Promise.resolve(onStopBot(targetBotId))
              : stopThreadBot(thread.id, targetBotId);
            void stop
              .then(() => {
                onRefreshBots?.();
                return onRefreshThread(thread.id);
              })
              .catch(() => undefined);
          }}
          onViewDiff={() => openPanelTab("diff")}
        />
      );
    },
    [bots, thread, onStopBot, onRefreshBots, onRefreshThread, openPanelTab],
  );

  return {
    activeBotId,
    openBotTab,
    selectStripBot,
    botTabMeta,
    renderBotTab,
  };
}
