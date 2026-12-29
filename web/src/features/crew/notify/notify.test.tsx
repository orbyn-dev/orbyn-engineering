import { act, render } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { NeedsYouItem } from "../../../generated/NeedsYouItem";
import type { NeedsYouKind } from "../../../generated/NeedsYouKind";
import type { NeedsYouRef } from "../../../generated/NeedsYouRef";
import { useConnection } from "../../../product/state/connection";
import { useUi, type CrewNotificationTriggers } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { fetchNeedsYouList, invalidateNeedsYouSnapshot, resetPollCoordinator } from "../needsyou/poll/coordinator";
import { useNeedsYou } from "../needsyou/useNeedsYou";
import { isNeedsYouTriggerEnabled } from "./triggers";
import { advance, flush, SentNotification } from "./test-support";
import { CREW_NOTIFY_FIRST_POLL_MS, CREW_NOTIFY_POLL_MS, CREW_NOTIFY_WINDOW_MS, useCrewNotifications } from "./useCrewNotifications";

function Probe() {
  useCrewNotifications();
  return null;
}

function NeedsYouMount() {
  useNeedsYou(null);
  return null;
}

function ProbeWithNeedsYou({ showNeedsYou = true }: { showNeedsYou?: boolean }) {
  useCrewNotifications();
  return showNeedsYou ? <NeedsYouMount /> : null;
}

function setVisibility(state: DocumentVisibilityState): void {
  Object.defineProperty(document, "visibilityState", {
    configurable: true,
    get: () => state,
  });
}

const ALL_TRIGGERS: CrewNotificationTriggers = {
  questions: true,
  approvals: true,
  blockedMerges: true,
  failingWatch: true,
  dailyDigest: true,
};

const NO_TRIGGERS: CrewNotificationTriggers = {
  questions: false,
  approvals: false,
  blockedMerges: false,
  failingWatch: false,
  dailyDigest: false,
};

const sent = SentNotification.sent;
let mock: MockApi;

beforeEach(() => {
  vi.useFakeTimers();
  resetPollCoordinator();
  setVisibility("visible");
  mock = installMockFetch();
  sent.length = 0;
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
});

afterEach(() => {
  resetPollCoordinator();
  setVisibility("visible");
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

async function open(scenario: string) {
  mock.reset(scenario as Parameters<MockApi["reset"]>[0]);
  render(<Probe />);
  await flush();
}

const calls = (path: string, method: string) =>
  vi.mocked(fetch).mock.calls.filter(([url, init]) => String(url) === path && (init?.method ?? "GET") === method);
const needsYouReads = () => calls("/api/crew/needs-you", "GET");
const notifyPosts = () => calls("/api/crew/needs-you/notify", "POST");
const posted = (call: [RequestInfo | URL, RequestInit?] | undefined) => JSON.parse(String(call?.[1]?.body)) as { items: { kind: string; id: string }[] };

describe("Crew device notifications", () => {
  it("offers a new question once after the window and raises one card with its text", async () => {
    await open("crew-notify-one");
    await advance(CREW_NOTIFY_FIRST_POLL_MS);
    expect(notifyPosts()).toHaveLength(0);
    expect(sent).toHaveLength(0);

    await advance(CREW_NOTIFY_WINDOW_MS);
    expect(notifyPosts()).toHaveLength(1);
    expect(posted(notifyPosts()[0])).toEqual({ items: [{ kind: "task_needs_person", id: "task-q1" }] });
    expect(sent).toHaveLength(1);
    expect(sent[0]?.title).toBe("Asked you a question");
    expect(sent[0]?.options?.body).toBe("Which target wins when both next and returnTo are set?");
    expect(sent[0]?.options?.tag).toBe("orbyn-crew:task_needs_person:task-q1");

    const focus = vi.spyOn(window, "focus").mockImplementation(() => undefined);
    await act(async () => sent[0]?.onclick?.());
    expect(focus).toHaveBeenCalled();
    expect(window.location.hash).toBe("#/crew/inbox");
    expect(sent[0]?.close).toHaveBeenCalled();
  });

  it("does not claim an answered question still inside the delivery window", async () => {
    await open("crew-notify-one");
    await advance(CREW_NOTIFY_FIRST_POLL_MS);
    vi.mocked(fetch).mockResolvedValueOnce(Response.json({ items: [], count: 0 }));
    await fetchNeedsYouList(undefined, { force: true });
    await advance(CREW_NOTIFY_WINDOW_MS);
    expect(notifyPosts()).toHaveLength(0);
    expect(sent).toHaveLength(0);
  });

  it("does not announce an old wait when its delivery claim returns after a replacement", async () => {
    await open("crew-notify-one");
    await advance(CREW_NOTIFY_FIRST_POLL_MS);
    let release!: (response: Response) => void;
    vi.mocked(fetch).mockImplementationOnce(() => new Promise<Response>((resolve) => { release = resolve; }));
    await advance(CREW_NOTIFY_WINDOW_MS);
    expect(notifyPosts()).toHaveLength(1);
    const ref = posted(notifyPosts()[0]).items[0]!;
    const next = { ...ref, since: "2026-12-20T12:30:00Z", question: "Follow-up question?" };
    vi.mocked(fetch).mockResolvedValueOnce(Response.json({ items: [next], count: 1 }));
    await fetchNeedsYouList(undefined, { force: true });
    release(Response.json({ claimed: [ref] }));
    await flush();
    expect(sent).toHaveLength(0);
    vi.mocked(fetch).mockResolvedValueOnce(Response.json({ claimed: [ref] }));
    await advance(CREW_NOTIFY_WINDOW_MS);
    expect(sent.map(card => card.options?.body)).toEqual(["Follow-up question?"]);
    expect(notifyPosts()).toHaveLength(2);
  });

  it("does not replace the current wait with a late, invalidated poll", async () => {
    await open("crew-notify-one");
    let release!: (response: Response) => void;
    vi.mocked(fetch).mockImplementationOnce(() => new Promise<Response>((resolve) => { release = resolve; }));
    await advance(CREW_NOTIFY_FIRST_POLL_MS);
    expect(needsYouReads()).toHaveLength(1);
    invalidateNeedsYouSnapshot();
    await fetchNeedsYouList();
    release(Response.json({ items: [], count: 0 }));
    await flush();
    await advance(CREW_NOTIFY_WINDOW_MS);
    expect(notifyPosts()).toHaveLength(1);
    expect(posted(notifyPosts()[0])).toEqual({ items: [{ kind: "task_needs_person", id: "task-q1" }] });
    expect(sent).toHaveLength(1);
  });

  it("raises ONE grouped card for five items that arrive together", async () => {
    await open("crew-notify-five");
    await advance(CREW_NOTIFY_FIRST_POLL_MS);
    await advance(CREW_NOTIFY_WINDOW_MS);
    expect(notifyPosts()).toHaveLength(1);
    expect(posted(notifyPosts()[0]).items).toHaveLength(5);
    expect(sent).toHaveLength(1);
    expect(sent[0]?.title).toBe("Crew: 5 things need you");
    expect(sent[0]?.options?.body).toBe("2 questions · 1 merge · 1 review · 1 watch");
    expect(sent[0]?.options?.tag).toBe("orbyn-crew");
  });

  it("raises two single cards for two items", async () => {
    await open("crew-notify-two");
    await advance(CREW_NOTIFY_FIRST_POLL_MS);
    await advance(CREW_NOTIFY_WINDOW_MS);
    expect(sent.map((one) => one.title)).toEqual(["Could not start", "Stopped"]);
    expect(sent.map((one) => one.options?.tag)).toEqual(["orbyn-crew:could_not_start:task-refused", "orbyn-crew:tripwire_stop:task-stopped"]);
  });

  // kc10-notify-approval and kc10-notify-task-lost: one single card each, in the item's own words, tagged by its kind and id.
  it("raises a single card for a command that waits for approval", async () => {
    await open("crew-notify-approval");
    await advance(CREW_NOTIFY_FIRST_POLL_MS);
    await advance(CREW_NOTIFY_WINDOW_MS);
    expect(sent.map((one) => one.title)).toEqual(["A command waits for your approval"]);
    expect(sent[0]?.options?.body).toBe("A command waits for your approval.");
    expect(sent[0]?.options?.tag).toBe("orbyn-crew:command_approval:hold-1");
  });

  it("raises a single card for a task whose worker stopped twice", async () => {
    await open("crew-notify-task-lost");
    await advance(CREW_NOTIFY_FIRST_POLL_MS);
    await advance(CREW_NOTIFY_WINDOW_MS);
    expect(sent.map((one) => one.title)).toEqual(["Stopped: its worker stopped twice"]);
    expect(sent[0]?.options?.body).toBe("The worker stopped twice.");
    expect(sent[0]?.options?.tag).toBe("orbyn-crew:worker_stopped_twice:task-lost");
  });

  it("raises only the claimed items when another window already has some", async () => {
    await open("crew-notify-claimed");
    await advance(CREW_NOTIFY_FIRST_POLL_MS);
    await advance(CREW_NOTIFY_WINDOW_MS);
    expect(posted(notifyPosts()[0]).items).toHaveLength(2);
    expect(sent).toHaveLength(1);
    expect(sent[0]?.title).toBe("Asked you a question");
    expect(sent[0]?.options?.body).toBe("Which target wins when both next and returnTo are set?");
  });

  it("does not offer an item again on a later poll in the same wait", async () => {
    await open("crew-notify-one");
    await advance(CREW_NOTIFY_FIRST_POLL_MS);
    await advance(CREW_NOTIFY_WINDOW_MS);
    expect(notifyPosts()).toHaveLength(1);
    expect(sent).toHaveLength(1);

    // The next poll reads the same item again, still at the same wait.
    await advance(30_000);
    await advance(CREW_NOTIFY_WINDOW_MS);
    expect(needsYouReads()).toHaveLength(2);
    expect(notifyPosts()).toHaveLength(1);
    expect(sent).toHaveLength(1);
  });

  it("asks nothing while the Crew notifications preference is off", async () => {
    useUi.setState({ crewNotifications: false });
    await open("crew-notify-one");
    await advance(60_000);
    expect(calls("/api/crew/preview", "GET")).toHaveLength(0);
    expect(needsYouReads()).toHaveLength(0);
    expect(notifyPosts()).toHaveLength(0);
    expect(sent).toHaveLength(0);
  });

  it("still tells the service when the permission is denied, and raises no card", async () => {
    SentNotification.permission = "denied";
    await open("crew-notify-one");
    await advance(CREW_NOTIFY_FIRST_POLL_MS);
    await advance(CREW_NOTIFY_WINDOW_MS);
    expect(notifyPosts()).toHaveLength(1);
    expect(sent).toHaveLength(0);
  });

  it("still tells the service when Thread notifications is off in General, and raises no card", async () => {
    useUi.setState({ threadNotifications: false });
    await open("crew-notify-one");
    await advance(CREW_NOTIFY_FIRST_POLL_MS);
    await advance(CREW_NOTIFY_WINDOW_MS);
    expect(notifyPosts()).toHaveLength(1);
    expect(sent).toHaveLength(0);
  });

  it("still tells the service when the window is focused, and raises no card", async () => {
    vi.mocked(document.hasFocus).mockReturnValue(true);
    await open("crew-notify-one");
    await advance(CREW_NOTIFY_FIRST_POLL_MS);
    await advance(CREW_NOTIFY_WINDOW_MS);
    expect(notifyPosts()).toHaveLength(1);
    expect(sent).toHaveLength(0);
  });

  it("does nothing, silently, when the service answers 404 for the read", async () => {
    await open("crew-notify-missing");
    await advance(60_000);
    expect(needsYouReads()).toHaveLength(1);
    expect(notifyPosts()).toHaveLength(0);
    expect(sent).toHaveLength(0);
  });

  it("maps every NeedsYouKind to its per-trigger switch or master-only fallback", () => {
    expect(isNeedsYouTriggerEnabled("task_needs_person", { ...ALL_TRIGGERS, questions: false })).toBe(false);
    expect(isNeedsYouTriggerEnabled("command_approval", { ...ALL_TRIGGERS, approvals: false })).toBe(false);
    expect(isNeedsYouTriggerEnabled("merge_waiting", { ...ALL_TRIGGERS, blockedMerges: false })).toBe(false);
    expect(isNeedsYouTriggerEnabled("merge_gate_waiting", { ...ALL_TRIGGERS, blockedMerges: false })).toBe(false);
    expect(isNeedsYouTriggerEnabled("watch_failing", { ...ALL_TRIGGERS, failingWatch: false })).toBe(false);
    expect(isNeedsYouTriggerEnabled("watch_could_not_run", { ...ALL_TRIGGERS, failingWatch: false })).toBe(false);

    const masterOnly: NeedsYouKind[] = [
      "could_not_start",
      "manual_check",
      "background_review",
      "tripwire_stop",
      "worker_stopped_twice",
      "could_not_stop",
    ];
    for (const kind of masterOnly) {
      expect(isNeedsYouTriggerEnabled(kind, NO_TRIGGERS)).toBe(true);
    }
  });

  it("skips POST /api/crew/needs-you/notify when the item's trigger is disabled", async () => {
    useUi.setState({ crewNotificationTriggers: { ...ALL_TRIGGERS, questions: false } });
    await open("crew-notify-one");
    await advance(CREW_NOTIFY_FIRST_POLL_MS);
    await advance(CREW_NOTIFY_WINDOW_MS);
    expect(needsYouReads()).toHaveLength(1);
    expect(notifyPosts()).toHaveLength(0);
    expect(sent).toHaveLength(0);
  });

  it("filters out disabled triggers from mixed bursts while still claiming enabled ones", async () => {
    useUi.setState({
      crewNotificationTriggers: { ...ALL_TRIGGERS, questions: false, blockedMerges: false, failingWatch: false },
    });
    await open("crew-notify-five");
    await advance(CREW_NOTIFY_FIRST_POLL_MS);
    await advance(CREW_NOTIFY_WINDOW_MS);
    expect(notifyPosts()).toHaveLength(1);
    expect(posted(notifyPosts()[0])).toEqual({ items: [{ kind: "background_review", id: "run-review" }] });
    expect(sent).toHaveLength(1);
    expect(sent[0]?.title).toBe("The review waits for you");
  });

  it("skips claiming if a trigger is disabled during the 10s window, and offers it if re-enabled later", async () => {
    await open("crew-notify-one");
    await advance(CREW_NOTIFY_FIRST_POLL_MS);
    expect(notifyPosts()).toHaveLength(0);

    // Disable Questions before the 10s burst window flushes: neither notifies nor records in asked.
    useUi.setState({ crewNotificationTriggers: { ...ALL_TRIGGERS, questions: false } });
    await advance(CREW_NOTIFY_WINDOW_MS);
    expect(notifyPosts()).toHaveLength(0);
    expect(sent).toHaveLength(0);

    // Re-enable Questions before the next poll (t = 35s): the waiting item is offered and claimed after 10s (t = 45s).
    useUi.setState({ crewNotificationTriggers: { ...ALL_TRIGGERS, questions: true } });
    await advance(CREW_NOTIFY_POLL_MS - CREW_NOTIFY_WINDOW_MS);
    expect(notifyPosts()).toHaveLength(0);
    await advance(CREW_NOTIFY_WINDOW_MS);
    expect(notifyPosts()).toHaveLength(1);
    expect(posted(notifyPosts()[0])).toEqual({ items: [{ kind: "task_needs_person", id: "task-q1" }] });
    expect(sent).toHaveLength(1);
    expect(sent[0]?.title).toBe("Asked you a question");
  });

  it("follows the kc10-notify-what-notifies timeline: one card per wait, silent on same-wait updates, new card on a later wait", async () => {
    const questionItem = (since: string, question: string): NeedsYouItem => ({
      id: "task-q1",
      kind: "task_needs_person",
      project_id: "p-app",
      crew_id: "crew-app",
      since,
      dismissible: false,
      question_hidden: false,
      name: "Pick the redirect target",
      question,
      reason: question,
    });
    const polls: NeedsYouItem[][] = [
      [questionItem("2026-11-07T14:00:00Z", "First question?")],
      [questionItem("2026-11-07T14:00:00Z", "Overdue: First question wording changed?")],
      [],
      [questionItem("2026-11-07T15:05:00Z", "Follow-up question?")],
    ];
    vi.stubGlobal(
      "fetch",
      vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
        const url = String(input);
        const method = init?.method ?? "GET";
        if (url === "/api/crew/needs-you" && method === "GET") {
          const items = polls.shift() ?? [];
          return new Response(JSON.stringify({ items, count: items.length }), { status: 200 });
        }
        if (url === "/api/crew/needs-you/notify" && method === "POST") {
          const refs = (JSON.parse(String(init?.body)) as { items: NeedsYouRef[] }).items;
          return new Response(JSON.stringify({ claimed: refs }), { status: 200 });
        }
        return new Response(null, { status: 404 });
      }),
    );

    render(<Probe />);
    await flush();

    // Wait 1 begins at t = 5s -> one card after 10s window (t = 15s).
    await advance(CREW_NOTIFY_FIRST_POLL_MS);
    await advance(CREW_NOTIFY_WINDOW_MS);
    expect(needsYouReads()).toHaveLength(1);
    expect(notifyPosts()).toHaveLength(1);
    expect(sent).toHaveLength(1);
    expect(sent[0]?.options?.body).toBe("First question?");

    // Same wait updates wording/overdue at Poll 2 (t = 35s) -> no second notify call and no second card.
    await advance(CREW_NOTIFY_POLL_MS - CREW_NOTIFY_WINDOW_MS);
    expect(needsYouReads()).toHaveLength(2);
    expect(notifyPosts()).toHaveLength(1);
    expect(sent).toHaveLength(1);

    // Wait clears at Poll 3 (t = 65s, also past Poll 2's 10s window) -> no notification.
    await advance(CREW_NOTIFY_POLL_MS);
    expect(needsYouReads()).toHaveLength(3);
    expect(notifyPosts()).toHaveLength(1);
    expect(sent).toHaveLength(1);

    // Subsequent wait on the same item after clearing at Poll 4 (t = 95s) -> one new card at t = 105s.
    await advance(CREW_NOTIFY_POLL_MS);
    await advance(CREW_NOTIFY_WINDOW_MS);
    expect(needsYouReads()).toHaveLength(4);
    expect(notifyPosts()).toHaveLength(2);
    expect(sent).toHaveLength(2);
    expect(sent[1]?.options?.body).toBe("Follow-up question?");
  });

  it("skips redundant GET /api/crew/needs-you polls while useNeedsYou is active and resumes when useNeedsYou unmounts", async () => {
    mock.reset("crew-notify-one");
    const view = render(<ProbeWithNeedsYou showNeedsYou />);
    await flush();

    // Mount of useNeedsYou performed the single initial GET /api/crew/needs-you.
    expect(needsYouReads()).toHaveLength(1);

    // Advancing past CREW_NOTIFY_FIRST_POLL_MS does NOT fire a second GET from useCrewNotifications.
    await advance(CREW_NOTIFY_FIRST_POLL_MS);
    expect(needsYouReads()).toHaveLength(1);

    // The shared snapshot from useNeedsYou still triggers the notification after the burst window.
    await advance(CREW_NOTIFY_WINDOW_MS);
    expect(needsYouReads()).toHaveLength(1);
    expect(notifyPosts()).toHaveLength(1);
    expect(sent).toHaveLength(1);
    expect(sent[0]?.title).toBe("Asked you a question");

    // Unmounting useNeedsYou alone hands polling back to useCrewNotifications on the next poll tick.
    view.rerender(<ProbeWithNeedsYou showNeedsYou={false} />);
    await flush();
    await advance(CREW_NOTIFY_POLL_MS);
    expect(needsYouReads()).toHaveLength(2);

    view.unmount();
  });

  it("pauses polling while document is hidden, resumes once on visibilitychange, and cleans up on unmount", async () => {
    mock.reset("crew-notify-one");
    const view = render(<Probe />);
    await flush();

    // Hide before the first poll fires: advancing time while hidden triggers zero reads.
    setVisibility("hidden");
    document.dispatchEvent(new Event("visibilitychange"));
    await advance(CREW_NOTIFY_FIRST_POLL_MS + CREW_NOTIFY_POLL_MS * 2);
    expect(needsYouReads()).toHaveLength(0);

    // Returning to visible triggers one coalesced poll.
    setVisibility("visible");
    document.dispatchEvent(new Event("visibilitychange"));
    await flush();
    expect(needsYouReads()).toHaveLength(1);

    // Unmounting removes timers and visibilitychange listeners so no further reads occur.
    view.unmount();
    setVisibility("hidden");
    document.dispatchEvent(new Event("visibilitychange"));
    setVisibility("visible");
    document.dispatchEvent(new Event("visibilitychange"));
    await advance(CREW_NOTIFY_POLL_MS * 2);
    expect(needsYouReads()).toHaveLength(1);
  });
});
