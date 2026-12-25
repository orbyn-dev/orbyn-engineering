import { AlertCircle, ChevronRight, Eye, FileEdit, Terminal } from "lucide-react";
import { memo, useEffect, useRef, useState } from "react";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import { formatHeartbeatStatus } from "../../../product/timeline/backgroundTasks";
import type { TimelineEntry } from "../../../product/timeline/timeline";
import type { RunSpan, ToolHeartbeat, ToolItem } from "../../../product/timeline/types";
import { OpenStateScope } from "../../../ui/openState";
import { Markdown } from "../../content";
import { TimelineRow } from "../timeline/items";
import { ChatSourceLinks } from "../messages/ChatSourceLinks";
import { ThreadScope } from "../messages/MessageActions";
import { TimelineRuns, TimelineThread } from "../timeline/timelineThread";
import type { BotToolCallItem } from "./botSessionTypes";

export interface BotSessionTranscriptProps {
  bot: DelegatedBotSummary;
  entries: readonly TimelineEntry[];
  runs?: Readonly<Record<string, RunSpan>>;
  runningTools: ToolItem[];
  toolHeartbeat?: ToolHeartbeat | null;
  live: boolean;
  loading: boolean;
  fallbackToolCalls: readonly BotToolCallItem[];
  fallbackSummary: string | null;
  fallbackError: string | null;
  rawPrompts?: Readonly<Record<string, string>>;
}

function PromptInspectDisclosure({ raw }: { raw: string }) {
  const [open, setOpen] = useState(false);
  return (
    <div className="crew-prompt-inspect">
      <button
        type="button"
        className="crew-prompt-inspect-btn"
        aria-expanded={open}
        onClick={() => setOpen((current) => !current)}
      >
        <ChevronRight size={12} aria-hidden className={open ? "open" : undefined} />
        Inspect prompt
      </button>
      {open ? (
        <pre className="crew-prompt-inspect-body" tabIndex={0}>
          {raw}
        </pre>
      ) : null}
    </div>
  );
}

const STICKY_BOTTOM_THRESHOLD_PX = 32;
const MemoTimelineRow = memo(TimelineRow);

function emptyStateCopyOf(bot: DelegatedBotSummary): string {
  if ((bot.state === "queued" || bot.state === "dormant") && bot.queue_depth > 0) {
    const noun = bot.queue_depth === 1 ? "task" : "tasks";
    return `Queued behind ${bot.queue_depth} ${noun}.`;
  }
  return `No messages yet.`;
}

function emptyLiveCopyOf(bot: DelegatedBotSummary): string {
  if (bot.state === "acquiring") return `Starting ${bot.bot_name}…`;
  if (bot.state === "compacting") return `Compacting ${bot.bot_name}…`;
  if (bot.state === "queued") return `Starting ${bot.bot_name}…`;
  if (!bot.worker_thread_id) return `Starting ${bot.bot_name}…`;
  const trimmed = bot.status_label.trim();
  if (trimmed && /^working\s*·/i.test(trimmed)) return trimmed;
  return "Working…";
}

function liveFooterCopyOf(
  bot: DelegatedBotSummary,
  runningTools: readonly ToolItem[],
  toolHeartbeat?: ToolHeartbeat | null,
): string {
  if (toolHeartbeat) return formatHeartbeatStatus(toolHeartbeat);
  if (runningTools.length === 1) return `Running ${runningTools[0]!.name}…`;
  if (runningTools.length > 1) return `Running ${runningTools.length} tools…`;
  if (bot.state === "compacting") return "Compacting context…";
  if (bot.state === "acquiring") return `Starting ${bot.bot_name}…`;
  const trimmed = bot.status_label.trim();
  if (trimmed && /^working\s*·/i.test(trimmed)) return trimmed;
  return "Working…";
}

/**
 * Live scrollable `(thread, bot)` transcript body for `BotSessionPanel`.
 * Uses the native Chief-of-Staff `TimelineRow` primitives for Markdown, reasoning,
 * tool trails, and inline approvals, and auto-scrolls to bottom unless scrolled up.
 */
export function BotSessionTranscript({
  bot,
  entries,
  runs,
  runningTools,
  toolHeartbeat,
  live,
  loading,
  fallbackToolCalls,
  fallbackSummary,
  fallbackError,
  rawPrompts,
}: BotSessionTranscriptProps) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const stickToBottomRef = useRef(true);

  const handleScroll = () => {
    const el = scrollRef.current;
    if (!el) return;
    const distanceFromBottom = el.scrollHeight - el.scrollTop - el.clientHeight;
    stickToBottomRef.current = distanceFromBottom <= STICKY_BOTTOM_THRESHOLD_PX;
  };

  useEffect(() => {
    stickToBottomRef.current = true;
  }, [bot.bot_id]);

  useEffect(() => {
    const el = scrollRef.current;
    if (!el || !stickToBottomRef.current) return;
    el.scrollTop = el.scrollHeight;
  }, [entries, fallbackToolCalls, fallbackSummary, fallbackError, live]);

  const workerThreadId = bot.worker_thread_id ?? null;
  const hasContent =
    entries.length > 0 ||
    fallbackToolCalls.length > 0 ||
    Boolean(fallbackSummary) ||
    Boolean(fallbackError);
  const showActiveEmpty = live || (bot.state === "queued" && bot.queue_depth === 0);

  return (
    <div
      ref={scrollRef}
      className="crew-dbody"
      role="log"
      tabIndex={0}
      aria-label={`${bot.bot_name} session transcript`}
      onScroll={handleScroll}
    >
      {loading && !hasContent ? (
        <div
          className="crew-bskel"
          role="status"
          aria-busy="true"
          aria-label={`Loading ${bot.bot_name} session`}
        >
          <span className="crew-bskel-line" aria-hidden="true" />
          <span className="crew-bskel-line crew-bskel-line-short" aria-hidden="true" />
        </div>
      ) : !hasContent ? (
        showActiveEmpty ? (
          <div className="crew-chat-live crew-chat-live-empty" role="status" aria-live="polite">
            <span className="crew-spin-sm" aria-hidden="true" />
            <span>{emptyLiveCopyOf(bot)}</span>
          </div>
        ) : (
          <p className="crew-chat-empty">{emptyStateCopyOf(bot)}</p>
        )
      ) : (
        <TimelineThread.Provider value={workerThreadId}>
          <ChatSourceLinks threadId={workerThreadId}>
          <TimelineRuns.Provider value={runs ?? null}>
          <ThreadScope.Provider value={workerThreadId}>
            <OpenStateScope.Provider value={`bot-panel:${workerThreadId ?? bot.bot_id}`}>
            <div className="crew-chat">
              {entries.map((entry) => {
                const rawPrompt = entry.kind === "message" ? rawPrompts?.[entry.key] : undefined;
                return (
                  <div key={entry.key} className={`item item-${entry.kind}`} data-entry={entry.key}>
                    <MemoTimelineRow entry={entry} live={live} tools={runningTools} />
                    {rawPrompt ? <PromptInspectDisclosure raw={rawPrompt} /> : null}
                  </div>
                );
              })}
              {fallbackToolCalls.map((call) => (
                <div key={call.id} className="crew-tc crew-tc-standalone">
                  {call.running ? (
                    <span className="crew-spin-sm" aria-hidden="true" />
                  ) : call.kind === "edit" ? (
                    <FileEdit size={13} aria-hidden />
                  ) : call.kind === "read" ? (
                    <Eye size={13} aria-hidden />
                  ) : (
                    <Terminal size={13} aria-hidden />
                  )}
                  <code className="crew-tc-code">{call.label}</code>
                </div>
              ))}
              {fallbackSummary ? (
                <div className="crew-chat-summary">
                  <span className="crew-chat-msg-role">Summary</span>
                  <div className="msg-assistant">
                    <Markdown text={fallbackSummary} />
                  </div>
                </div>
              ) : null}
              {fallbackError ? (
                <div className="crew-chat-error" role="alert">
                  <AlertCircle size={14} aria-hidden />
                  <span>{fallbackError}</span>
                </div>
              ) : null}
              {live ? (
                <div className="crew-chat-live" role="status" aria-live="polite">
                  <span className="crew-spin-sm" aria-hidden="true" />
                  <span>{liveFooterCopyOf(bot, runningTools, toolHeartbeat)}</span>
                </div>
              ) : null}
            </div>
            </OpenStateScope.Provider>
          </ThreadScope.Provider>
          </TimelineRuns.Provider>
          </ChatSourceLinks>
        </TimelineThread.Provider>
      )}
    </div>
  );
}
