import { Loader2, Square } from "lucide-react";
import type { PreviewTab } from "../../../api/types";
import { MOTION, useWaited } from "../../../lib/motion";
import { Button, IconButton } from "../../../ui/controls";

/** A load shorter than this draws nothing, so a quick page does not flash an indicator. */
export const LOADING_AFTER_MS = MOTION.wait;

const hostOf = (url: string) => {
  try {
    return new URL(url).host || url;
  } catch {
    return url;
  }
};

/** The page is still coming: a spinner, the address and Stop. */
export function LoadingBar({ tab, onStop }: { tab: PreviewTab; onStop(): void }) {
  const late = useWaited(tab.load === "loading", LOADING_AFTER_MS);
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
      <h2>{failure.url ? `Can’t reach ${hostOf(failure.url)}` : "Can’t load this page"}</h2>
      <p>{failure.reason}</p>
      {/* No address means the browser did not say which page failed, so there is nothing safe to retry. */}
      {failure.url ? <Button onClick={() => onReload(failure.url)}>Reload</Button> : null}
    </section>
  );
}
