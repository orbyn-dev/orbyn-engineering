import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { BotSelectionView } from "../../../../generated/BotSelectionView";

export interface CrewSelectionState {
  views: Readonly<Record<string, BotSelectionView>>;
  efforts: Readonly<Record<string, string | null>>;
  touched: Readonly<Record<string, boolean>>;
  error: string;
  setError: React.Dispatch<React.SetStateAction<string>>;
  /** Forget a role's saved view and explicit effort (model/provider changed under it). */
  clearView: (id: string) => void;
  /** Record an explicit live effort pick; null means "provider default". */
  chooseEffort: (id: string, effortId: string | null) => void;
  /** Mark a role's v2 record as needing a save after a model/provider change. */
  markTouched: (id: string) => void;
  /** Drop an unaccepted explicit effort pick. */
  clearEffort: (id: string) => void;
  /** Replace one view only while the hook is still on the scope that saved it. */
  updateView: (expectedScope: string, id: string, view: BotSelectionView) => void;
  /** Whether the hook is still showing the given scope (guards late errors from an old scope). */
  isCurrentScope: (expectedScope: string) => boolean;
}

/**
 * Loads the saved v2 selection view + resolution for each role in a scope (a project id or
 * "global" for the default roster) and keeps the edit state for explicit picks. Roles without a
 * view or a reachable route keep the legacy picker; nothing is defaulted on their behalf.
 *
 * A scope or roster change clears the visible views immediately and ignores late answers from
 * the previous scope; clearing a view while its GET is in flight also keeps that answer out, so
 * an old scope/model can never be used to build a write for the new one.
 */
export function useCrewSelection(
  scope: string,
  roleIdsKey: string,
  load: (id: string) => Promise<BotSelectionView>,
): CrewSelectionState {
  const loadKey = `${scope}\u0000${roleIdsKey}`;
  const [views, setViews] = useState<Record<string, BotSelectionView>>({});
  const [efforts, setEfforts] = useState<Record<string, string | null>>({});
  const [touched, setTouched] = useState<Record<string, boolean>>({});
  const [error, setError] = useState("");
  const [loadedScope, setLoadedScope] = useState("");
  const lastScopeRef = useRef<string | null>(null);
  const loadRef = useRef(load);
  loadRef.current = load;
  const scopeRef = useRef(scope);
  scopeRef.current = scope;
  const generationRef = useRef(0);
  const invalidatedRef = useRef<Set<string>>(new Set());

  useEffect(() => {
    const generation = ++generationRef.current;
    let cancelled = false;
    const ids = roleIdsKey ? roleIdsKey.split(",") : [];
    const scopeChanged = lastScopeRef.current !== scope;
    lastScopeRef.current = scope;
    if (scopeChanged) {
      invalidatedRef.current = new Set();
      setViews({});
      setEfforts({});
      setTouched({});
      setError("");
    }
    setLoadedScope(scope);
    void Promise.all(
      ids.map(async (id) => {
        try {
          return [id, await loadRef.current(id)] as const;
        } catch {
          return null;
        }
      }),
    ).then((entries) => {
      if (cancelled || generationRef.current !== generation) return;
      const next: Record<string, BotSelectionView> = {};
      for (const entry of entries) {
        if (entry && !invalidatedRef.current.has(entry[0])) next[entry[0]] = entry[1];
      }
      // A scope change replaces the views; a roster change within the same scope keeps the
      // existing views and edits and merges the newly loaded ones.
      setViews((current) => (scopeChanged ? next : { ...current, ...next }));
    });
    return () => {
      cancelled = true;
    };
  }, [scope, roleIdsKey, loadKey]);

  const clearView = useCallback((id: string) => {
    invalidatedRef.current.add(id);
    setViews((current) => {
      if (!(id in current)) return current;
      const next = { ...current };
      delete next[id];
      return next;
    });
    setEfforts((current) => {
      if (!(id in current)) return current;
      const next = { ...current };
      delete next[id];
      return next;
    });
  }, []);

  const chooseEffort = useCallback((id: string, effortId: string | null) => {
    setEfforts((current) => ({ ...current, [id]: effortId }));
    setTouched((current) => ({ ...current, [id]: true }));
  }, []);

  const markTouched = useCallback((id: string) => {
    setTouched((current) => ({ ...current, [id]: true }));
  }, []);

  const clearEffort = useCallback((id: string) => {
    setEfforts((current) => {
      if (!(id in current)) return current;
      const next = { ...current };
      delete next[id];
      return next;
    });
  }, []);

  const updateView = useCallback((expectedScope: string, id: string, view: BotSelectionView) => {
    if (scopeRef.current !== expectedScope) return;
    invalidatedRef.current.delete(id);
    setViews((current) => ({ ...current, [id]: view }));
  }, []);

  const isCurrentScope = useCallback(
    (expectedScope: string) => scopeRef.current === expectedScope,
    [],
  );

  const current = loadedScope === scope;
  return useMemo(
    () => ({
      views: current ? views : {},
      efforts: current ? efforts : {},
      touched: current ? touched : {},
      error: current ? error : "",
      setError,
      clearView,
      chooseEffort,
      markTouched,
      clearEffort,
      updateView,
      isCurrentScope,
    }),
    [current, views, efforts, touched, error, clearView, chooseEffort, markTouched, clearEffort, updateView, isCurrentScope],
  );
}