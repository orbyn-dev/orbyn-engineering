import { useEffect, useState } from "react";
import { api } from "./api";

/** How often the scan is asked how far it has got, while a read is pending. */
export const USAGE_SCAN_POLL_MS = 500;

export interface ScanProgress {
  done: number;
  total: number;
}

/**
 * How far the history scan has got, asked while `active` (usage-env-scanning). Null when no scan is running,
 * when the files are not counted yet, or when the answer cannot be read: the page then keeps the line it has.
 * Each answer is asked for after the last one came back, so a slow service is never asked twice at once.
 */
export function useUsageScan(active: boolean): ScanProgress | null {
  const [progress, setProgress] = useState<ScanProgress | null>(null);
  useEffect(() => {
    if (!active) {
      setProgress(null);
      return;
    }
    let cancelled = false;
    const abort = new AbortController();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const schedule = () => {
      if (cancelled || abort.signal.aborted) return;
      if (typeof document !== "undefined" && document.hidden) return;
      timer = setTimeout(() => {
        timer = undefined;
        void ask();
      }, USAGE_SCAN_POLL_MS);
    };
    const ask = async () => {
      if (cancelled || abort.signal.aborted) return;
      if (typeof document !== "undefined" && document.hidden) return;
      try {
        const scan = await api.usageScan(abort.signal);
        if (cancelled || abort.signal.aborted) return;
        const total = scan.engines.reduce((sum, engine) => sum + engine.files_total, 0);
        const done = scan.engines.reduce((sum, engine) => sum + engine.files_done, 0);
        setProgress(scan.running && total > 0 ? { done: Math.min(done, total), total } : null);
      } catch {
        if (cancelled || abort.signal.aborted) return;
        setProgress(null);
      }
      schedule();
    };
    const onVisibilityChange = () => {
      if (cancelled || abort.signal.aborted) return;
      if (document.hidden) {
        if (timer !== undefined) {
          clearTimeout(timer);
          timer = undefined;
        }
      } else if (timer === undefined) {
        void ask();
      }
    };
    if (typeof document !== "undefined") {
      document.addEventListener("visibilitychange", onVisibilityChange);
    }
    void ask();
    return () => {
      cancelled = true;
      abort.abort();
      if (timer !== undefined) {
        clearTimeout(timer);
        timer = undefined;
      }
      if (typeof document !== "undefined") {
        document.removeEventListener("visibilitychange", onVisibilityChange);
      }
    };
  }, [active]);
  return active ? progress : null;
}
