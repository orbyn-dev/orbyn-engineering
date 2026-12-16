import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { BotSelectionView } from "../../../../generated/BotSelectionView";

export interface CrewSelectionState {
  views: Readonly<Record<string, BotSelectionView>>;
  setViews: React.Dispatch<React.SetStateAction<Record<string, BotSelectionView>>>;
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
}

/**
 * Loads the saved v2 selection view + resolution for each role in a scope (a project id or
 * "global" for the default roster) and keeps the edit state for explicit picks. Roles without a
 * view or a reachable route keep the legacy picker; nothing is defaulted on their behalf.
 */
export function useCrewSelection(
  scope: string,
  roleIdsKey: string,
  load: (id: string) => Promise<BotSelectionView>,
): CrewSelectionState {
  const [views, setViews] = useState<Record<string, BotSelectionView>>({});
  const [efforts, setEfforts] = useState<Record<string, string | null>>({});
  const [touched, setTouched] = useState<Record<string, boolean>>({});
  const [error, setError] = useState("");
  const loadRef = useRef(load);
  loadRef.current = load;

  useEffect(() => {
    let cancelled = false;
    const ids = roleIdsKey ? roleIdsKey.split(",") : [];
    setEfforts({});
    setTouched({});
    setError("");
    void Promise.all(
      ids.map(async (id) => {
        try {
          return [id, await loadRef.current(id)] as const;
        } catch {
          return null;
        }
      }),
    ).then((entries) => {
      if (cancelled) return;
      const next: Record<string, BotSelectionView> = {};
      for (const entry of entries) if (entry) next[entry[0]] = entry[1];
      setViews(next);
    });
    return () => {
      cancelled = true;
    };
  }, [scope, roleIdsKey]);

  const clearView = useCallback((id: string) => {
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

  return useMemo(
    () => ({ views, setViews, efforts, touched, error, setError, clearView, chooseEffort, markTouched, clearEffort }),
    [views, setViews, efforts, touched, error, clearView, chooseEffort, markTouched, clearEffort],
  );
}