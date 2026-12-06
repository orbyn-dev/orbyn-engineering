import { act, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { AutopilotDigest } from "../../../generated/AutopilotDigest";
import type { AutopilotDigestClaim } from "../../../generated/AutopilotDigestClaim";
import { useConnection } from "../../../product/state/connection";
import { useUi, type CrewNotificationTriggers } from "../../../product/state/ui";
import {
  CREW_DIGEST_FIRST_POLL_MS,
  CREW_DIGEST_POLL_MS,
  useCrewDigestNotification,
} from "./useCrewDigestNotification";

const CLAIM_PATH = "/api/crew/autopilot/digest/claim";

function Probe() {
  useCrewDigestNotification();
  return null;
}

/** The system notification the hook makes: the title, the options and the click it installs. */
class SentNotification {
  static permission: NotificationPermission = "granted";
  onclick: (() => void) | null = null;
  readonly close = vi.fn();
  constructor(readonly title: string, readonly options?: { body?: string; tag?: string }) {
    sent.push(this);
  }
}

const digest = (waited: number, stillOpen: number): AutopilotDigest => ({
  since_unix: 0,
  until_unix: 0,
  merged: [],
  merged_count: 0,
  reverted: [],
  reverted_count: 0,
  waiting_review: 0,
  overdue: 0,
  needs_person: 0,
  denied: 0,
  tripwires: 0,
  waited,
  still_open: stillOpen,
  quiet: false,
});

const claimed = (waited: number, stillOpen: number): AutopilotDigestClaim => ({
  claimed: true,
  digest: digest(waited, stillOpen),
});

/** One answer the claim route gives; the last answer repeats until the test changes them. */
type Reply = AutopilotDigestClaim | "fail";

const ALL_TRIGGERS: CrewNotificationTriggers = {
  questions: true,
  approvals: true,
  blockedMerges: true,
  failingWatch: true,
  dailyDigest: true,
};

let sent: SentNotification[] = [];
let replies: Reply[] = [];
let claimCalls: RequestInit[] = [];

beforeEach(() => {
  vi.useFakeTimers();
  sent = [];
  replies = [];
  claimCalls = [];
  SentNotification.permission = "granted";
  useUi.setState({
    toasts: [],
    crewNotifications: true,
    threadNotifications: true,
    crewNotificationTriggers: { ...ALL_TRIGGERS },
  });
  // The app's own info read says Crew Preview is on; the hook adds no preview request of its own.
  useConnection.setState({ crewPreview: true });
  vi.stubGlobal("Notification", SentNotification);
  vi.spyOn(document, "hasFocus").mockReturnValue(false);
  window.location.hash = "";
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      if (String(input) !== CLAIM_PATH || (init?.method ?? "GET") !== "POST") {
        return new Response(null, { status: 404 });
      }
      claimCalls.push(init ?? {});
      const reply = replies.length > 1 ? replies.shift() : replies[0];
      if (reply === "fail") throw new Error("The service did not answer.");
      return new Response(JSON.stringify(reply ?? { claimed: false }), { status: 200 });
    }),
  );
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

/** Settles the claim and state updates a timer callback starts. */
const flush = () =>
  act(async () => {
    for (let step = 0; step < 10; step += 1) await Promise.resolve();
  });

/** Advances fake time and lets the request it starts finish. */
const advance = async (ms: number) => {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(ms);
  });
  await flush();
};

async function open() {
  render(<Probe />);
  await flush();
}

const CASES: [number, number, string][] = [
  [3, 2, "3 things waited, 2 are still open"],
  [1, 1, "1 thing waited, 1 is still open"],
  [0, 0, "0 things waited, 0 are still open"],
];

describe("Crew digest notification", () => {
  it.each(CASES)("claims once at the first poll and raises the card for (%i waited, %i still open)", async (waited, stillOpen, body) => {
    replies = [claimed(waited, stillOpen)];
    await open();
    expect(claimCalls).toHaveLength(0);
    await advance(CREW_DIGEST_FIRST_POLL_MS);
    expect(claimCalls).toHaveLength(1);
    expect(sent).toHaveLength(1);
    expect(sent[0]?.title).toBe("Crew digest");
    expect(sent[0]?.options?.body).toBe(body);
    expect(sent[0]?.options?.tag).toBe("crew-digest");
  });

  it("raises nothing for an unclaimed day and asks again at the next interval", async () => {
    replies = [{ claimed: false }];
    await open();
    await advance(CREW_DIGEST_FIRST_POLL_MS);
    expect(claimCalls).toHaveLength(1);
    expect(sent).toHaveLength(0);

    await advance(CREW_DIGEST_POLL_MS);
    expect(claimCalls).toHaveLength(2);
    expect(sent).toHaveLength(0);
  });

  it("ignores a failed claim and asks again at the next interval", async () => {
    replies = ["fail", claimed(1, 0)];
    await open();
    await advance(CREW_DIGEST_FIRST_POLL_MS);
    expect(claimCalls).toHaveLength(1);
    expect(sent).toHaveLength(0);

    await advance(CREW_DIGEST_POLL_MS);
    expect(claimCalls).toHaveLength(2);
    expect(sent).toHaveLength(1);
    expect(sent[0]?.options?.body).toBe("1 thing waited, 0 are still open");
  });

  it("still claims when Thread notifications is off, and raises no card", async () => {
    useUi.setState({ threadNotifications: false });
    replies = [claimed(3, 2)];
    await open();
    await advance(CREW_DIGEST_FIRST_POLL_MS);
    expect(claimCalls).toHaveLength(1);
    expect(sent).toHaveLength(0);
  });

  it("still claims when the window is focused, and raises no card", async () => {
    vi.mocked(document.hasFocus).mockReturnValue(true);
    replies = [claimed(3, 2)];
    await open();
    await advance(CREW_DIGEST_FIRST_POLL_MS);
    expect(claimCalls).toHaveLength(1);
    expect(sent).toHaveLength(0);
  });

  it("raises no card when the permission is not granted, but the claim is still made", async () => {
    SentNotification.permission = "denied";
    replies = [claimed(3, 2)];
    await open();
    await advance(CREW_DIGEST_FIRST_POLL_MS);
    expect(claimCalls).toHaveLength(1);
    expect(sent).toHaveLength(0);
  });

  it("stops polling when it unmounts", async () => {
    replies = [{ claimed: false }];
    const view = render(<Probe />);
    await flush();
    await advance(CREW_DIGEST_FIRST_POLL_MS);
    expect(claimCalls).toHaveLength(1);

    view.unmount();
    await flush();
    await advance(CREW_DIGEST_POLL_MS * 3);
    expect(claimCalls).toHaveLength(1);
  });

  it("focuses the window and opens the Crew home route when the card is clicked", async () => {
    replies = [claimed(3, 2)];
    await open();
    await advance(CREW_DIGEST_FIRST_POLL_MS);
    const focus = vi.spyOn(window, "focus").mockImplementation(() => undefined);
    await act(async () => sent[0]?.onclick?.());
    expect(focus).toHaveBeenCalled();
    expect(window.location.hash).toBe("#/crew/approvals");
    expect(sent[0]?.close).toHaveBeenCalled();
  });

  it("does nothing while the Crew notifications preference is off", async () => {
    useUi.setState({ crewNotifications: false });
    await open();
    await advance(CREW_DIGEST_FIRST_POLL_MS + CREW_DIGEST_POLL_MS * 2);
    expect(claimCalls).toHaveLength(0);
    expect(sent).toHaveLength(0);
  });

  it("does nothing while Crew Preview is off", async () => {
    useConnection.setState({ crewPreview: false });
    await open();
    await advance(CREW_DIGEST_FIRST_POLL_MS + CREW_DIGEST_POLL_MS * 2);
    expect(claimCalls).toHaveLength(0);
    expect(sent).toHaveLength(0);
  });

  it("skips POST /api/crew/autopilot/digest/claim while dailyDigest trigger is off, and claims once re-enabled", async () => {
    useUi.setState({ crewNotificationTriggers: { ...ALL_TRIGGERS, dailyDigest: false } });
    replies = [claimed(2, 1)];
    await open();
    await advance(CREW_DIGEST_FIRST_POLL_MS + CREW_DIGEST_POLL_MS * 2);
    expect(claimCalls).toHaveLength(0);
    expect(sent).toHaveLength(0);

    await act(async () => {
      useUi.setState({ crewNotificationTriggers: { ...ALL_TRIGGERS, dailyDigest: true } });
    });
    await flush();
    await advance(CREW_DIGEST_FIRST_POLL_MS);
    expect(claimCalls).toHaveLength(1);
    expect(sent).toHaveLength(1);
    expect(sent[0]?.title).toBe("Crew digest");
    expect(sent[0]?.options?.body).toBe("2 things waited, 1 is still open");
  });
});
