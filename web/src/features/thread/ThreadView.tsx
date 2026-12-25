import { ShieldAlert } from "lucide-react";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import type { Project } from "../../api/types";
import { useLingering, useSettledAfter } from "../../lib/lingering";
import { useFocusView } from "../../product/shell/focusView";
import { panelOverlays, useLayoutWidth } from "../../lib/useLayout";
import { usePanelMotion } from "../../product/panels/panelAnimations";
import { useCommand } from "../../product/shell/shortcuts";
import { useSidebarDrawer } from "../../product/shell/sidebarDrawer";
import { markReachable, markUnreachable, useConnectionKind } from "../../product/state/connection";
import { routeHref } from "../../product/state/route";
import { useThreadLogs } from "../../product/state/threadLogs";
import { SESSION_TAB, useUi } from "../../product/state/ui";
import { engineById, useWorkspace } from "../../product/state/workspace";
import { StarterPrompts } from "../../product/ui/StarterPrompts";
import { Empty, ErrorState, Loading } from "../../product/ui/states";
import { LinkButton } from "../../ui/controls";
import { useEscapeClose } from "../../ui/useEscapeClose";
import { CrewSummaryCard, useBotSessionFocus, useCrewFlag } from "../crew";
import { FamilyPanel } from "../family";
import { DetailsPanel } from "./details/DetailsPanel";
import { SideThreadActions } from "./view/SideChatPanel";
import { AskChief, isHistoricalRecord } from "./crew/AskChief";
import { openActivityDetails, openAttentionTerminal, PanelHost, TaskGateBar, TerminalAttention, TerminalBar } from "../panels";
import { ArchivedBanner, CompactingStep } from "./ThreadStates";
import { Transcript } from "./Transcript";
import { ServiceDownBanner } from "./banners/ConnectionStatus";
import { ContextFullBanner, ImportedThreadMarker, LimitBanner, ThreadErrorBanner, isContextNearlyFull } from "./banners/ThreadBanners";
import { WorktreeSetupCard } from "./banners/WorktreeSetupCard";
import { Composer } from "./composer/Composer";
import { CrewGoalLink, ThreadDelegationCard } from "./crew/ThreadDelegationCard";
import { ChiefWorkLogView } from "./crew/chiefComms/ChiefWorkLogView";
import { hasChiefWorkLogData } from "./crew/chiefComms/chiefWorkLogModel";
import { isDelegatedBotLive } from "./crew/botMapping";
import { SessionPanel } from "./crew/session/SessionPanel";
import { ChiefPlanDock } from "./crew/todos/ChiefPlanDock";
import { CrewQuoteContext, liveBotTarget, quoteToBotAction } from "./crew/direct/quoteContext";
import { useThreadBotPanelTabs } from "./crew/useThreadBotPanelTabs";
import { useThreadCrewChannel } from "./crew/useThreadCrewChannel";
import { StopTaskDialog } from "./crew/continuity/StopTaskDialog";
import { clearLiveHumanStop, liveHumanStopOf, useLiveHumanStopsRevision } from "./crew/continuity/liveStop";
import { useCrewStopQueue } from "./crew/continuity/useCrewStopQueue";
import { cancelledRunStopView } from "../crew";
import { StoppedRunCard } from "./crew/continuity/StoppedRunCard";
import type { WorkerRunRead } from "./crew/continuity/RunStateCard";
import { postDirectBotMessage } from "./crew/session/sessionViewApi";
import { newClientMessageId } from "./crew/direct/directModel";
import { EarlierMessages } from "./earlier/EarlierMessages";
import { FavoriteEditorShortcut } from "./header/OpenInEditor";
import { ProjectActionShortcuts } from "./header/ProjectActionShortcuts";
import { composerSettled, useComposerDock } from "./heroTransition";
import { QuestionCard } from "./prompts/QuestionCard";
import { SubagentBar } from "./prompts/SubagentBar";
import { LedgerPin } from "./session/LedgerPin";
import { useVisit } from "./useVisit";
import { ThreadFind } from "./view/ThreadFind";
import { BackgroundWorkLine, GoalLine, RunStatusLine } from "./view/ThreadStatusLines";
import { TopBar } from "./view/ThreadTopBar";
import { useProactivePanels } from "./view/useProactivePanels";

export { TopBar } from "./view/ThreadTopBar";

function DraftHero({
  project,
  onSuggestion,
}: {
  project: Project | null;
  onSuggestion?: (text: string) => void;
}) {
  return (
    <div className="hero">
      <h2 className="hero-title">
        What should we build in <strong>{project?.name ?? "this project"}</strong>?
      </h2>
      {onSuggestion ? <StarterPrompts onSelect={onSuggestion} /> : null}
    </div>
  );
}

export const RECONNECT_BANNER_GRACE_MS = 1500;

export function ThreadView({ id }: { id: string }) {
  const thread = useWorkspace((state) => state.threads[id]);
  const missing = useWorkspace((state) => state.missingThreads[id]);
  const refreshThread = useWorkspace((state) => state.refreshThread);
  const engines = useWorkspace((state) => state.engines.data);
  const projects = useWorkspace((state) => state.projects.data);
  const setLastThread = useUi((state) => state.setLastThread);
  const panelPref = useUi((state) => state.panelOpen);
  const ideIntegrated = useUi((state) => state.ideIntegrated);
  const closePanel = useUi((state) => state.closePanel);
  const setPanelOpen = useUi((state) => state.setPanelOpen);
  const panelTab = useUi((state) => state.panelTab);
  const openPanelTab = useUi((state) => state.openPanelTab);
  const chatWidth = useUi((state) => state.chatWidth);
  const layout = useLayoutWidth();
  const phone = layout === "phone";
  const overlays = panelOverlays(layout);
  const [finding, setFinding] = useState(false);
  useCommand("chat.find", () => setFinding(true));
  const maximized = useUi((state) => state.panelMaximized);
  const setMaximized = useUi((state) => state.setPanelMaximized);
  const [docked, setDocked] = useState(false);
  const composerField = useRef<HTMLTextAreaElement>(null);
  const hasDraft = useUi((state) => (state.drafts[id] ?? "").length > 0);
  const stream = useThreadLogs((state) => state.streams[id]?.status);
  const usage = useThreadLogs((state) => state.logs[id]?.usage);
  const hasContent = useThreadLogs(
    (state) => (state.logs[id]?.items.length ?? 0) > 0 || (state.prompts[id]?.length ?? 0) > 0,
  );
  const hasWorkLogData = useThreadLogs((state) => hasChiefWorkLogData(state.logs[id]));
  const motion = usePanelMotion();
  // The thread's own stream is the app's live signal for the service: it only fails to connect when
  // the service, or the network under it, does not answer.
  useEffect(() => {
    if (stream === "live") {
      markReachable();
      return;
    }
    if (stream !== "reconnecting") return;
    const timer = setTimeout(markUnreachable, RECONNECT_BANNER_GRACE_MS);
    return () => clearTimeout(timer);
  }, [stream]);
  const connection = useConnectionKind();
  const crewChannel = useThreadCrewChannel(id);
  const { stopBot: stopCrewBot, stopAll: stopCrewAll, bots: crewBots, refresh: refreshCrewChannel } = crewChannel;
  // A running Continuous policy asks before a human stop; absent/unknown policies keep
  // the existing direct stop. The hook records the in-session human observation when a stop runs.
  const { pendingStop, requestStopBot, requestStopAll, clearPendingStop } = useCrewStopQueue({
    threadId: id,
    bots: crewBots,
    policy: crewChannel.policy,
    stopBot: stopCrewBot,
    stopAll: stopCrewAll,
  });
  // A bot that becomes live again (Continue/new launch) is no longer a human-stopped bot; clear the
  // live observation so a later automatic stop is not mislabelled human.
  useEffect(() => {
    for (const bot of crewBots) if (isDelegatedBotLive(bot)) clearLiveHumanStop(id, bot.bot_id);
  }, [id, crewBots]);
  const goalActive = (crewChannel.goalStatus?.state ?? crewChannel.goal?.state ?? thread?.goal?.status) === "active";
  // Continue is an explicit direct-bot action (same endpoint/copy as the bot pane's Continue); the
  // run-state card never silently re-runs and only offers it for a worker with an eligible session.
  const continueWorker = useCallback(
    async (worker: WorkerRunRead) => {
      const botId = worker.bot_id;
      const projectId = thread?.project_id;
      if (!botId || !worker.worker_thread_id || !projectId) return;
      clearLiveHumanStop(id, botId);
      try {
        const res = await postDirectBotMessage(id, botId, {
          project_id: projectId,
          client_message_id: newClientMessageId(),
          text: "",
          action: "continue",
        });
        if (res.message.status === "declined") {
          useUi.getState().pushToast(res.message.reason ?? "Continue was declined.");
        }
        refreshCrewChannel();
      } catch (failure) {
        useUi.getState().pushToast("Couldn’t continue " + (worker.bot_name ?? "this worker") + ". Try again.");
        void failure;
      }
    },
    [id, thread?.project_id, refreshCrewChannel],
  );
  const focusedBot = useBotSessionFocus((state) => state.focused);
  const botPanelTabs = useThreadBotPanelTabs({
    threadId: id,
    thread,
    bots: crewChannel.bots,
    onRefreshThread: refreshThread,
    onRefreshBots: crewChannel.refresh,
    onStopBot: requestStopBot,
    goalActive,
  });
  const crewQuote = useMemo(() => {
    const chosenId = botPanelTabs.activeBotId ?? focusedBot?.id ?? null;
    const live = chosenId ? liveBotTarget(crewChannel.bots, chosenId) : null;
    return {
      threadId: id,
      projectId: thread?.project_id ?? "",
      bots: crewChannel.bots,
      chosenBot: chosenId
        ? live ?? { botId: chosenId, botName: focusedBot?.label ?? focusedBot?.name ?? chosenId, available: false }
        : null,
      openBotTab: botPanelTabs.openBotTab,
    };
  }, [id, thread?.project_id, crewChannel.bots, botPanelTabs.activeBotId, botPanelTabs.openBotTab, focusedBot]);
  // Built from the chosen bot's own fields so a bots poll never hands message rows a fresh action.
  const quoteProjectId = crewQuote.projectId;
  const quoteThreadId = crewQuote.threadId;
  const quoteBotId = crewQuote.chosenBot?.botId;
  const quoteBotName = crewQuote.chosenBot?.botName;
  const quoteBotAvailable = crewQuote.chosenBot?.available;
  const quoteToBot = useMemo(
    () =>
      quoteToBotAction(
        quoteProjectId,
        quoteThreadId,
        quoteBotId && quoteBotName !== undefined && quoteBotAvailable !== undefined
          ? { botId: quoteBotId, botName: quoteBotName, available: quoteBotAvailable }
          : null,
      ),
    [quoteProjectId, quoteThreadId, quoteBotId, quoteBotName, quoteBotAvailable],
  );
  useProactivePanels(id, thread?.active_run?.id ?? null);
  const lastVisit = useVisit(id, thread?.lifecycle?.visited_at ?? null, thread?.updated_at);

  useEffect(() => {
    setLastThread(id);
    void refreshThread(id);
  }, [id, refreshThread, setLastThread]);

  const project = useMemo(
    () => projects?.find((p) => p.id === thread?.project_id) ?? null,
    [projects, thread?.project_id],
  );

  const record = isHistoricalRecord(thread);
  const hero =
    !record &&
    !docked &&
    !hasContent &&
    crewChannel.bots.length === 0 &&
    stream === "live" &&
    thread !== undefined &&
    thread.imported_at === undefined &&
    thread.active_run === null &&
    thread.last_run_state === null;
  const { mover, anchor, recordStart } = useComposerDock(hero, motion.enabled, Math.min(200, motion.durationMs));

  // Open only when asked or triggered; a wider window gives the panel more room, not an opening.
  // A phone-width window shows the panel instead of the chat, so it does not take the
  // remembered choice and does not save its own; the choice returns with the width.
  useLayoutEffect(() => {
    useUi.getState().setPanelNarrow(phone);
  }, [phone]);
  const focused = useFocusView((state) => state.threadId === id);
  const crewPreview = useCrewFlag();
  const panelOpen = panelPref && !focused;
  const wasFocused = useRef(false);
  useLayoutEffect(() => {
    if (focused || wasFocused.current) {
      const target = !focused && panelPref && maximized
        ? document.querySelector<HTMLElement>(".context button")
        : composerField.current;
      target?.focus({ preventScroll: true });
    }
    wasFocused.current = focused;
  }, [focused, panelPref, maximized]);
  const effectivePanelOpen = panelOpen && !ideIntegrated;
  const panelReturnTarget = () => document.querySelector<HTMLElement>("[data-panel-toggle]");
  // Close the open panel on Escape (docked, overlay, sheet or maximized), returning focus to its trigger.
  useEscapeClose(
    effectivePanelOpen,
    () => setPanelOpen(false),
    panelReturnTarget,
  );
  // A small window has room for the sidebar drawer or the panel, not both: opening one closes the other.
  useEffect(() => {
    if (effectivePanelOpen && layout === "small") useSidebarDrawer.getState().close();
  }, [effectivePanelOpen, layout]);
  // Escape can close the overlay through the shell before its own listener runs. Return focus after
  // the header is visible, without taking it from a control the person chose outside the panel.
  const focusToggleOnClose = useRef(false);
  useEffect(() => {
    if (effectivePanelOpen) { focusToggleOnClose.current = true; return; }
    if (!focusToggleOnClose.current) return;
    focusToggleOnClose.current = false;
    const active = document.activeElement;
    if (!phone && active && active !== document.body && !active.closest(".context, .context-scrim")) return;
    panelReturnTarget()?.focus();
  }, [effectivePanelOpen, phone, overlays]);
  // Leave one frame of slack after the dock reaches zero. A reversal reuses the same pane.
  const panelPresent = useLingering(effectivePanelOpen, motion.enabled ? motion.exitMs : 0);
  // A panel that is already open when the thread appears stays still; later opens and closes slide.
  const panelMoves = useSettledAfter(thread ? id : null);
  const anyBotLive = useMemo(() => crewBots.some(isDelegatedBotLive), [crewBots]);
  const crewRefreshToken = useMemo(
    () => crewBots.map((bot) => `${bot.bot_id}:${bot.state}:${bot.active_task_id ?? ""}`).join("|"),
    [crewBots],
  );
  const chiefComms = useMemo(
    () => ({
      mode: crewChannel.chiefCommsMode,
      effectiveMode: crewChannel.effectiveChiefCommsMode,
      downgradeReason: crewChannel.chiefCommsDowngradeReason,
      onSnapshot: crewChannel.applyChannelSnapshot,
      onRefresh: crewChannel.refresh,
    }),
    [
      crewChannel.chiefCommsMode,
      crewChannel.effectiveChiefCommsMode,
      crewChannel.chiefCommsDowngradeReason,
      crewChannel.applyChannelSnapshot,
      crewChannel.refresh,
    ],
  );
  const stoppedTargetName = useMemo(
    () => crewBots.find((bot) => bot.bot_id !== "chief")?.bot_name ?? "Builder",
    [crewBots],
  );
  const liveStopsRevision = useLiveHumanStopsRevision();
  const stoppedRunView = useMemo(() => {
    void liveStopsRevision;
    if (thread?.last_run_state !== "cancelled" || crewChannel.policy == null || anyBotLive) return null;
    const liveBotIds = crewBots.filter((bot) => liveHumanStopOf(id, bot.bot_id)).map((bot) => bot.bot_id);
    return cancelledRunStopView({ goalStatus: crewChannel.goalStatus, liveBotIds });
  }, [id, thread?.last_run_state, crewChannel.policy, crewChannel.goalStatus, anyBotLive, crewBots, liveStopsRevision]);
  const engine = useMemo(() => (thread ? engineById(engines, thread.engine) : null), [engines, thread]);

  if (!thread) {
    if (missing) {
      return missing.status === 404 ? (
        <div className="page page-centered">
          <Empty title="Thread not found">
            <LinkButton href={routeHref({ name: "home" })}>Back to workspace</LinkButton>
          </Empty>
        </div>
      ) : (
        <div className="page">
          <ErrorState title="Couldn't load this thread" failure={missing} onRetry={() => void refreshThread(id)} />
        </div>
      );
    }
    return (
      <div className="page">
        <Loading label="Loading thread" />
      </div>
    );
  }

  // The panel takes the thread's place on the phone and when maximised; otherwise it docks or floats over it.
  const swapped = effectivePanelOpen && (phone || maximized);

  const beforeSend = async () => {
    if (!hero) return;
    recordStart();
    flushSync(() => setDocked(true));
    await composerSettled();
  };

  const handleStarterPrompt = (text: string) => {
    useUi.getState().setDraft(id, text);
    composerField.current?.focus();
  };
  const showStarterPrompts =
    hero &&
    !hasDraft &&
    !thread.lifecycle?.archived_at;

  return (
    <div className="thread-layout">
      <ProjectActionShortcuts threadId={id} />
      <FavoriteEditorShortcut threadId={id} />
      <section
        className="thread-main"
        hidden={swapped}
        aria-label={thread.title}
        data-chat-width={chatWidth}
      >
        <TopBar
          key={`${thread.project_id}:${thread.id}`}
          thread={thread}
          project={project}
          detailsShown={panelOpen && panelTab === "activity"}
          panelShown={panelOpen && !phone}
          focused={focused}
          ideIntegrated={ideIntegrated}
          onToggleDetails={() => { if (focused) useFocusView.getState().leave(); openActivityDetails(thread.id); }}
          onTogglePanel={() => {
            if (focused) useFocusView.getState().leave();
            if (panelOpen) { setPanelOpen(false); return; }
            if (crewPreview && panelTab === null) openPanelTab(SESSION_TAB);
            else setPanelOpen(true);
          }}
          onToggleTerminal={() => {
            if (focused) useFocusView.getState().leave();
            useUi.getState().togglePanel("terminal");
          }}
          bots={crewChannel.bots}
          chiefComms={chiefComms}
        />
        {thread.lifecycle?.relation === "side" ? <SideThreadActions key={id} side={thread} /> : null}
        {finding ? <ThreadFind threadId={id} onClose={() => setFinding(false)} /> : null}
        <div className="thread-stage" data-hero={hero || undefined} data-connection={connection ?? undefined}>
          {project && !project.trusted ? (
            <p className="banner banner-warn">
              <ShieldAlert size={16} aria-hidden />
              <span>This folder isn't trusted yet, so engines can't run here.</span>
              <a href={routeHref({ name: "trust", projectId: project.id, threadId: id })}>Review folder</a>
            </p>
          ) : null}
          {hero ? (
            <CrewSummaryCard key={`staged-crew:${thread.id}`} thread={thread} staged />
          ) : (
            <CrewQuoteContext.Provider value={crewQuote}>
            <Transcript
              statusInFooter
              quoteToBot={quoteToBot}
              activeRunId={thread.active_run?.id ?? null}
              threadId={id}
              active={thread.active_run !== null || anyBotLive}
              crewRefreshToken={crewRefreshToken}
              readUpTo={lastVisit}
              onOpenSession={() => {
                if (focused) useFocusView.getState().leave();
                openPanelTab(SESSION_TAB);
              }}
              header={
                <>
                  <EarlierMessages threadId={id} imported={thread.imported_at !== undefined} />
                  <LedgerPin threadId={id} />
                  <CrewSummaryCard key={thread.id} thread={thread} />
                </>
              }
              footer={
                <>
                  {crewChannel.goal && <CrewGoalLink thread={thread} state={crewChannel.goal.state} />}
                  <ThreadDelegationCard
                    key={id}
                    threadId={id}
                    bots={crewChannel.bots}
                    handoff={crewChannel.handoff}
                    selectedBotId={botPanelTabs.activeBotId}
                    onSelectBot={(botId) => {
                      botPanelTabs.openBotTab(botId);
                    }}
                    onStopAll={requestStopAll}
                    onStopBot={requestStopBot}
                    onContinueBot={(worker) => void continueWorker(worker)}
                    policy={crewChannel.policy}
                    goalState={crewChannel.goalStatus?.state ?? crewChannel.goal?.state ?? thread?.goal?.status ?? "none"}
                  />
                  <GoalLine thread={thread} canPause={engine?.capabilities.goal_control === true} />
                  {!anyBotLive ? <RunStatusLine thread={thread} /> : null}
                  <BackgroundWorkLine thread={thread} onSelectBot={botPanelTabs.openBotTab} />
                </>
              }
            />
            </CrewQuoteContext.Provider>
          )}
          <ImportedThreadMarker thread={thread} />
          {thread.worktree ? <WorktreeSetupCard thread={thread} /> : null}
          <ThreadErrorBanner thread={thread} />
          <LimitBanner thread={thread} />
          {isContextNearlyFull(usage, false) ? <ContextFullBanner thread={thread} /> : <CompactingStep thread={thread} />}
          <TaskGateBar key={id} threadId={id} />
          <ServiceDownBanner />
          {stoppedRunView && crewChannel.policy != null ? (
            <StoppedRunCard
              policy={crewChannel.policy}
              targetName={stoppedTargetName}
              liveHumanStop={stoppedRunView.liveHumanStop}
              stopCode={stoppedRunView.stopCode}
              onReviewChanges={() => openPanelTab("diff")}
              onViewChecks={() => openPanelTab("review")}
            />
          ) : null}
          <div className="composer-lane">
            <div ref={mover} className="composer-group">
              <div className="composer-stack">
                {hero ? <DraftHero project={project} onSuggestion={showStarterPrompts ? handleStarterPrompt : undefined} /> : null}
                <TerminalAttention threadId={id} onOpen={(target) => void openAttentionTerminal(target)} />
                <div ref={anchor}>
                  {!record && !hero && !thread.lifecycle?.archived_at ? (
                    <ChiefPlanDock threadId={id} />
                  ) : null}
                  {record ? (
                    <>
                    {thread.lifecycle?.parent_thread_id && <AskChief threadId={thread.lifecycle.parent_thread_id} sourceId={thread.id} label={thread.title} />}

                    <QuestionCard
                      threadId={thread.id}
                      waiting={thread.active_run?.state === "awaiting_approval"}
                      worker={{ bar: <SubagentBar thread={thread} /> }}
                    />
                    </>
                  ) : thread.lifecycle?.archived_at ? (
                    <ArchivedBanner thread={thread} />
                  ) : (
                    <Composer
                      keepSession
                      thread={thread}
                      engine={engine}
                      beforeSend={beforeSend}
                      onSendFailed={() => setDocked(false)}
                      showContext={hero}
                      fieldRef={composerField}
                    />
                  )}
                </div>
              </div>
            </div>
          </div>
        </div>
        {focused || ideIntegrated || (panelOpen && panelTab === "terminal") ? null : (
          <TerminalBar
            threadId={id}
            onOpen={() => {
              openPanelTab("terminal");
            }}
          />
        )}
      </section>
      {!ideIntegrated && panelPresent ? (
        <PanelHost
          thread={thread}
          mode={phone ? "sheet" : overlays ? "overlay" : "docked"}
          closing={!effectivePanelOpen}
          moves={panelMoves}
          maximized={maximized}
          botTabMeta={botPanelTabs.botTabMeta}
          renderBotTab={botPanelTabs.renderBotTab}
          renderSessionPanel={() => (
            <SessionPanel key={thread.id} thread={thread} goal={crewChannel.goal ?? null} bots={crewChannel.bots} goalActive={goalActive} />
          )}
          activitySections={{
            workLog:
              (crewPreview
                && thread.lifecycle?.relation !== "crew"
                && thread.lifecycle?.relation !== "subagent"
                && thread.lifecycle?.relation !== "side"
                && thread.imported_at === undefined
                && !thread.scratch
                && !thread.project_removed)
              || hasWorkLogData ? (
                <ChiefWorkLogView threadId={thread.id} activeRunId={thread.active_run?.id ?? null} />
              ) : undefined,
            details: <DetailsPanel thread={thread} project={project} />,
            linked: <FamilyPanel thread={thread} />,
          }}
          onToggleMaximize={() => setMaximized(!maximized)}
          onReturn={closePanel}
        />
        ) : null}
        <StopTaskDialog request={pendingStop} onClose={clearPendingStop} />
      </div>
  );
}
