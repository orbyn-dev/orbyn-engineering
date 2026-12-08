import { AlertCircle, Eye, FileEdit, Terminal } from "lucide-react";
import { useEffect, useRef } from "react";
import { Button } from "../../../ui/controls";
import type { BotTranscriptEntry, DelegatedBotSummaryExt } from "./botSessionTypes";

export interface BotSessionTranscriptProps {
  bot: DelegatedBotSummaryExt;
  entries: readonly BotTranscriptEntry[];
  decidingApprovalIds: Readonly<Record<string, boolean>>;
  approvalErrors: Readonly<Record<string, string>>;
  onDecideApproval: (approvalId: string, allow: boolean) => void;
}

const STICKY_BOTTOM_THRESHOLD_PX = 32;

function emptyStateCopyOf(bot: DelegatedBotSummaryExt): string {
  if ((bot.state === "queued" || bot.state === "dormant") && bot.queue_depth > 0) {
    const noun = bot.queue_depth === 1 ? "task" : "tasks";
    return `Queued behind ${bot.queue_depth} ${noun} — or message ${bot.bot_name} directly below.`;
  }
  return `No messages yet — message ${bot.bot_name} directly below.`;
}

/**
 * Live scrollable `(thread, bot)` transcript body for `BotSessionDrawer`.
 * Auto-scrolls to bottom on new entries unless the user scrolled up.
 */
export function BotSessionTranscript({
  bot,
  entries,
  decidingApprovalIds,
  approvalErrors,
  onDecideApproval,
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
  }, [entries]);

  return (
    <div
      ref={scrollRef}
      className="crew-dbody"
      role="log"
      tabIndex={0}
      aria-label={`${bot.bot_name} session transcript`}
      onScroll={handleScroll}
    >
      {entries.length === 0 ? (
        <p className="crew-chat-empty">{emptyStateCopyOf(bot)}</p>
      ) : (
        <div className="crew-chat">
          {entries.map((entry) => {
            if (entry.kind === "message") {
              const isUser = entry.role === "user";
              return (
                <div
                  key={entry.id}
                  className={isUser ? "crew-chat-msg crew-chat-msg-user" : "crew-chat-msg crew-chat-msg-bot"}
                >
                  <span className="crew-chat-msg-role">{isUser ? "You" : bot.bot_name}</span>
                  <div className="crew-chat-msg-text">{entry.text}</div>
                </div>
              );
            }
            if (entry.kind === "reasoning") {
              return (
                <details key={entry.id} className="crew-chat-reason">
                  <summary className="crew-chat-reason-sum">
                    {entry.done ? "Thought process" : "Thinking…"}
                  </summary>
                  <div className="crew-chat-reason-body">{entry.text}</div>
                </details>
              );
            }
            if (entry.kind === "tool") {
              return (
                <div key={entry.id} className="crew-tc crew-tc-standalone">
                  {entry.running ? (
                    <span className="crew-spin-sm" aria-hidden="true" />
                  ) : entry.toolKind === "edit" ? (
                    <FileEdit size={13} aria-hidden />
                  ) : entry.toolKind === "read" ? (
                    <Eye size={13} aria-hidden />
                  ) : (
                    <Terminal size={13} aria-hidden />
                  )}
                  <code className="crew-tc-code">{entry.label}</code>
                </div>
              );
            }
            if (entry.kind === "approval") {
              const pending = entry.approval.state === "pending";
              const deciding = Boolean(decidingApprovalIds[entry.approval.id]);
              const approvalError = approvalErrors[entry.approval.id];
              return (
                <div key={entry.id} className="crew-chat-approval">
                  <div className="crew-chat-approval-head">{entry.approval.summary}</div>
                  {approvalError ? (
                    <div className="crew-chat-approval-err" role="alert">
                      {approvalError}
                    </div>
                  ) : null}
                  {pending ? (
                    <div className="crew-chat-approval-acts">
                      <Button
                        tone="primary"
                        small
                        busy={deciding}
                        onClick={() => onDecideApproval(entry.approval.id, true)}
                      >
                        Allow
                      </Button>
                      <Button
                        tone="secondary"
                        small
                        disabled={deciding}
                        onClick={() => onDecideApproval(entry.approval.id, false)}
                      >
                        Deny
                      </Button>
                    </div>
                  ) : (
                    <span className="crew-chat-msg-role">{entry.approval.state}</span>
                  )}
                </div>
              );
            }
            if (entry.kind === "summary") {
              return (
                <div key={entry.id} className="crew-chat-summary">
                  <span className="crew-chat-msg-role">Summary</span>
                  <div className="crew-chat-msg-text">{entry.text}</div>
                </div>
              );
            }
            return (
              <div key={entry.id} className="crew-chat-error" role="alert">
                <AlertCircle size={14} aria-hidden />
                <span>{entry.text}</span>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
