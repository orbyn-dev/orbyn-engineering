import { ArrowUp } from "lucide-react";
import { useCallback, useEffect, useRef, useState, type KeyboardEvent } from "react";
import { postThreadChannel } from "../../crew";
import type { DelegatedBotSummaryExt, DirectBotPostRequest } from "./botSessionTypes";

export interface BotSessionComposerProps {
  threadId: string;
  projectId: string;
  bot: DelegatedBotSummaryExt;
  onSent?: (text: string) => void;
}

const MIN_HEIGHT_PX = 36;
const MAX_HEIGHT_PX = 120;

/**
 * Direct bottom interactive composer inside `BotSessionDrawer`.
 * Routes directly to `bot.bot_id` via `POST /api/crew/threads/{id}/channel/post`.
 */
export function BotSessionComposer({
  threadId,
  projectId,
  bot,
  onSent,
}: BotSessionComposerProps) {
  const [draft, setDraft] = useState("");
  const [sending, setSending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const textareaRef = useRef<HTMLTextAreaElement>(null);

  const resize = useCallback(() => {
    const el = textareaRef.current;
    if (!el) return;
    el.style.height = "auto";
    const next = Math.min(MAX_HEIGHT_PX, Math.max(MIN_HEIGHT_PX, el.scrollHeight));
    el.style.height = `${next}px`;
  }, []);

  useEffect(() => {
    resize();
  }, [draft, resize]);

  useEffect(() => {
    setDraft("");
    setError(null);
  }, [threadId, bot.bot_id]);

  const submit = useCallback(async () => {
    const trimmed = draft.trim();
    if (!trimmed || sending) return;
    setSending(true);
    setError(null);
    const body: DirectBotPostRequest = {
      project_id: projectId,
      text: trimmed,
      mode: "team",
      reply_to_task_id: bot.active_task_id ?? null,
      run_solo_once: false,
      estimated_files: null,
      requires_new_test: false,
      target_bot_id: bot.bot_id,
    };
    try {
      const decision = await postThreadChannel(threadId, body);
      if (decision.target.kind === "setup_gate") {
        setError(
          decision.stale_reasons.length > 0
            ? decision.stale_reasons.join(" · ")
            : "Set up your project team before messaging this bot.",
        );
        return;
      }
      setDraft("");
      if (textareaRef.current) {
        textareaRef.current.style.height = `${MIN_HEIGHT_PX}px`;
      }
      onSent?.(trimmed);
    } catch (caught) {
      const message =
        caught instanceof Error && caught.message.trim().length > 0
          ? caught.message
          : `Could not send message to ${bot.bot_name}.`;
      setError(message);
    } finally {
      setSending(false);
    }
  }, [draft, sending, projectId, bot.active_task_id, bot.bot_id, bot.bot_name, threadId, onSent]);

  const handleKeyDown = (event: KeyboardEvent<HTMLTextAreaElement>) => {
    if (
      event.key === "Enter" &&
      !event.shiftKey &&
      !event.metaKey &&
      !event.ctrlKey &&
      !event.altKey &&
      !event.nativeEvent.isComposing
    ) {
      event.preventDefault();
      void submit();
    }
  };

  const canSend = draft.trim().length > 0 && !sending;

  return (
    <div className="crew-dcomp">
      {error ? (
        <div className="crew-dcomp-err" role="alert">
          {error}
        </div>
      ) : null}
      <div className="crew-dcomp-row">
        <textarea
          ref={textareaRef}
          className="crew-dcomp-input"
          rows={1}
          value={draft}
          disabled={sending}
          placeholder={`Message ${bot.bot_name}…`}
          aria-label={`Message ${bot.bot_name}`}
          onChange={(event) => setDraft(event.target.value)}
          onKeyDown={handleKeyDown}
        />
        <button
          type="button"
          className="crew-dcomp-send"
          aria-label={`Send message to ${bot.bot_name}`}
          disabled={!canSend}
          onClick={() => void submit()}
        >
          <ArrowUp size={15} aria-hidden />
        </button>
      </div>
    </div>
  );
}
