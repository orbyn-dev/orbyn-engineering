import { useEffect, useState } from "react";
import type { UsageScanProgress } from "../../api/types";
import { followTopic } from "../../api/streamHub";
import { api } from "./api";

/** How often the scan is asked how far it has got while the shared stream is not live. */
export const USAGE_SCAN_POLL_MS = 500;

/** The window stream topic of the scan progress: the `GET /api/usage/scan` answer, pushed on each change. */
export const USAGE_SCAN_TOPIC = "usage-scan";

export interface ScanProgress {
  done: number;
  total: number;
}

const isScan = (value: unknown): value is UsageScanProgress => {
  if (typeof value !== "object" || value === null) return false;
  const scan = value as { running?: unknown; engines?: unknown };
  return typeof scan.running === "boolean"
    && Array.isArray(scan.engines)
    && scan.engines.every((engine) => typeof engine === "object" && engine !== null
      && typeof (engine as { files_done?: unknown }).files_done === "number"
      && typeof (engine as { files_total?: unknown }).files_total === "number");
};

const progressOf = (scan: UsageScanProgress): ScanProgress | null => {
  const total = scan.engines.reduce((sum, engine) => sum + engine.files_total, 0);
  const done = scan.engines.reduce((sum, engine) => sum + engine.files_done, 0);
  return scan.running && total > 0 ? { done: Math.min(done, total), total } : null;
};

/**
 * How far the history scan has got, asked while `active` (usage-env-scanning). Null when no scan is running,
 * when the files are not counted yet, or when the answer cannot be read: the page then keeps the line it has.
 * The window's shared stream pushes the progress on each change. When it is not live (an older service, or
 * a stream that is down) the same read is polled, one at a time, so a slow service is never asked twice at once.
 */
export function useUsageScan(active: boolean): ScanProgress | null {
  const [progress, setProgress] = useState<ScanProgress | null>(null);
  const [live, setLive] = useState(false);

  useEffect(() => {
    if (!active) {
      setLive(false);
      return;
    }
    let stopped = false;
    const stop = followTopic(
      USAGE_SCAN_TOPIC,
      {
        frames: (events) => {
          if (stopped) return;
          events.forEach((event) => {
            if (isScan(event)) setProgress(progressOf(event));
          });
        },
        status: (status) => {
          if (!stopped) setLive(status === "live");
        },
        closed: () => {
          if (!stopped) setLive(false);
        },
        resync: () => {
          if (!stopped) setLive(false);
        },
      },
      () => () => undefined,
    );
    return () => {
      stopped = true;
      stop();
    };
  }, [active]);

  useEffect(() => {
    if (!active) {
      setProgress(null);
      return;
    }
    if (live) return;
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
        setProgress(progressOf(scan));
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
  }, [active, live]);
  return active ? progress : null;
}
