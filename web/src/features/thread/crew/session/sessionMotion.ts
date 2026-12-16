import { useEffect, useRef, useState } from "react";
import type { SessionWorker } from "../../../../generated/SessionWorker";
import type { ThreadSessionView } from "../../../../generated/ThreadSessionView";
import type { BotReaction } from "../../../crew";

/**
 * Motion reactions derived from the session view's stable ids: attempt, approval/question, failure
 * event, and verified candidate. Only transitions between two connected reads of the same thread
 * fire; an initial read, a reconnect or a replay never does. Replays are additionally guarded by
 * the BotFace consumed set and its state rules, which key on the event id and attempt/revision.
 */
export function sessionReactionsOf(
  previous: readonly SessionWorker[] | null,
  next: readonly SessionWorker[],
  threadId: string,
): Record<string, BotReaction> {
  if (!previous || previous.length === 0 || !threadId) return {};
  const beforeByBot = new Map(previous.map((worker) => [worker.bot_id, worker]));
  const reactions: Record<string, BotReaction> = {};
  for (const worker of next) {
    const before = beforeByBot.get(worker.bot_id);
    if (!before) continue;
    // A replaced worker session is a new session, not a transition of the old one.
    if (before.worker_thread_id && worker.worker_thread_id && before.worker_thread_id !== worker.worker_thread_id) continue;
    const attempt = worker.attempt_id?.trim() || worker.task_id?.trim() || undefined;
    const failureId = worker.failure_event_id?.trim() || null;
    if (failureId && failureId !== (before.failure_event_id ?? null)) {
      reactions[worker.bot_id] = {
        kind: "failure",
        id: JSON.stringify(["failure", threadId, worker.bot_id, failureId]),
        ...(attempt ? { attempt } : {}),
        phase: "failure",
      };
      continue;
    }
    const holdId = worker.approval_id?.trim() || worker.question_id?.trim() || null;
    const beforeHold = before.approval_id?.trim() || before.question_id?.trim() || null;
    if (holdId && holdId !== beforeHold) {
      reactions[worker.bot_id] = {
        kind: "waiting",
        id: JSON.stringify(["waiting", threadId, worker.bot_id, holdId]),
        ...(attempt ? { attempt } : {}),
        phase: worker.question_id ? "question" : "approval",
      };
      continue;
    }
    if (worker.attempt_id && worker.attempt_id !== (before.attempt_id ?? null)) {
      reactions[worker.bot_id] = {
        kind: "assigned",
        id: JSON.stringify(["assigned", threadId, worker.bot_id, worker.attempt_id]),
        attempt: worker.attempt_id,
        phase: "assigned",
      };
      continue;
    }
    if (worker.verified_result === true && worker.candidate_revision
      && (before.verified_result !== true || before.candidate_revision !== worker.candidate_revision)) {
      reactions[worker.bot_id] = {
        kind: "verified",
        id: JSON.stringify(["verified", threadId, worker.bot_id, worker.attempt_id ?? "", worker.candidate_revision]),
        ...(attempt ? { attempt } : {}),
        revision: worker.candidate_revision,
      };
    }
  }
  return reactions;
}

/** Tracks worker transitions for one thread and returns fresh reactions keyed by bot id. */
export function useSessionReactions(threadId: string, view: ThreadSessionView | null): Record<string, BotReaction> {
  const previous = useRef<{ threadId: string; workers: readonly SessionWorker[] } | null>(null);
  const [reactions, setReactions] = useState<Record<string, BotReaction>>({});
  useEffect(() => {
    const workers = view && view.thread_id === threadId ? view.workers : null;
    if (!workers) {
      previous.current = null;
      setReactions({});
      return;
    }
    const prior = previous.current?.threadId === threadId ? previous.current.workers : null;
    setReactions(sessionReactionsOf(prior, workers, threadId));
    previous.current = { threadId, workers };
  }, [threadId, view]);
  return reactions;
}
