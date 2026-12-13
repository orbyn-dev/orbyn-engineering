import { useEffect, useState } from "react";
import type { ReviewLineComment } from "../../../api/types";
import { toFailure } from "../../../lib/useAsync";

/** A background refresh must never retarget an open review or its notes. */
export interface ReviewRevision {
  head?: string;
  drafts?: ReturnType<typeof useReviewDrafts>;
  reject(failure: unknown): boolean;
}

// Keep notes through tab switches while a reviewer checks the new files and checks.
export function useReviewDrafts() {
  const lines = useState<ReviewLineComment[]>([]);
  const summary = useState("");
  const conversation = useState("");
  return { lines, summary, conversation };
}

export function useReviewRevision(current: string | null | undefined, reload: () => void) {
  const [seen, setSeen] = useState(current);
  const [rejected, setRejected] = useState<string>();
  useEffect(() => {
    if (!seen && current) setSeen(current);
  }, [seen, current]);
  const changed = Boolean(rejected || (seen && current !== seen));
  const head = !changed && current && current === seen ? current : undefined;
  const drafts = useReviewDrafts();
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
