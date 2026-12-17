import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { ThreadChannelEvent } from "../../../generated/ThreadChannelEvent";
import { botFaceStateOf } from "./botMapping";

export type LiveHandoff = NonNullable<ThreadChannelEvent["handoff"]> & {
  threadId: string;
  received: number;
};

/** The handoff's stable event identity: W5's explicit attempt id, or the task id for older payloads. */
export function handoffAttempt(pair: Pick<LiveHandoff, "attempt_id" | "task_id">): string {
  return pair.attempt_id?.trim() || pair.task_id;
}

export function eligiblePair(bots: readonly DelegatedBotSummary[], pair: LiveHandoff) {
  const { sender_bot_id: sender, recipient_bot_id: recipient } = pair;
  if (sender === recipient) return false;
  return [sender, recipient].every((id) => {
    if (typeof id !== "string" || !id.trim() || id.trim().toLowerCase() === "chief") return false;
    const matches = bots.filter((bot) => bot.bot_id === id);
    const bot = matches[0];
    return matches.length === 1 && bot?.thread_id === pair.threadId && bot.state !== "retired"
      && !["waiting", "failed"].includes(botFaceStateOf(bot));
  });
}

/** Subscribe precedes snapshot on both transports. Queued frames at the snapshot boundary are ambiguous. */
export function handoffWindow(threadId: string) {
  let baseline = Infinity;
  const seen = new Set<string>();
  return {
    reset() { baseline = Infinity; },
    snapshot(event: ThreadChannelEvent) {
      baseline = Date.parse(event.timestamp);
      if (event.handoff?.task_id) seen.add(handoffAttempt(event.handoff));
    },
    update(event: ThreadChannelEvent): LiveHandoff | undefined {
      const handoff = event.handoff;
      if (!handoff || event.thread_id !== threadId || typeof handoff.task_id !== "string"
        || !handoff.task_id.trim()) return;
      const identity = handoffAttempt(handoff);
      if (seen.has(identity)) return;
      seen.add(identity);
      if (seen.size > 256) seen.delete(seen.values().next().value!);
      if (!(Date.parse(event.timestamp) > baseline) || document.visibilityState !== "visible") return;
      const pair = { ...handoff, threadId, received: performance.now() };
      if (eligiblePair(event.bots, pair)) return pair;
    },
  };
}
