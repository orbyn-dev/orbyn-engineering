import { useEffect, useState } from "react";
import { api } from "../../../../api/client";
import type { FileDiff } from "../../../../generated/FileDiff";
import { changedFileRowsOf, type ChangedFileRow } from "./deliverablesModel";

export interface ChangedFilesState {
  status: "loading" | "ready" | "error";
  files: readonly ChangedFileRow[];
  /** True when some attempts' changed files were readable and at least one was not. */
  partial: boolean;
  message: string | null;
}

/**
 * Reads observed changed files for a task from its attempts' worker-thread diffs (the same
 * observed changes the present route accepts). A failed read stays unavailable; nothing is
 * inferred from the write scope or the brief.
 */
export function useTaskChangedFiles(threadsKey: string): ChangedFilesState {
  const ids = threadsKey ? threadsKey.split("|") : [];
  const [state, setState] = useState<ChangedFilesState>(() => ({
    status: ids.length === 0 ? "ready" : "loading", files: [], partial: false, message: null,
  }));
  useEffect(() => {
    const threads = threadsKey ? threadsKey.split("|") : [];
    if (threads.length === 0) {
      setState({ status: "ready", files: [], partial: false, message: null });
      return;
    }
    const controller = new AbortController();
    let cancelled = false;
    setState({ status: "loading", files: [], partial: false, message: null });
    void (async () => {
      const results = await Promise.all(threads.map(async (threadId) => {
        try {
          return { ok: true as const, files: await api.diff(threadId, controller.signal) };
        } catch (failure) {
          return {
            ok: false as const,
            message: failure instanceof Error && failure.message ? failure.message : "Changed files unavailable.",
          };
        }
      }));
      if (cancelled || controller.signal.aborted) return;
      const merged = new Map<string, FileDiff>();
      let failed = 0;
      let firstError: string | null = null;
      for (const result of results) {
        if (!result.ok) {
          failed += 1;
          firstError = firstError ?? result.message;
          continue;
        }
        for (const file of result.files) {
          if (!merged.has(file.path)) merged.set(file.path, file);
        }
      }
      if (failed === results.length) {
        setState({ status: "error", files: [], partial: false, message: firstError ?? "Changed files unavailable." });
        return;
      }
      setState({
        status: "ready",
        files: changedFileRowsOf([...merged.values()]),
        partial: failed > 0,
        message: failed > 0 ? "Some attempts' changed files are unavailable." : null,
      });
    })();
    return () => {
      cancelled = true;
      controller.abort();
    };
  }, [threadsKey]);
  return state;
}
