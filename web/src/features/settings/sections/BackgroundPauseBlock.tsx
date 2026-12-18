import { Info } from "lucide-react";
import { useEffect, useState } from "react";
import { inDesktopApp, readShellStatus } from "../../../api/shell";
import type { BackgroundPause } from "../../../generated/BackgroundPause";
import type { BackgroundPauseRule } from "../../../generated/BackgroundPauseRule";
import type { ShellStatus } from "../../../generated/ShellStatus";

/** How often General reads the shell again while it is open. */
export const BACKGROUND_PAUSE_POLL_MS = 15_000;

/** Concise cadence and pause summary shown on the Activity profile row. */
export const ACTIVITY_PROFILE_DESCRIPTION =
  "Saver waits 3× longer, Performance half as long (min 1 min). Pauses on screen lock, and on battery or Low Power Mode in Saver.";

const PAUSED_TEXT: Record<BackgroundPauseRule, string> = {
  screen_locked: "Background work is paused: the screen is locked. It resumes when you unlock.",
  on_battery: "Background work is paused: the computer is on battery power. It resumes when it is plugged in.",
  low_power: "Background work is paused: Low Power Mode is on. It resumes when you turn it off.",
};

export interface BackgroundPauseState {
  background: BackgroundPause | null;
  attached: boolean;
}

/** Reads the shell's background state on mount, when the window regains focus, and every 15 seconds while visible. A failed read keeps the last answer. */
export function useBackgroundPause(): BackgroundPauseState {
  const [status, setStatus] = useState<ShellStatus | null>(null);
  useEffect(() => {
    const controller = new AbortController();
    let live = true;
    let inFlight = false;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const schedule = () => {
      clearTimeout(timer);
      if (!live || document.hidden) return;
      timer = setTimeout(() => { void read(); }, BACKGROUND_PAUSE_POLL_MS);
    };
    const read = () => {
      if (!live || document.hidden || inFlight) return;
      inFlight = true;
      void readShellStatus(controller.signal)
        .then(
          (next) => {
            if (live) setStatus(next);
          },
          () => undefined,
        )
        .finally(() => {
          inFlight = false;
          schedule();
        });
    };
    const onVisibility = () => {
      if (document.hidden) {
        clearTimeout(timer);
        timer = undefined;
      } else {
        read();
      }
    };
    read();
    window.addEventListener("focus", read);
    document.addEventListener("visibilitychange", onVisibility);
    return () => {
      live = false;
      controller.abort();
      clearTimeout(timer);
      window.removeEventListener("focus", read);
      document.removeEventListener("visibilitychange", onVisibility);
    };
  }, []);
  return {
    background: status?.background ?? null,
    attached: status === null ? inDesktopApp() : status.attached && inDesktopApp(),
  };
}

/** The one-line state at the top of General while a rule pauses background work. */
export function BackgroundPauseStatus({ state }: { state: BackgroundPauseState }) {
  const { background, attached } = state;
  if (!attached || !background?.paused || !background.rule) return null;
  return (
    <p className="banner" role="status">
      <Info size={13} aria-hidden />
      {PAUSED_TEXT[background.rule]}
    </p>
  );
}
