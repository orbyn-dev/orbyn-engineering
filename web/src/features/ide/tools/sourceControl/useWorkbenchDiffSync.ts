import { useCallback, useEffect, useRef, useState } from "react";
import type { FileDiff } from "../../../../generated/FileDiff";
import type { CodeSession } from "../../session/codeSession";
import { bumpSessionVersion, checkoutChanges, type DiffScope } from "./sourceControlApi";

interface DiffSyncHint {
  path: string;
  preferredScope: DiffScope;
}

export function useWorkbenchDiffSync(
  session: CodeSession,
  diff: FileDiff | null,
  reveal: () => void,
  narrow: boolean,
) {
  const [diffScope, setDiffScope] = useState<DiffScope>("worktree");
  const [cleanNotice, setCleanNotice] = useState(false);
  const [mutating, setMutating] = useState(false);
  const [peers, setPeers] = useState<{ staged: ReadonlyMap<string, FileDiff>; worktree: ReadonlyMap<string, FileDiff> }>(
    () => ({ staged: new Map(), worktree: new Map() }),
  );
  const scopeRef = useRef<DiffScope>(diffScope);
  scopeRef.current = diffScope;
  const syncSeqRef = useRef(0);
  const mutationAbortRef = useRef<AbortController | null>(null);
  const mutatingRef = useRef(false);

  useEffect(() => {
    mutationAbortRef.current?.abort();
    mutationAbortRef.current = null;
    syncSeqRef.current += 1;
    scopeRef.current = "worktree";
    setDiffScope("worktree");
    setCleanNotice(false);
    setPeers({ staged: new Map(), worktree: new Map() });
    return () => {
      mutationAbortRef.current?.abort();
      mutationAbortRef.current = null;
    };
  }, [session]);

  useEffect(() => {
    if (!diff) {
      setCleanNotice(false);
    }
  }, [diff]);

  const runExclusive = useCallback(async <T,>(task: () => Promise<T>): Promise<T | undefined> => {
    if (mutatingRef.current) return undefined;
    mutatingRef.current = true;
    setMutating(true);
    try {
      return await task();
    } finally {
      mutatingRef.current = false;
      setMutating(false);
    }
  }, []);

  const openDiff = useCallback(
    (file: FileDiff, scope: DiffScope) => {
      scopeRef.current = scope;
      setDiffScope(scope);
      setCleanNotice(false);
      session.store.setState({ diff: file });
      reveal();
    },
    [session, reveal],
  );

  const applyLists = useCallback(
    (stagedList: FileDiff[], worktreeList: FileDiff[], hint?: DiffSyncHint) => {
      const stagedMap = new Map(stagedList.map((file) => [file.path, file]));
      const worktreeMap = new Map(worktreeList.map((file) => [file.path, file]));
      setPeers({ staged: stagedMap, worktree: worktreeMap });

      const active = session.store.getState().diff;
      if (!active) return;

      const preferred: DiffScope = hint && hint.path === active.path ? hint.preferredScope : scopeRef.current;
      const other: DiffScope = preferred === "staged" ? "worktree" : "staged";
      const pick = (scope: DiffScope) => (scope === "staged" ? stagedMap.get(active.path) : worktreeMap.get(active.path));

      const primaryMatch = pick(preferred);
      if (primaryMatch) {
        scopeRef.current = preferred;
        setDiffScope(preferred);
        setCleanNotice(false);
        if (
          primaryMatch.patch !== active.patch
          || primaryMatch.status !== active.status
          || primaryMatch.additions !== active.additions
          || primaryMatch.deletions !== active.deletions
        ) {
          session.store.setState({ diff: primaryMatch });
        }
        return;
      }

      const fallbackMatch = pick(other);
      if (fallbackMatch) {
        scopeRef.current = other;
        setDiffScope(other);
        setCleanNotice(false);
        session.store.setState({ diff: fallbackMatch });
        return;
      }

      // Only mark clean after an explicit mutation targeting this file so synthetic/offline diffs stay visible.
      if (hint && hint.path === active.path) {
        setCleanNotice(true);
      }
    },
    [session],
  );

  const syncFromLists = useCallback(
    (stagedList: FileDiff[], worktreeList: FileDiff[], hint?: DiffSyncHint) => {
      syncSeqRef.current += 1;
      mutationAbortRef.current?.abort();
      mutationAbortRef.current = null;
      applyLists(stagedList, worktreeList, hint);
    },
    [applyLists],
  );

  const afterDiffMutation = useCallback(
    async (path: string, preferredScope: DiffScope) => {
      mutationAbortRef.current?.abort();
      const ctrl = new AbortController();
      mutationAbortRef.current = ctrl;
      const seq = ++syncSeqRef.current;
      let rawStaged: FileDiff[];
      let rawWorktree: FileDiff[];
      try {
        [rawStaged, rawWorktree] = await Promise.all([
          session.api.diff("staged", ctrl.signal),
          session.api.diff("worktree", ctrl.signal),
        ]);
      } catch (failure) {
        if (
          ctrl.signal.aborted
          || seq !== syncSeqRef.current
          || (failure instanceof Error && failure.name === "AbortError")
        ) {
          return;
        }
        throw failure;
      }
      if (ctrl.signal.aborted || seq !== syncSeqRef.current) return;
      if (mutationAbortRef.current === ctrl) mutationAbortRef.current = null;
      const staged = checkoutChanges(rawStaged);
      const worktree = checkoutChanges(rawWorktree);
      applyLists(staged, worktree, { path, preferredScope });
      bumpSessionVersion(session);
    },
    [session, applyLists],
  );

  const selectScope = useCallback(
    (next: DiffScope) => {
      const active = session.store.getState().diff;
      scopeRef.current = next;
      setDiffScope(next);
      if (!active) return;
      const candidate = next === "staged" ? peers.staged.get(active.path) : peers.worktree.get(active.path);
      if (candidate) {
        setCleanNotice(false);
        session.store.setState({ diff: candidate });
      }
    },
    [session, peers],
  );

  const jumpToLine = useCallback(
    (path: string, line: number) => {
      let claimed = false;
      const targetJump = {
        line: Math.max(1, line),
        column: 1,
        claimFocus: () => {
          if (claimed) return false;
          claimed = true;
          return true;
        },
        revealEditor: () => narrow,
      };
      void session.open(path, true, targetJump);
    },
    [session, narrow],
  );

  const otherScopeAvailable = Boolean(
    diff && (diffScope === "worktree" ? peers.staged.has(diff.path) : peers.worktree.has(diff.path)),
  );

  return {
    diffScope,
    cleanNotice,
    mutating,
    otherScopeAvailable,
    runExclusive,
    openDiff,
    syncFromLists,
    afterDiffMutation,
    selectScope,
    jumpToLine,
  };
}
