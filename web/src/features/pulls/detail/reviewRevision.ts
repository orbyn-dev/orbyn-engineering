import { useEffect, useState } from "react";
import { createStore } from "zustand";
import type { ReviewLineComment } from "../../../api/types";
import { useQueuePlace } from "../../../lib/useQueueReturn";
import { toFailure } from "../../../lib/useAsync";

/** A background refresh must never retarget an open review or its notes. */
export interface ReviewRevision {
  head?: string;
  drafts?: ReturnType<typeof useReviewDrafts>;
  reject(failure: unknown): boolean;
}

interface SavedReview {
  lines: ReviewLineComment[];
  summary: string;
  conversation: string;
  codeHead?: string;
  conversationHead?: string;
  codeIncomplete: boolean;
  conversationIncomplete: boolean;
}
interface ReplyEntry {
  draft: { text: string; head?: string };
  sending?: boolean;
  rejection?: { head: string; failure: ReturnType<typeof toFailure> };
  error?: string;
}

export const replyDrafts = () => createStore<Record<string, ReplyEntry>>(() => ({}));

const savedReviews = () => new Map<string, SavedReview>();

// Keep the original review heads with their drafts, including unknown submission outcomes.
export function useSubmissionState(savedHead?: string, uncertain = false) {
  const head = useState<string | undefined>(savedHead);
  const incomplete = useState(uncertain);
  const busy = useState(false);
  return { head, incomplete, busy };
}

export function useReviewDrafts(key?: string) {
  const cache = useQueuePlace(savedReviews);
  const replies = useQueuePlace(replyDrafts);
  const saved = key ? cache.get(key) : undefined;
  const lines = useState<ReviewLineComment[]>(saved?.lines ?? []);
  const summary = useState(saved?.summary ?? "");
  const conversation = useState(saved?.conversation ?? "");
  const codeState = useSubmissionState(saved?.codeHead, saved?.codeIncomplete);
  const conversationState = useSubmissionState(saved?.conversationHead, saved?.conversationIncomplete);
  useEffect(() => {
    if (!key) return;
    if (!lines[0].length && !summary[0] && !conversation[0]) {
      cache.delete(key);
      return;
    }
    cache.set(key, {
      lines: lines[0], summary: summary[0], conversation: conversation[0],
      codeHead: codeState.head[0], conversationHead: conversationState.head[0],
      codeIncomplete: codeState.incomplete[0] || codeState.busy[0],
      conversationIncomplete: conversationState.incomplete[0] || conversationState.busy[0],
    });
  });
  return { lines, summary, conversation, codeState, conversationState, replies };
}

export function useReviewRevision(current: string | null | undefined, reload: () => void, key?: string) {
  const [seen, setSeen] = useState(current);
  const [rejected, setRejected] = useState<string>();
  useEffect(() => {
    if (!seen && current) setSeen(current);
  }, [seen, current]);
  const changed = Boolean(rejected || (seen && current !== seen));
  const head = !changed && current && current === seen ? current : undefined;
  const drafts = useReviewDrafts(key);
  const review: ReviewRevision = {
    drafts,
    head,
    reject(failure) {
      if (toFailure(failure).code !== "pull_head_changed") return false;
      setRejected(head);
      reload();
      return true;
    },
  };
  const accept = current && current !== rejected ? () => {
    setSeen(current);
    setRejected(undefined);
  } : undefined;
  return { review, changed, accept };
}
