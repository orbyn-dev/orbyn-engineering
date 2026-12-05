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
    const abort = new AbortController();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const ask = async () => {
      try {
        const scan = await api.usageScan(abort.signal);
        if (abort.signal.aborted) return;
        const total = scan.engines.reduce((sum, engine) => sum + engine.files_total, 0);
        const done = scan.engines.reduce((sum, engine) => sum + engine.files_done, 0);
        setProgress(scan.running && total > 0 ? { done: Math.min(done, total), total } : null);
      } catch {
        if (abort.signal.aborted) return;
        setProgress(null);
      }
      timer = setTimeout(() => void ask(), USAGE_SCAN_POLL_MS);
    };
    void ask();
    return () => {
      abort.abort();
      if (timer) clearTimeout(timer);
    };
  }, [active]);
  return active ? progress : null;
}
