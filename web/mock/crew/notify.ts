// Round-16 QA mock for the two Crew notification POSTs outside the crew-notify-* fixtures:
// generic needs-you window claims and the daily digest claim. crew-notify-* keeps its own
// rows and answers in needsyou.ts; this handler only answers what that mock leaves null.
import type { AutopilotDigestClaim } from "../../src/generated/AutopilotDigestClaim.ts";
import type { NeedsYouNotified } from "../../src/generated/NeedsYouNotified.ts";
import type { NeedsYouRef } from "../../src/generated/NeedsYouRef.ts";
import type { MockResponse } from "../api.ts";
import type { createNeedsYouMock } from "../needsyou.ts";

export function createCrewNotifyMock(needsYou: ReturnType<typeof createNeedsYouMock>) {
  const announced = new Set<string>();
  const keyOf = (ref: NeedsYouRef) => ref.kind + ":" + ref.id;

  return {
    reset() {
      announced.clear();
    },

    handle(scenario: string, method: string, path: string, body?: unknown): MockResponse | null {
      if (path === "/api/crew/autopilot/digest/claim") {
        if (method !== "POST") return null;
        if (scenario === "crew-notify-missing") return { status: 404, body: { code: "not_found", message: "route" } };
        // The mock records no local-day send time, preference offset or claim row, so it never
        // claims a digest; false is the contract's honest "nothing to tell this window".
        const answer: AutopilotDigestClaim = { claimed: false };
        return { status: 200, body: answer };
      }
      if (path !== "/api/crew/needs-you/notify" || method !== "POST") return null;
      // crew-notify-* has its own rows and is answered by needsYouMock before this handler.
      if (!(scenario === "crew" || scenario.startsWith("crew-")) || scenario.startsWith("crew-notify-")) return null;
      const refs = (body as { items?: NeedsYouRef[] } | undefined)?.items ?? [];
      if (!Array.isArray(refs) || refs.length > 50 || refs.some((ref) => !ref || typeof ref.kind !== "string" || typeof ref.id !== "string")) {
        return { status: 400, body: { code: "invalid_input", message: "Tell at most 50 current needs-you item refs." } };
      }
      // Claim only refs that are current, undismissed, unanswered items of the same read, once per wait.
      const listed = needsYou.handle(scenario, "GET", "/api/crew/needs-you");
      const items = (listed?.body as { items?: unknown } | undefined)?.items;
      const current = Array.isArray(items) ? items as Array<{ kind: string; id: string }> : [];
      const claimed = refs.filter((ref) => current.some((item) => item.kind === ref.kind && item.id === ref.id) && !announced.has(keyOf(ref)));
      for (const ref of claimed) announced.add(keyOf(ref));
      const answer: NeedsYouNotified = { claimed };
      return { status: 200, body: answer };
    },
  };
}
