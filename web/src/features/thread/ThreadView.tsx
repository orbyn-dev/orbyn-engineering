import {
  Brain,
  GitBranch,
  CircleCheck,
  Loader2,
  PanelRight,
  ShieldAlert,
  Target,
} from "lucide-react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { flushSync } from "react-dom";
import { api } from "./api";
import { toFailure } from "../../lib/useAsync";
import { useCommand } from "../../product/shell/shortcuts";
import type { Project, RunState, Thread } from "../../api/types";
import { relativeTime } from "../../lib/format";
import { runStateLabels } from "../../product/runs/stateLabels";
import { useLingering, useSettledAfter } from "../../lib/lingering";
import { usePanelMotion } from "../../product/panels/panelAnimations";
import { isWide, panelOverlays, useLayoutWidth } from "../../lib/useLayout";
import { useEscapeClose } from "../../ui/useEscapeClose";
import { useSidebarDrawer } from "../../product/shell/sidebarDrawer";
import { markReachable, markUnreachable, useConnectionKind } from "../../product/state/connection";
import { routeHref } from "../../product/state/route";
import { useThreadLogs, useThreadStream } from "../../product/state/threadLogs";
import { BranchShortcut, GitActions } from "./GitControl";
import { LedgerPin } from "./LedgerPin";
import { useUi } from "../../product/state/ui";
import { engineById, useWorkspace } from "../../product/state/workspace";
import { IconButton, LinkButton } from "../../ui/controls";
import { Empty, ErrorState, Loading, NarrowBack } from "../../product/ui/states";
import { StarterPrompts } from "../../product/ui/StarterPrompts";
import { openAttentionTerminal, PanelHost, TaskGateBar, TerminalAttention, TerminalBar } from "../panels";
import { threadRunState, useThreadBranch } from "../workspace";
import { Composer } from "./composer/Composer";
import { DetailsPanel } from "./details/DetailsPanel";
import { SessionFollowTitle, useSessionHeader } from "./SessionFollow";
import { SessionButton, ThreadHeaderMenu } from "./ThreadHeaderMenu";
import { ArchivedBanner, CompactingStep, useThreadChip } from "./ThreadStates";
import { FamilyChip, FamilyLine, FamilyPanel } from "../family";
import { IssueChip } from "../issues";
import { ProjectMemoryPanel } from "../memory";
import { ReposChip } from "../repos";
import { PullChip } from "./PullChip";
import { composerSettled, useComposerDock } from "./heroTransition";
import { liveRunTools } from "../../product/timeline/liveRunTools";
import { SideChatPanel } from "./SideChatPanel";
import { openSideChat } from "./sideChat";
import { QuestionCard } from "./QuestionCard";
import { SubagentBar } from "./SubagentBar";
import { ContextFullBanner, ImportedThreadMarker, ImportedThreadPill, LimitBanner, ThreadErrorBanner, isContextNearlyFull } from "./ThreadBanners";
import { ConnectionStatus, ServiceDownBanner } from "./ConnectionStatus";
import { WorktreeSetupCard } from "./WorktreeSetupCard";
import { ThreadFind } from "./ThreadFind";
import { Transcript } from "./Transcript";
import { EarlierMessages } from "./earlier/EarlierMessages";
import { FavoriteEditorShortcut } from "./OpenInEditor";
import { ProjectActionShortcuts } from "./ProjectActionShortcuts";
import { RedactionOffChip } from "./RedactionOffChip";
import { ThreadEngineMarks } from "./ThreadEngineMarks";
import { CrewSummaryCard, isBotWaitingApproval } from "../crew";
import type { DelegatedBotSummary } from "../../generated/DelegatedBotSummary";
import { ThreadBotStrip } from "./crew/ThreadBotStrip";
import { botStatusLabelOf, isDelegatedBotLive } from "./crew/botMapping";
import { CrewGoalLink, ThreadDelegationCard } from "./crew/ThreadDelegationCard";
import { useThreadBotPanelTabs } from "./crew/useThreadBotPanelTabs";
import { useThreadCrewChannel, type ThreadCrewChannel } from "./crew/useThreadCrewChannel";
import { useVisit } from "./useVisit";

export function TopBar({
  thread,
  project,
  detailsShown: _detailsShown,
  panelShown,
  onToggleDetails,
  onTogglePanel,
  bots, handoff,
  selectedBotId,
  onSelectBot,
}: {
  thread: Thread;
  project: Project | null;
  detailsShown: boolean;
  panelShown: boolean;
  onToggleDetails(): void;
  onTogglePanel(): void;
  bots?: readonly DelegatedBotSummary[];
  handoff?: ThreadCrewChannel["handoff"];
  selectedBotId?: string | null;
  onSelectBot?: (botId: string | null) => void;
}) {
  const layout = useLayoutWidth();
  const openPanelTab = useUi((state) => state.openPanelTab);
  const togglePanel = useUi((state) => state.togglePanel);
  const projectBranch = useWorkspace(
    (state) => state.managed.data?.targets.find((t) => t.project_id === thread.project_id)?.branch ?? null,
  );
  // The checkout's own branch while the explorer follows it; until then the thread's, or its project's as the shell last read it.
  const liveBranch = useThreadBranch(thread);
  const branch = liveBranch ?? thread.worktree?.branch ?? projectBranch;
  const state = threadRunState(thread);
  const narrow = layout === "phone";
  const { connection, follow } = useSessionHeader(thread, project);
  const chip = useThreadChip(thread);

  return (
    <header className="topbar">
      {narrow ? <NarrowBack /> : null}
      <div className="crumbs">
        <SessionFollowTitle thread={thread} bots={bots} summary={follow} narrow={narrow} />
        <span className="page-sub">
          {branch ? (
            <span className="page-sub-item topbar-branch" title={branch}>
              <GitBranch size={13} aria-hidden />
              <span className="topbar-branch-name">{branch}</span>
            </span>
          ) : null}
          <RedactionOffChip projectId={thread.project_id} />
          <ThreadEngineMarks thread={thread} />
          {project ? (
            <span className="page-sub-item topbar-project" title={project.path}>
              {project.name}
            </span>
          ) : null}
          <ImportedThreadPill thread={thread} />
          <FamilyLine thread={thread} />
          {connection ? <ConnectionStatus /> : chip ?? (thread.active_run && state ? <span className="page-sub-item">{runStateLabels[state]}</span> : null)}
        </span>
        <ReposChip thread={thread} />
        <IssueChip thread={thread} />
        <PullChip thread={thread} />
        <FamilyChip thread={thread} bots={bots} />
      </div>
      {bots && bots.length > 0 && onSelectBot ? (
        <ThreadBotStrip bots={bots} handoff={handoff} selectedBotId={selectedBotId ?? null} onSelectBot={onSelectBot} />
      ) : null}
      <GitActions thread={thread} />
      {branch ? <BranchShortcut thread={thread} /> : null}
      <SessionButton threadId={thread.id} bots={bots} showButton={isWide(layout)} />
      <div className="layout-toggles" role="group" aria-label="Layout">
        {/* A plain button on the phone: the sheet replaces the whole thread, header included, so it is never shown pressed. */}
        <IconButton label="Show side panel" data-panel-toggle pressed={narrow ? undefined : panelShown} onClick={onTogglePanel}>
          <PanelRight size={16} aria-hidden />
        </IconButton>
        <ThreadHeaderMenu
          sessionHint={narrow ? follow : null}
          bots={bots}
          thread={thread}
          onToggleDetails={onToggleDetails}
          onToggleTerminal={() => togglePanel("terminal")}
          onOpenMemory={() => openPanelTab("memory")}
        />
      </div>
    </header>
  );
}

const statusSentence = (state: RunState, tools: number): string => {
  if (state === "running") {
    if (tools === 0) return "Thinking";
    return tools === 1 ? "Waiting on 1 tool" : `Waiting on ${tools} tools`;
  }
  return runStateLabels[state];
};

/** The server's run state, with the Stop action, at the end of the conversation. */
/** The goal at the end of the thread, and the words that change it. */
function GoalLine({ thread, canPause }: { thread: Thread; canPause: boolean }) {
  const goal = thread.goal;
  const refreshThread = useWorkspace((store) => store.refreshThread);
  const pushToast = useUi((store) => store.pushToast);
  if (!goal) return null;
  const send = (prompt: string) => {
    (thread.active_run ? api.enqueue(thread.id, prompt, []) : api.startRun(thread.id, prompt)).then(
      () => void refreshThread(thread.id),
      (failure: unknown) => pushToast(`Couldn't change the goal. ${toFailure(failure).message}`),
    );
  };
  const paused = goal.status === "paused";
  return (
    <p className="end-line">
      <Target size={14} aria-hidden />
      <span className="end-line-text">
        Goal: {goal.objective}
        {goal.status === "active" ? "" : ` (${goal.status.replace(/_/g, " ")})`}
      </span>
      {canPause ? (
        <button type="button" className="text-action" onClick={() => send(paused ? "/goal resume" : "/goal pause")}>
          {paused ? "Resume" : "Pause"}
        </button>
      ) : null}
      <button type="button" className="text-action" onClick={() => send("/goal clear")}>
        Clear
      </button>
    </p>
  );
}

function RunStatusLine({
  thread,
  activeBots = [],
}: {
  thread: Thread;
  activeBots?: readonly DelegatedBotSummary[];
}) {
  const state = threadRunState(thread);
  const active = thread.active_run;
  const log = useThreadLogs((store) => store.logs[thread.id]);
  const tools = useMemo(() => liveRunTools(log, active, thread.id), [log, active, thread.id]);
  const putThread = useWorkspace((store) => store.putThread);

  if (!active && activeBots.length > 0) {
    const allWaiting = activeBots.every((bot) => isBotWaitingApproval(bot));
    const verb = allWaiting ? "waiting" : "working";
    const label = activeBots.length === 1 ? `1 bot ${verb}` : `${activeBots.length} bots ${verb}`;
    const detail = activeBots.map((bot) => `${bot.bot_name} (${botStatusLabelOf(bot)})`).join(", ");
    return (
      <div className="thread-state run-status-row" role="status">
        <Loader2 size={14} className="spin" aria-hidden />
        <span className="run-status">{label}</span>
        <span className="run-status-detail">{detail}</span>
      </div>
    );
  }

  if (!state) return <div className="thread-state" role="status" />;
  if (!active) {
    // Failed and cancelled runs already have a notice in the log.
    const settledAt = thread.lifecycle?.settled_at;
    return (
      <div className="thread-state" role="status">
        <span className={state === "interrupted" ? "run-status" : "sr-only"}>{runStateLabels[state]}</span>
        {settledAt ? (
          <p className="end-line">
            <CircleCheck size={14} aria-hidden />
            Settled {relativeTime(settledAt).toLowerCase()}
            <button
              type="button"
              className="text-action"
              onClick={() => {
                void api.patchThread(thread.id, { settled: false }).then(putThread);
              }}
            >
              Unsettle
            </button>
          </p>
        ) : null}
      </div>
    );
  }

  // The approval row itself says what the run is waiting for.
  if (state === "awaiting_approval") {
    return (
      <div className="thread-state" role="status">
        <span className="sr-only">Approval</span>
      </div>
    );
  }

  return (
    <div className="thread-state run-status-row" role="status">
      {tools.length === 0 ? <Brain size={14} aria-hidden /> : <Loader2 size={14} className="spin" aria-hidden />}
      <span className="run-status">{statusSentence(state, tools.length)}</span>
      {tools.length > 0 ? (
        <span className="run-status-detail">{tools.map((tool) => tool.name).join(", ")}</span>
      ) : null}
    </div>
  );
}

const PROACTIVE_FILES = 3;
const PROACTIVE_LINES = 50;

/** Runs that already had their chance, so closing the panel or coming back never reopens it. */
const proactiveHandled = new Set<string>();
const lastDiffCache = new WeakMap<readonly import("../../product/timeline/types").ThreadItem[], import("../../product/timeline/types").DiffSummaryItem | undefined>();

function lastDiffItem(items: readonly import("../../product/timeline/types").ThreadItem[] | undefined) {
  if (!items) return undefined;
  if (lastDiffCache.has(items)) return lastDiffCache.get(items);
  const found = items.findLast((item) => item.kind === "diff");
  const diff = found?.kind === "diff" ? found : undefined;
  lastDiffCache.set(items, diff);
  return diff;
}

/** Opens Changes after a turn that touched a lot, unless the setting is off or a panel is up. */
function useProactivePanels(threadId: string, runId: string | null) {
  const live = useRef(new Set<string>());
  const items = useThreadLogs((state) => state.logs[threadId]?.items);
  const changed = useMemo(() => lastDiffItem(items), [items]);
  useEffect(() => {
    if (runId) live.current.add(runId);
  }, [runId]);
  useEffect(() => {
    if (runId || changed?.kind !== "diff" || !changed.runId || proactiveHandled.has(changed.runId)) return;
    // A fast turn can end before this view sees it run, so one sent from here counts too.
    const sentHere = useThreadLogs.getState().prompts[threadId]?.some((prompt) => prompt.runId === changed.runId);
    if (!sentHere && !live.current.has(changed.runId)) return;
    proactiveHandled.add(changed.runId);
    const ui = useUi.getState();
    if (!ui.proactivePanels || ui.panelOpen === true) return;
    const lines = changed.files.reduce((sum, file) => sum + (file.additions ?? 0) + (file.deletions ?? 0), 0);
    if (changed.files.length >= PROACTIVE_FILES || lines >= PROACTIVE_LINES) ui.togglePanel("diff");
  }, [threadId, runId, changed]);
}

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
  const closePanel = useUi((state) => state.closePanel);
  const setPanelOpen = useUi((state) => state.setPanelOpen);
  const panelTab = useUi((state) => state.panelTab);
  const openPanelTab = useUi((state) => state.openPanelTab);
  const togglePanel = useUi((state) => state.togglePanel);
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
  const motion = usePanelMotion();
  useThreadStream(id, thread ? (thread.active_run?.id ?? null) : undefined);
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
  const botPanelTabs = useThreadBotPanelTabs({
    threadId: id,
    thread,
    bots: crewChannel.bots,
    onRefreshThread: refreshThread,
    onRefreshBots: crewChannel.refresh,
    onStopBot: crewChannel.stopBot,
  });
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

  const hero =
    !docked &&
    !hasContent &&
    crewChannel.bots.length === 0 &&
    stream === "live" &&
    thread !== undefined &&
    thread.imported_at === undefined &&
    thread.active_run === null &&
    thread.last_run_state === null;
  const { mover, anchor, recordStart } = useComposerDock(hero, motion.enabled, motion.durationMs);

  // Open only when asked or triggered; a wider window gives the panel more room, not an opening.
  // A phone-width window shows the panel instead of the chat, so it does not take the
  // remembered choice and does not save its own; the choice returns with the width.
  useLayoutEffect(() => {
    useUi.getState().setPanelNarrow(phone);
  }, [phone]);
  const panelOpen = panelPref;
  // Over the thread, Escape closes the panel and focus goes back to the header button.
  useEscapeClose(panelOpen && overlays && !maximized, () => setPanelOpen(false), () =>
    document.querySelector<HTMLElement>("[data-panel-toggle]"),
  );
  // A small window has room for the sidebar drawer or the panel, not both: opening one closes the other.
  useEffect(() => {
    if (panelOpen && layout === "small") useSidebarDrawer.getState().close();
  }, [panelOpen, layout]);
  // Escape can close the overlay through the shell before its own listener runs. Return focus after
  // the header is visible, without taking it from a control the person chose outside the panel.
  const focusToggleOnClose = useRef(false);
  useEffect(() => {
    if (panelOpen) { focusToggleOnClose.current = overlays; return; }
    if (!focusToggleOnClose.current) return;
    focusToggleOnClose.current = false;
    const active = document.activeElement;
    if (!phone && active && active !== document.body && !active.closest(".context, .context-scrim")) return;
    document.querySelector<HTMLElement>("[data-panel-toggle]")?.focus();
  }, [panelOpen, phone, overlays]);
  const panelPresent = useLingering(panelOpen, motion.exitMs);
  // A panel that is already open when the thread appears stays still; later opens and closes slide.
  const panelMoves = useSettledAfter(thread ? id : null);

  if (!thread) {
    if (missing) {
      return missing.status === 404 ? (
        <div className="page">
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

  const engine = engineById(engines, thread.engine);
  // The panel takes the thread's place on the phone and when maximised; otherwise it docks or floats over it.
  const swapped = panelOpen && (phone || maximized);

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
    thread.lifecycle?.relation !== "subagent" &&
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
          key={JSON.stringify([thread.project_id, thread.id])}
          thread={thread}
          project={project}
          detailsShown={panelOpen && panelTab === "details"}
          panelShown={panelOpen && !phone}
          onToggleDetails={() => togglePanel("details")}
          onTogglePanel={() => setPanelOpen(!panelOpen)}
          bots={crewChannel.bots} handoff={crewChannel.handoff}
          selectedBotId={botPanelTabs.activeBotId}
          onSelectBot={botPanelTabs.selectStripBot}
        />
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
            <CrewSummaryCard key={thread.id} thread={thread} staged />
          ) : (
            <Transcript
              activeRunId={thread.active_run?.id ?? null}
              threadId={id}
              active={thread.active_run !== null || crewChannel.bots.some(isDelegatedBotLive)}
              readUpTo={lastVisit}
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
                    bots={crewChannel.bots}
                    onSelectBot={botPanelTabs.openBotTab}
                    onStopAll={crewChannel.stopAll}
                  />
                  <GoalLine thread={thread} canPause={engine?.capabilities.goal_control === true} />
                  <RunStatusLine thread={thread} activeBots={crewChannel.bots.filter(isDelegatedBotLive)} />
                </>
              }
            />
          )}
          <ImportedThreadMarker thread={thread} />
          {thread.worktree ? <WorktreeSetupCard thread={thread} /> : null}
          <ThreadErrorBanner thread={thread} />
          <LimitBanner thread={thread} />
          {isContextNearlyFull(usage, false) ? <ContextFullBanner thread={thread} /> : <CompactingStep thread={thread} />}
          <TaskGateBar key={id} threadId={id} />
          <ServiceDownBanner />
          <div className="composer-lane">
            <div ref={mover} className="composer-group">
              <div className="composer-stack">
                {hero ? <DraftHero project={project} onSuggestion={showStarterPrompts ? handleStarterPrompt : undefined} /> : null}
                <TerminalAttention threadId={id} onOpen={(target) => void openAttentionTerminal(target)} />
                <div ref={anchor}>
                  {thread.lifecycle?.relation === "subagent" ? (
                    <QuestionCard
                      threadId={thread.id}
                      waiting={thread.active_run?.state === "awaiting_approval"}
                      worker={{ bar: <SubagentBar thread={thread} /> }}
                    />
                  ) : thread.lifecycle?.archived_at ? (
                    <ArchivedBanner thread={thread} />
                  ) : (
                    <Composer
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
        {panelOpen && panelTab === "terminal" ? null : <TerminalBar threadId={id} onOpen={() => openPanelTab("terminal")} />}
      </section>
      {panelPresent ? (
        <PanelHost
          thread={thread}
          mode={phone ? "sheet" : overlays ? "overlay" : "docked"}
          closing={!panelOpen}
          moves={panelMoves}
          maximized={maximized}
          content={{
            side: <SideChatPanel parent={thread} />,
            linked: <FamilyPanel thread={thread} onStart={() => void openSideChat(thread, null)} />,
            details: <DetailsPanel thread={thread} project={project} />,
            memory: <ProjectMemoryPanel projectId={thread.project_id} projectName={project?.name ?? null} />,
          }}
          botTabMeta={botPanelTabs.botTabMeta}
          renderBotTab={botPanelTabs.renderBotTab}
          onToggleMaximize={() => setMaximized(!maximized)}
          onReturn={() => {
            focusToggleOnClose.current = phone || overlays || maximized;
            setMaximized(false);
            closePanel();
          }}
        />
      ) : null}
    </div>
  );
}
