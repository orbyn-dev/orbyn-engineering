import { Loader2, Square } from "lucide-react";
import { useEffect, useState } from "react";
import type { PreviewTab } from "../../../api/types";
import { Button, IconButton } from "../../../ui/controls";

/** A load shorter than this draws nothing, so a quick page does not flash an indicator. */
export const LOADING_AFTER_MS = 400;

const hostOf = (url: string) => {
  try {
    return new URL(url).host || url;
  } catch {
    return url;
  }
};

/** True once the page has been loading for `LOADING_AFTER_MS`; any end of the load puts it off. */
function useLoadingFor(loading: boolean) {
  const [late, setLate] = useState(false);
  useEffect(() => {
    if (!loading) {
      setLate(false);
      return;
    }
    const timer = setTimeout(() => setLate(true), LOADING_AFTER_MS);
    return () => clearTimeout(timer);
  }, [loading]);
  return loading && late;
}

/** The page is still coming: a spinner, the address and Stop. */
export function LoadingBar({ tab, onStop }: { tab: PreviewTab; onStop(): void }) {
  const late = useLoadingFor(tab.load === "loading");
  if (!late) return null;
  return (
    <div className="browser-load">
      <p role="status" aria-label="Loading">
        <Loader2 size={14} className="spin" aria-hidden />
        <span>Loading {hostOf(tab.url)}</span>
      </p>
      <IconButton label="Stop loading" onClick={onStop}>
        <Square size={12} aria-hidden />
      </IconButton>
    </div>
  );
}

/** The network refused the page: what was asked for, why, and Reload. */
export function LoadFailed({ tab, onReload }: { tab: PreviewTab; onReload(url: string): void }) {
  const failure = tab.load_error;
  if (tab.load !== "failed" || !failure) return null;
  return (
    <section className="browser-load-failed" aria-label="Page didn’t load">
      <h2>Can’t reach {hostOf(failure.url)}</h2>
      <p>{failure.reason}</p>
      <Button onClick={() => onReload(failure.url)}>Reload</Button>
    </section>
  );
}
