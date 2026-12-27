import { ChevronDown, FileDiff, MoreHorizontal, Square } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import { useConnectionKind } from "../../../product/state/connection";
import { useModelStore } from "../../../product/state/modelStore";
import { useWorkspace } from "../../../product/state/workspace";
import { ProviderLogo } from "../../../product/ui/ProviderLogo";
import { IconButton } from "../../../ui/controls";
import { Menu, type MenuItem } from "../../../ui/Menu";
import { BotFace, botAllStopKey, botStopKey, clearLiveHumanStop, formatCrewModelLabel, resolveConfiguredBotAvatar, resolveEffectiveRoles, toWireProvider, useCrewProfiles, usePendingStop } from "../../crew";
import { addToChiefDraft } from "./direct/chiefDraft";
import { quoteReplyToBot } from "./direct/directQuote";
import { DirectComposer } from "./direct/DirectComposer";
import { newClientMessageId, type DirectRecipient } from "./direct/directModel";
import { postDirectBotMessage } from "./session/sessionViewApi";
import { useUi } from "../../../product/state/ui";
import { WorkerStats } from "./direct/WorkerStats";
import { ExplainPanel } from "./explain/ExplainPanel";
import { sessionSkillInventoryOf } from "./explain/planE/skillInventory";
import { RestoreContextAction } from "./restoreContext/RestoreContextAction";
import { restoreSummaryFor } from "./restoreContext/restoreContext";
import { useSessionReactions } from "./session/sessionMotion";
import { useThreadSessionView } from "./session/useThreadSessionView";
import { questionsForWorker } from "./questions/questionOutline";
import { formatCount, roleLabelOf, toCount } from "./session/sessionFormat";
import { ToDoDock } from "./todos/ToDoDock";
import { TodoRunStatus } from "./todos/TodoRunStatus";
import {
  botDotClassOf,
  botFaceRoleOf,
  botFaceStateOf,
  botPillToneOf,
  botStatusLabelOf,
} from "./botMapping";
import { BotHelpersSection } from "./BotHelpersSection";
import { canAskChief, runAskChief } from "./AskChief";
import { BotSessionTranscript } from "./BotSessionTranscript";
import {
  isBotActiveState,
  type BotSessionPanelProps,
  type BotToolCallItem,
} from "./botSessionTypes";
import { useBotSessionTranscript } from "./useBotSessionTranscript";
import { DirectStopNotice } from "./continuity/DirectStopNotice";
import "./crewThread.css";
import "./drawer/workerDrawer.css";

export type { BotSessionPanelProps, BotToolCallItem };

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
  toolCalls,
  onStop,
  onRefreshBots,
  onViewDiff,
  goalActive = false,
}: BotSessionPanelProps) {
  const recipient = useState<DirectRecipient>("direct");
  const offline = useConnectionKind() !== null;
  const [detailsOpen, setDetailsOpen] = useState(false);
  const [moreMenu, setMoreMenu] = useState<{ x: number; y: number; trigger?: HTMLElement } | null>(null);
  const [todoContinuing, setTodoContinuing] = useState(false);
  const [todoExpanded, setTodoExpanded] = useState(false);
  const profile = useCrewProfiles((state) => state.projects[projectId]);
  const global = useCrewProfiles((state) => state.global);
  const animated = global.botAnimations !== "off";
  const roleConfig = resolveEffectiveRoles(global, profile).find(
    (entry) => entry.id === bot.bot_id || entry.name.toLowerCase() === bot.bot_name.toLowerCase(),
  );

  const transcript = useBotSessionTranscript(bot, toolCalls);
  const [quoteNotice, setQuoteNotice] = useState<string | null>(null);

  const resolvedThreadId = threadId ?? bot.thread_id;
  const parentId = resolvedThreadId ?? "";
  const botStopPending = usePendingStop(parentId ? botStopKey(parentId, bot.bot_id) : null);
  const allStopPending = usePendingStop(parentId ? botAllStopKey(parentId) : null);
  const stopPending = botStopPending || allStopPending;
  // A bot state change refreshes the session view so its attempt/approval/failure ids can drive motion.
  const session = useThreadSessionView(parentId, bot.state + ":" + (bot.active_task_id ?? "") + ":" + (bot.worker_thread_id ?? ""));
  const threadSkillInventory = sessionSkillInventoryOf(session.view?.skill_inventory);
  const sessionReactions = useSessionReactions(parentId, session.view);

  // The selected worker's own row and attempt key the direct draft.
  const worker = useMemo(() => {
    const workers = session.view?.workers ?? [];
    return workers.find((entry) =>
      entry.bot_id === bot.bot_id
      || Boolean(bot.worker_thread_id && entry.worker_thread_id === bot.worker_thread_id)) ?? null;
  }, [session.view, bot.bot_id, bot.worker_thread_id]);
  const workerThreadId = bot.worker_thread_id ?? worker?.worker_thread_id ?? null;
  const workerRestore = useMemo(
    () => restoreSummaryFor(worker, transcript.evidenceEvents, workerThreadId),
    [worker, transcript.evidenceEvents, workerThreadId],
  );
  const attemptId = useMemo(() => {
    if (worker?.attempt_id) return worker.attempt_id;
    const tasks = session.view?.shared_tasks ?? [];
    for (const task of tasks) {
      const attempt = [...task.attempts].reverse().find((entry) =>
        !entry.superseded
        && (entry.bot_id === bot.bot_id || Boolean(bot.worker_thread_id && entry.worker_thread_id === bot.worker_thread_id)));
      if (attempt) return attempt.task_id;
    }
    return bot.active_task_id ?? null;
  }, [worker, session.view, bot.bot_id, bot.worker_thread_id, bot.active_task_id]);
  const canQuote = useWorkspace((state) => {
    const parent = state.threads[parentId];
    if (!parent || state.missingThreads[parentId] || parent.project_removed || parent.lifecycle?.archived_at) return false;
    if (["side", "subagent", "crew"].includes(parent.lifecycle?.relation ?? "")) return false;
    return parent.project_id === projectId;
  });
  const canAsk = useWorkspace((state) =>
    canAskChief(state, resolvedThreadId, projectId, bot.worker_thread_id),
  );
  // Context evidence is shown only for a trusted, non-imported, non-scratch parent thread.
  const parentThread = useWorkspace((state) => state.threads[parentId]);
  const evidenceAllowed = (session.view ? session.view.environment.trusted : true)
    && parentThread?.imported_at === undefined
    && !parentThread?.scratch
    && !parentThread?.project_removed;
  // The newest bot reply and its own timestamp, so a quote to this bot names the reply it came from.
  const lastReply = useMemo(() => {
    for (let index = transcript.items.length - 1; index >= 0; index -= 1) {
      const item = transcript.items[index];
      if (item?.kind === "message" && item.role === "assistant" && item.text.trim()) return { text: item.text, at: item.ts };
    }
    return transcript.lastAssistantText?.trim() ? { text: transcript.lastAssistantText, at: "" } : null;
  }, [transcript.items, transcript.lastAssistantText]);
  const quoteToChief = () => {
    const assistant = transcript.lastAssistantText;
    if (!assistant) return;
    const excerpt = assistant.replace(/\s+/g, " ").trim().slice(0, 120);
    addToChiefDraft({
      parentThreadId: parentId,
      projectId,
      workerThreadId: bot.worker_thread_id,
      citation: bot.bot_name + " · “" + excerpt + "”",
    });
  };
  // Quote this bot's reply into this bot's own direct draft; the Chief draft and other bots stay untouched.
  const quoteToThisBot = () => {
    if (!lastReply) return;
    const roleText = roleLabelOf(bot.role);
    // The worker row may carry the person's short name ("U2") while the bot summary names the role ("Builder");
    // the quote chip and action use the worker's name beside its role, e.g. "U2 · Builder".
    const targetName = worker?.bot_name?.trim() || bot.bot_name;
    const result = quoteReplyToBot({
      projectId,
      parentThreadId: parentId,
      targetBotId: bot.bot_id,
      targetBotName: targetName,
      targetRole: roleText,
      targetAvailable: bot.state !== "retired",
      reply: {
        text: lastReply.text,
        at: lastReply.at,
        authorId: bot.bot_id,
        authorName: targetName,
        authorRole: roleText,
      },
    });
    setQuoteNotice(result.ok ? null : result.message);
  };
  // The worker's own to-do list comes from the session view's worker plan when the service reports
  // it; the transcript's latest plan activity is the fallback for older payloads.
  const workerPlan = worker?.plan ?? [];
  const todoSteps = (workerPlan.length > 0 ? workerPlan : transcript.planSteps).map((step) => ({ text: step.text, status: step.status ?? null }));
  // Explain's Questions tab shows only this worker's recorded questions; the selected thread's own
  // questions stay in the session panel and are never attributed to a worker by guessing.
  const questionThreadId = bot.worker_thread_id ?? worker?.worker_thread_id ?? null;
  const workerQuestions = questionsForWorker(session.view?.questions, questionThreadId);

  useEffect(() => {
    setDetailsOpen(false);
    setMoreMenu(null);
    setQuoteNotice(null);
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
  // The same bot may have several attempts. Never attribute an ambiguous reading to this tab.
  const matches = session.view?.workers.filter((row) =>
    row.bot_id === bot.bot_id &&
    (!bot.worker_thread_id || row.worker_thread_id === bot.worker_thread_id) &&
    (!bot.active_task_id || (row.attempt_id ?? row.task_id) === bot.active_task_id));
  const statsWorker = matches?.length === 1 ? matches[0] ?? null : null;
  const rawContextPercent = contextPercent ?? bot.context_percent ?? statsWorker?.context_percent ?? null;
  const pct =
    typeof rawContextPercent === "number" && Number.isFinite(rawContextPercent)
      ? Math.min(100, Math.max(0, Math.round(rawContextPercent)))
      : null;
  const waitingToStart = bot.state === "queued" || bot.state === "dormant";
  const contextFallback = waitingToStart ? "Waiting to start" : "Not reported yet";
  const active = isBotActiveState(bot.state);
  const retired = bot.state === "retired";
  const continueTodo = () => {
    if (todoContinuing || !parentId || !bot.bot_id || !worker?.worker_thread_id) return;
    clearLiveHumanStop(parentId, bot.bot_id);
    setTodoContinuing(true);
    void postDirectBotMessage(parentId, bot.bot_id, {
      project_id: projectId,
      client_message_id: newClientMessageId(),
      text: "",
      action: "continue",
    })
      .then((res) => {
        if (res.message.status === "declined") useUi.getState().pushToast(res.message.reason ?? "Continue was declined.");
        onRefreshBots?.();
        session.refresh();
      })
      .catch(() => useUi.getState().pushToast("Couldn’t continue " + bot.bot_name + ". Try again."))
      .finally(() => setTodoContinuing(false));
  };
  const resolvedSubagents = subagents !== undefined ? subagents : (bot.subagents ?? null);
  const resolvedHelpers = helpers !== undefined ? helpers : bot.helpers;
  const targetBotName = worker?.bot_name?.trim() || bot.bot_name;
  const cumulativeTokens = toCount(statsWorker?.cumulative_tokens);
  const configuredCompact = roleConfig
    ? (formattedModel && formattedModel !== "Default" ? formattedModel : roleConfig.provider)
    : null;
  const recordedEngine = (evidenceAllowed ? worker?.context?.engine?.trim() : null)
    || transcript.threadMeta?.engine?.trim()
    || null;
  const recordedModel = transcript.threadMeta?.model?.trim() || null;
  const summaryParts = [
    configuredCompact ? `Configured default: ${configuredCompact}` : "Configured default: Unavailable",
    ...(recordedEngine ? [`Recorded engine: ${recordedEngine}`] : []),
    scopeLabel,
    ...(cumulativeTokens !== null ? [`${formatCount(cumulativeTokens)} tok`] : pct !== null ? [`${pct}% ctx`] : []),
  ];
  const moreMenuItems: MenuItem[] = [
    ...(transcript.lastAssistantText
      ? [{
        label: "Quote to Chief",
        disabled: !canQuote,
        title: canQuote ? "Quote the latest reply in your Chief draft" : "Parent chat unavailable",
        onSelect: quoteToChief,
      }]
      : []),
    ...(lastReply
      ? [{
        label: `Quote to ${targetBotName}`,
        title: `Quote this reply in ${targetBotName}'s own direct draft`,
        onSelect: quoteToThisBot,
      }]
      : []),
    {
      label: "Ask Chief of Staff",
      disabled: !canAsk,
      title: canAsk ? undefined : "Parent chat unavailable",
      onSelect: () => runAskChief({
        projectId,
        threadId: resolvedThreadId,
        label: bot.bot_name,
        detail: bot.active_task_id ?? bot.last_summary ?? bot.status_label,
        sourceId: bot.worker_thread_id,
      }),
    },
  ];

  const globalProfile = useCrewProfiles((state) => state.global);
  const projectProfile = useCrewProfiles((state) => (projectId ? state.projects[projectId] : undefined));
  const panelAvatar = resolveConfiguredBotAvatar(globalProfile, projectProfile, role, bot.bot_id, {
    face_shape: bot.face_shape,
    face_color: bot.face_color,
    face_style: bot.face_style ?? roleConfig?.faceStyle ?? undefined,
    botName: bot.bot_name,
  });

  return (
    <div
      className="crew-bpanel"
      role="region"
      aria-label={`${bot.bot_name} bot session`}
      data-worker-drawer="clean"
      data-no-raw-xml="true"
    >
      <div className="crew-dhd">
        <div className="crew-dhd-main">
          <BotFace role={role} faceStyle={panelAvatar.faceStyle} shape={panelAvatar.silhouetteShape} color={panelAvatar.colorHex} state={state} size={28} halo animated={animated} phaseSeed={bot.bot_id}
            activity={bot.active_tool_calls?.find((tool) => tool.running)?.kind}
            reaction={sessionReactions[bot.bot_id]} />
          <span className="crew-dhd-name">{bot.bot_name}</span>
          <span className={pillClass}>
            <i className={botDotClassOf(role, bot)} aria-hidden="true" />
            {statusLabel}
          </span>
        </div>
        <div className="crew-dhd-actions">
          <IconButton label="View diff" onClick={() => onViewDiff?.()}>
            <FileDiff size={15} aria-hidden />
          </IconButton>
          <IconButton
            label="More actions"
            aria-haspopup="menu"
            aria-expanded={moreMenu !== null}
            pressed={moreMenu !== null}
            onClick={(event) => {
              if (moreMenu) {
                setMoreMenu(null);
                return;
              }
              const rect = event.currentTarget.getBoundingClientRect();
              setMoreMenu({ x: rect.right, y: rect.bottom + 4, trigger: event.currentTarget });
            }}
          >
            <MoreHorizontal size={15} aria-hidden />
          </IconButton>
          {onStop && active && recipient[0] === "chief" ? (
            <IconButton
              label={"Stop " + bot.bot_name}
              disabled={offline || stopPending}
              busy={stopPending}
              className="crew-dhd-stop"
              onClick={() => onStop(bot.bot_id)}
            >
              <Square size={13} aria-hidden />
            </IconButton>
          ) : null}
        </div>
      </div>

      <div className="crew-dmeta-bar" data-worker-meta="1-line">
        <span className="crew-dmeta-summary" title={summaryParts.join(" · ")}>
          {summaryParts.join(" · ")}
        </span>
        <button
          type="button"
          className="crew-dmeta-toggle"
          aria-expanded={detailsOpen}
          onClick={() => setDetailsOpen((open) => !open)}
        >
          Details
          <ChevronDown size={13} aria-hidden className={detailsOpen ? "open" : undefined} />
        </button>
      </div>

      {moreMenu ? (
        <Menu
          x={moreMenu.x}
          y={moreMenu.y}
          origin="top left"
          trigger={moreMenu.trigger}
          label="Bot session actions"
          items={moreMenuItems}
          onClose={() => setMoreMenu(null)}
        />
      ) : null}

      <DirectStopNotice
        threadId={parentId}
        botId={bot.bot_id}
        statusLabel={statusLabel}
        botState={bot.state}
        stopCode={worker?.stop_code ?? null}
        policy={session.view?.policy ?? null}
        worker={worker}
        contextPercent={pct}
      />

      <RestoreContextAction
        threadId={parentId}
        worker={worker}
        trusted={evidenceAllowed}
        onChanged={session.refresh}
        className="crew-restore-inline"
      />

      {detailsOpen ? (
        <div className="crew-ddetails">
          <div className="crew-dmeta">
            <div className="crew-drow">
              <span>Configured default</span>
              <span className="crew-drow-val">
                {roleConfig ? (
                  <span className="crew-dmeta-model">
                    <ProviderLogo provider={roleConfig.provider} size={14} decorative />
                    <span>{`${formattedModel} · ${roleConfig.provider}`}</span>
                  </span>
                ) : (
                  "Unavailable"
                )}
              </span>
            </div>
            <div className="crew-drow">
              <span>Recorded engine</span>
              <span className="crew-drow-val crew-drow-mono">
                {recordedEngine
                  ? (recordedModel ? `${recordedModel} · ${recordedEngine}` : recordedEngine)
                  : recordedModel ?? "Unavailable"}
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
            {transcript.threadMetaError ? (
              <div className="crew-drow" data-thread-meta-error="true">
                <span>Metadata</span>
                <span className="crew-drow-val">{transcript.threadMetaError}</span>
              </div>
            ) : null}
          </div>

          <WorkerStats
            botName={bot.bot_name}
            worker={statsWorker}
            turns={transcript.turnCount}
          />

          <BotHelpersSection subagents={resolvedSubagents} helpers={resolvedHelpers} />

          <ExplainPanel
            botName={bot.bot_name}
            items={transcript.items}
            evidenceEvents={transcript.evidenceEvents}
            entries={transcript.entries}
            live={transcript.live}
            cancelled={transcript.threadMeta?.last_run_state === "cancelled" || transcript.threadMeta?.last_run_state === "interrupted"}
            trusted={evidenceAllowed}
            workerThreadId={workerThreadId}
            sessionContext={worker?.context ?? null}
            contextRestore={workerRestore}
            threadSkillInventory={threadSkillInventory}
            questions={workerQuestions}
          />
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
        rawPrompts={transcript.rawPrompts}
      />

      {todoSteps.length > 0 ? (
        <div className="crew-todo-host">
          <ToDoDock
            steps={todoSteps}
            title="To-dos"
            expanded={todoExpanded}
            onExpandedChange={setTodoExpanded}
          />
        </div>
      ) : null}

      <DirectComposer
        recipientState={recipient}
        threadId={parentId}
        projectId={projectId}
        botId={bot.bot_id}
        botName={bot.bot_name}
        botState={bot.state}
        hasSession={Boolean(bot.worker_thread_id || worker?.worker_thread_id)}
        workerThreadId={bot.worker_thread_id ?? worker?.worker_thread_id ?? null}
        attemptId={attemptId}
        onStop={onStop}
        onRefreshBots={onRefreshBots}
        onSent={transcript.addOptimisticMessage}
      />

      {todoSteps.length > 0 ? (
        <div className="crew-run-status-host">
          <section className="crew-run-status" aria-label="Run status">
            <TodoRunStatus
              expanded={todoExpanded}
              name={bot.bot_name}
              worker={worker}
              policy={session.view?.policy ?? null}
              statusLabel={statusLabel}
              active={active}
              goalActive={goalActive}
              onContinue={retired ? undefined : continueTodo}
              onStop={onStop && !active && !retired ? () => onStop(bot.bot_id) : undefined}
              stopPending={stopPending}
              continuing={todoContinuing}
            />
          </section>
        </div>
      ) : null}
      {quoteNotice ? <p className="crew-quote-error" role="alert">{quoteNotice}</p> : null}
    </div>
  );
}
