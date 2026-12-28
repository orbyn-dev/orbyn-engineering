import { useCallback, useEffect, useRef, useState } from "react";
import { ApiFailure } from "../../../../api/client";
import type { DirectBotMessage } from "../../../../generated/DirectBotMessage";
import { getDirectBotMessages } from "../session/sessionViewApi";

export interface DirectMessagesState {
  messages: DirectBotMessage[];
  status: "loading" | "ready" | "unavailable";
  error: string | null;
  refresh: () => void;
}

const POLL_MS = 5000;

/**
 * Reads the bot's durable direct-message records and refreshes while a queued or accepted message
 * can still change. Scoped to the open bot pane: the timer and request stop on unmount/thread change.
 */
export function useDirectMessages(threadId: string, botId: string, refreshToken?: string | number): DirectMessagesState {
  const [messages, setMessages] = useState<DirectBotMessage[]>([]);
  const [status, setStatus] = useState<DirectMessagesState["status"]>("loading");
  const [error, setError] = useState<string | null>(null);
  const [nonce, setNonce] = useState(0);
  const mounted = useRef(true);
  const abortRef = useRef<AbortController | null>(null);
  const keyRef = useRef(threadId + ":" + botId);
  keyRef.current = threadId + ":" + botId;

  useEffect(() => {
    mounted.current = true;
    return () => {
      mounted.current = false;
      abortRef.current?.abort();
      abortRef.current = null;
    };
  }, []);

  useEffect(() => {
    setMessages([]);
    setStatus("loading");
    setError(null);
  }, [threadId, botId]);

  const refresh = useCallback(() => {
    const requested = keyRef.current;
    abortRef.current?.abort();
    const abort = new AbortController();
    abortRef.current = abort;
    void getDirectBotMessages(threadId, botId, abort.signal)
      .then((response) => {
        if (!mounted.current || abort.signal.aborted || keyRef.current !== requested) return;
        if (response.thread_id !== threadId || response.bot_id !== botId) return;
        setMessages(response.messages);
        setStatus("ready");
        setError(null);
      })
      .catch((failure: unknown) => {
        if (!mounted.current || abort.signal.aborted || keyRef.current !== requested) return;
        if (failure instanceof DOMException && failure.name === "AbortError") return;
        setStatus((previous) => (previous === "ready" ? "ready" : "unavailable"));
        setError(failure instanceof ApiFailure ? failure.message : "Couldn't read delivery status.");
      })
      .finally(() => {
        if (abortRef.current === abort) abortRef.current = null;
      });
  }, [threadId, botId]);

  useEffect(() => {
    refresh();
  }, [refresh, refreshToken, nonce]);

  const pending = messages.some((message) => message.status === "queued" || message.status === "accepted");
  useEffect(() => {
    if (!pending) return;
    const timer = window.setInterval(() => {
      // Only an explicit refresh or a scope change should supersede a slow read.
      if (document.visibilityState === "visible" && !abortRef.current) refresh();
    }, POLL_MS);
    return () => window.clearInterval(timer);
  }, [pending, refresh]);

  return { messages, status, error, refresh: () => setNonce((value) => value + 1) };
}
