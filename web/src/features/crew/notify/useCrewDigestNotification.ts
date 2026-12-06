// KC10: the once-a-day Crew digest notification. The service decides everything about "once a day": this hook asks it for
// today's digest shortly after the shell mounts and every five minutes after that. A claimed digest is spent whether or not
// Thread notifications, the permission or the window's focus allow a card to be raised, so a claim is never retried. The hook
// never asks for the permission. It is mounted once by the shell and does nothing while the preference or Crew Preview is off.
import { useEffect } from "react";
import { request } from "../../../api/client";
import type { AutopilotDigest } from "../../../generated/AutopilotDigest";
import type { AutopilotDigestClaim } from "../../../generated/AutopilotDigestClaim";
import { navigate, type Route } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { useConnection } from "../../../product/state/connection";

/** The first claim waits a little after the shell mounts, as the other Crew notices do. */
export const CREW_DIGEST_FIRST_POLL_MS = 5_000;
/** How often the claim is asked again while the window stays open. */
export const CREW_DIGEST_POLL_MS = 5 * 60_000;

/**
 * The Autopilot digest has no live screen of its own yet (it is drawn only as a preview frame), so a click opens the
 * Crew home route. The first Crew tab is the home the route parser chooses when the address names none.
 */
const CREW_HOME: Route = { name: "crew", tab: "approvals" };

/** The card's body: one thing and one still open take the singular; every other count, zero included, the plural. */
export function digestBody(waited: number, stillOpen: number): string {
  return `${waited} ${waited === 1 ? "thing" : "things"} waited, ${stillOpen} ${stillOpen === 1 ? "is" : "are"} still open`;
}

export function useCrewDigestNotification(): void {
  const enabled = useUi((state) => state.crewNotifications);
  const dailyDigest = useUi((state) => state.crewNotificationTriggers.dailyDigest);
  // The app's own info read carries the flag; a screen of its own would add a preview request to every boot.
  const preview = useConnection((state) => state.crewPreview);
  useEffect(() => {
    if (!enabled || !dailyDigest || !preview) return;
    let stopped = false;
    let pollTimer: ReturnType<typeof setTimeout> | undefined;
    const abort = new AbortController();

    /** The card itself, only while the app is in the background and Thread notifications is on. */
    const raise = (digest: AutopilotDigest) => {
      const { threadNotifications } = useUi.getState();
      if (!threadNotifications) return;
      if (!(document.hidden || !document.hasFocus())) return;
      if (!("Notification" in window) || Notification.permission !== "granted") return;
      const card = new Notification("Crew digest", {
        body: digestBody(digest.waited, digest.still_open),
        tag: "crew-digest",
      });
      card.onclick = () => {
        window.focus();
        navigate(CREW_HOME);
        card.close();
      };
    };

    const poll = async () => {
      try {
        const answer = await request<AutopilotDigestClaim>(
          "POST",
          "/api/crew/autopilot/digest/claim",
          undefined,
          abort.signal,
        );
        // The service has used today's claim even when no card is raised; the next poll is a new ask, not a retry.
        if (!stopped && answer.claimed && answer.digest) raise(answer.digest);
      } catch {
        // A failed claim is ignored; the next poll tries again.
      }
      if (!stopped) pollTimer = setTimeout(() => void poll(), CREW_DIGEST_POLL_MS);
    };

    pollTimer = setTimeout(() => void poll(), CREW_DIGEST_FIRST_POLL_MS);
    return () => {
      stopped = true;
      abort.abort();
      if (pollTimer !== undefined) clearTimeout(pollTimer);
    };
  }, [enabled, dailyDigest, preview]);
}
