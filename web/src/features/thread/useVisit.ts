import { useEffect, useRef, useState } from "react";
import { api } from "./api";
import { useWorkspace } from "../../product/state/workspace";

const VISIT_MARK_MS = 500;

/** True when the thread's recorded `visited_at` is at least as recent as `updated_at`. */
export function isVisitedCurrent(visitedAt: string | null, updatedAt: string | undefined): boolean {
  if (!visitedAt || !updatedAt) return false;
  const parsedVisited = Date.parse(visitedAt);
  const parsedUpdated = Date.parse(updatedAt);
  if (!Number.isNaN(parsedVisited) && !Number.isNaN(parsedUpdated)) {
    return parsedVisited >= parsedUpdated;
  }
  return visitedAt >= updatedAt;
}

/** What you had read when you came here, kept while you stay. The service hears both ends. */
export function useVisit(id: string, visitedAt: string | null, updatedAt: string | undefined) {
  const [seen, setSeen] = useState<string | null | undefined>(() => (updatedAt !== undefined ? visitedAt : undefined));
  if (updatedAt !== undefined && seen === undefined) setSeen(visitedAt);
  const shown = useRef(false);
  shown.current = updatedAt !== undefined;
  const visitedAtRef = useRef(visitedAt);
  visitedAtRef.current = visitedAt;
  const updatedAtRef = useRef(updatedAt);
  updatedAtRef.current = updatedAt;

  useEffect(() => {
    if (!shown.current || isVisitedCurrent(visitedAtRef.current, updatedAtRef.current)) return;
    const mark = () => {
      api.patchThread(id, { visited: true }).then(useWorkspace.getState().putThread, () => undefined);
    };
    // What arrives while you are here counts as read, even if the window just closes.
    const timer = setTimeout(mark, VISIT_MARK_MS);
    return () => clearTimeout(timer);
  }, [id, updatedAt]);

  useEffect(
    () => () => {
      if (!shown.current || isVisitedCurrent(visitedAtRef.current, updatedAtRef.current)) return;
      api.patchThread(id, { visited: true }).then(useWorkspace.getState().putThread, () => undefined);
    },
    [id],
  );

  return seen ?? null;
}
