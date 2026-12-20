import { useEffect, useMemo } from "react";
import { create } from "zustand";
import type { IssueRef } from "../contract";
import { issuesApi, useApiVersion } from "../api";
import { refKey } from "./model";

/** What the chip, the row markers and the detail card share: every thread's linked issues, read in one request. */
interface LinksStore {
  byThread: Record<string, IssueRef[]>;
  /** The client version the links were read from, or null before the first read. */
  readFrom: number | null;
  failed: boolean;
}

const useLinks = create<LinksStore>(() => ({ byThread: {}, readFrom: null, failed: false }));
const EMPTY: IssueRef[] = [];
let inflight: { version: number; id: number; done: Promise<void> } | null = null;
let reads = 0;

export function resetIssueLinks(): void {
  inflight = null;
  useLinks.setState({ byThread: {}, readFrom: null, failed: false });
}

/**
 * Reads the links again. A read for the same client already in flight is shared, unless `afterWrite` asks for one that starts
 * now: a write's follow-up read must not be an answer captured before the write. The newest read applies, so one started
 * earlier can never overwrite it.
 */
export function reloadIssueLinks(version: number, { afterWrite = false }: { afterWrite?: boolean } = {}): Promise<void> {
  if (!afterWrite && inflight?.version === version) return inflight.done;
  const id = ++reads;
  const done = issuesApi().links().then(
    (byThread) => { if (inflight?.id === id) useLinks.setState({ byThread, readFrom: version, failed: false }); },
    () => { if (inflight?.id === id) useLinks.setState({ readFrom: version, failed: true }); },
  ).finally(() => { if (inflight?.id === id) inflight = null; });
  inflight = { version, id, done };
  return done;
}

/** Reads once per client, the first time a consumer shows. */
function useEnsureLinks(): number {
  const version = useApiVersion();
  const readFrom = useLinks((state) => state.readFrom);
  useEffect(() => {
    if (readFrom !== version) void reloadIssueLinks(version);
  }, [readFrom, version]);
  return version;
}

/** A thread's linked issues, oldest link first. Empty until read, and when there are none. */
export function useThreadIssues(threadId: string): { issues: IssueRef[]; reload(): Promise<void>; unlinked(issue: IssueRef): void } {
  const version = useEnsureLinks();
  const issues = useLinks((state) => state.byThread[threadId] ?? EMPTY);
  const client = issuesApi();
  const reload = () => reloadIssueLinks(version, { afterWrite: true });
  const unlinked = (removed: IssueRef) => {
    if (client !== issuesApi()) return;
    // The write succeeded. Keep that fact even if the next read fails or another unlink is pending.
    useLinks.setState(({ byThread, readFrom }) => {
      if (readFrom !== version) return {};
      const remaining = (byThread[threadId] ?? EMPTY).filter((item) => refKey(item) !== refKey(removed));
      return { byThread: { ...byThread, [threadId]: remaining } };
    });
    void reload();
  };
  return { issues, reload, unlinked };
}

/** The thread ids that link this issue, for its Linked threads card. */
export function useIssueThreads(ref: Pick<IssueRef, "tracker" | "scope" | "key">): { threadIds: string[]; loaded: boolean; failed: boolean; retry(): Promise<void> } {
  const version = useEnsureLinks();
  const failed = useLinks((state) => state.failed);
  const byThread = useLinks((state) => state.byThread);
  const loaded = useLinks((state) => state.readFrom !== null);
  const wanted = refKey(ref);
  return { threadIds: Object.keys(byThread).filter((id) => byThread[id]!.some((issue) => refKey(issue) === wanted)), loaded, failed, retry: () => reloadIssueLinks(version) };
}

/** Build one reverse index for the visible queue. Never offer a shortcut from a stale client or failed read. */
export function useIssueLinkIndex() {
  const version = useEnsureLinks();
  const links = useLinks();
  return useMemo(() => {
    const index = new Map<string, string[]>();
    if (links.readFrom !== version || links.failed) return null;
    for (const [id, refs] of Object.entries(links.byThread)) {
      for (const ref of refs) {
        const key = refKey(ref);
        const ids = index.get(key) ?? [];
        if (!ids.includes(id)) ids.push(id);
        index.set(key, ids);
      }
    }
    return index;
  }, [links, version]);
}

/** Reuse the thread link index. It cannot tell us how many other issues the tracker has. */
export function useProjectIssueLinks(threadIds: ReadonlySet<string>) {
  const version = useEnsureLinks();
  const links = useLinks();
  const ready = links.readFrom === version;
  const items = useMemo(() => {
    const refs = new Map<string, IssueRef>();
    if (ready && !links.failed) {
      for (const id of threadIds) {
        for (const issue of links.byThread[id] ?? []) refs.set(refKey(issue), issue);
      }
    }
    return [...refs.values()];
  }, [threadIds, links, ready]);
  return { items, failed: ready && links.failed, retry: () => reloadIssueLinks(version) };
}

/** Session summaries only consume the links already read by the thread chip. */
export function useCachedThreadIssues(threadId: string) {
  const version = useApiVersion();
  const items = useLinks((state) => state.readFrom === version && !state.failed ? state.byThread[threadId] ?? EMPTY : EMPTY);
  const failed = useLinks((state) => state.readFrom === version && state.failed);
  return { items, failed, retry: () => reloadIssueLinks(version) };
}
