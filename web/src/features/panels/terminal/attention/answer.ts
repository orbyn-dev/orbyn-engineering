import { useCallback, useRef, useState } from "react";
import { create } from "zustand";
import { api, ApiFailure } from "../../../../api/client";
import type { TerminalAnswerYesNo } from "../../../../generated/TerminalAnswerYesNo";
import type { TerminalAttentionAnswer } from "../../../../generated/TerminalAttentionAnswer";
import type { ClearReason } from "./contract";
import { useAttention, type AttentionEntry } from "./store";

/** The service's sentence for an item that is not waiting any more (docs/cli-agent-attention.md). */
const NOT_WAITING = "That question is not waiting any more.";

/** What one answer carries: the item and exactly one of the text and yes or no (the route takes no other field). */
type AnswerBody = { text: string } | { yes_no: TerminalAnswerYesNo };
type Answer = Pick<TerminalAttentionAnswer, "item_id"> & AnswerBody;

/** The words of the last refused answer per item id, kept apart from the item so they outlive it when the list refreshes. */
export const useAnswerErrors = create<{ errors: ReadonlyMap<string, string>; set(id: string, message: string | null): void; reset(): void }>((set, get) => ({
  errors: new Map(),
  set(id, message) {
    const errors = new Map(get().errors);
    if (message === null) errors.delete(id);
    else errors.set(id, message);
    set({ errors });
  },
  reset: () => set({ errors: new Map() }),
}));

/**
 * Reads the thread's open items again and lets the list follow: a waiting item the service no longer lists is closed here with
 * `reason`, and one it lists that this window lacks is added. A failed read changes nothing.
 */
async function refreshAttention(threadId: string, reason: ClearReason): Promise<void> {
  let live: readonly unknown[];
  try {
    live = (await api.terminalAttention(threadId)).items;
  } catch {
    return;
  }
  const ids = new Set<string>();
  for (const item of live) {
    const id = (item as { id?: unknown } | null)?.id;
    if (typeof id !== "string") continue;
    ids.add(id);
    useAttention.getState().receive({
      seq: 0, ts: "", thread_id: threadId, source: "open", event: { type: "CUSTOM", name: "orbyn.terminal_attention", value: item },
    });
  }
  useAttention.getState().settle(threadId, ids, reason);
}

/** The one answer in flight for an item. A second press while it is out sends nothing. */
export function useAnswer(entry: AttentionEntry) {
  const inFlight = useRef(false);
  const [busy, setBusy] = useState<"yes" | "no" | "text" | null>(null);
  const { id, threadId, terminalId } = entry;
  const send = useCallback(
    async (body: AnswerBody, which: "yes" | "no" | "text"): Promise<boolean> => {
      if (inFlight.current) return false;
      inFlight.current = true;
      setBusy(which);
      useAnswerErrors.getState().set(id, null);
      try {
        await api.answerTerminalAttention(threadId, terminalId, { item_id: id, ...body } satisfies Answer);
        await refreshAttention(threadId, "input");
        return true;
      } catch (error) {
        const message = error instanceof ApiFailure ? error.message : "Can't reach the Orbyn service.";
        useAnswerErrors.getState().set(id, message);
        if (error instanceof ApiFailure && error.message === NOT_WAITING) await refreshAttention(threadId, "output");
        return false;
      } finally {
        inFlight.current = false;
        setBusy(null);
      }
    },
    [id, threadId, terminalId],
  );
  return { busy, send };
}
