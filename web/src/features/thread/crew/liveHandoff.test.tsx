import { act, fireEvent, render } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import * as hub from "../../../api/streamHub";
import type { DelegatedBotSummary } from "../../../generated/DelegatedBotSummary";
import type { ThreadChannelEvent } from "../../../generated/ThreadChannelEvent";
import { useUi } from "../../../product/state/ui";
import * as crew from "../../crew";
import { resetBotReactionHistory } from "../../crew/bot-faces/reactions";
import { ThreadDelegationCard } from "./ThreadDelegationCard";
import { useThreadCrewChannel } from "./useThreadCrewChannel";
import { handoffAttempt, handoffWindow } from "./liveHandoff";

const bots: DelegatedBotSummary[] = ["a", "b", "c"].map((id) => ({
  thread_id: "t", bot_id: id, bot_name: id, role: "builder", face_shape: "hex",
  face_color: "blue", state: id === "b" ? "queued" : "executing", status_label: "", queue_depth: 0,
}));

function event(second: number, task?: string, attempt?: string): ThreadChannelEvent {
  return {
    thread_id: "t", state: "dispatched", bots, timestamp: new Date(second * 1000).toISOString(),
    handoff: task ? { task_id: task, sender_bot_id: "a", recipient_bot_id: "b", ...(attempt ? { attempt_id: attempt } : {}) } : undefined,
  };
}

function Strip({ id }: { id: string }) {
  const channel = useThreadCrewChannel(id, true);
  return <ThreadDelegationCard bots={channel.bots} handoff={channel.handoff} selectedBotId={null} onSelectBot={vi.fn()} />;
}

let sink: hub.HubSink;
let intersect: ((ratio: number) => void) | undefined;
const reactions = () => Array.from(document.querySelectorAll("[data-reaction]"), (node) => [
  node.closest("[data-bot-strip-id]")?.getAttribute("data-bot-strip-id"), node.getAttribute("data-reaction"),
  node.getAttribute("data-reaction-side"),
  node.getAttribute("data-reaction-direction"),
]);
function frame(kind: string, payload: ThreadChannelEvent, expand = true) {
  act(() => sink.frames([{ kind, event: payload }]));
  const disclosure = document.querySelector(".crew-disclosure[aria-expanded=false]");
  if (kind === "snapshot" && expand && disclosure) fireEvent.click(disclosure);
}
const previous = useUi.getState();

beforeEach(() => {
  vi.useFakeTimers();
  resetBotReactionHistory();
  useUi.setState({ botAnimations: true, botAnimMode: "subtle" });
  vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");
  vi.spyOn(crew, "getThreadBots").mockImplementation(() => new Promise<never>(() => {}));
  vi.spyOn(hub, "followTopic").mockImplementation((_, next) => {
    sink = next;
    return vi.fn();
  });
  intersect = undefined;
  vi.stubGlobal("IntersectionObserver", class {
    targets = new Set<Element>();
    constructor(callback: IntersectionObserverCallback, options?: IntersectionObserverInit) {
      if (options?.threshold === 1) {
        intersect = (ratio) => callback(Array.from(this.targets, (target, i) => ({
          target, intersectionRatio: i === 0 ? 1 : ratio, isIntersecting: true,
        } as IntersectionObserverEntry)), this as unknown as IntersectionObserver);
      }
    }
    observe(node: Element) { this.targets.add(node); }
    unobserve(node: Element) { this.targets.delete(node); }
    disconnect() { this.targets.clear(); }
  });
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  useUi.setState({ botAnimations: previous.botAnimations, botAnimMode: previous.botAnimMode });
});

it("does not replay transfers received while collapsed", () => {
  render(<Strip id="t" />);
  frame("snapshot", event(1), false);
  frame("update", event(2, "background"));
  fireEvent.click(document.querySelector(".crew-disclosure")!);
  expect(intersect).toBeUndefined();
  expect(reactions()).toEqual([]);
});

it("pairs only exact visible bots once and keeps the gesture through a queued recipient starting work", () => {
  render(<Strip id="t" />);
  frame("snapshot", event(1));
  frame("update", event(2));
  expect(intersect).toBeUndefined();
  frame("update", event(3, "task"));
  expect(reactions()).toEqual([]);
  act(() => intersect?.(1));
  expect(reactions()).toEqual([["a", "handoff", "sender", "down"], ["b", "handoff", "recipient", "down"]]);
  frame("update", { ...event(4), bots: bots.map((bot) => ({ ...bot, state: "executing" })) });
  expect(reactions()).toHaveLength(2);
  act(() => vi.advanceTimersByTime(710));
  expect(reactions()).toEqual([]);
  intersect = undefined;
  frame("update", event(5, "task"));
  expect(intersect).toBeUndefined();
  expect(hub.followTopic).toHaveBeenCalledTimes(1);
});

it("ignores implicit, cached, pre-snapshot, lagged, reconnect and superseded-thread frames", () => {
  const view = render(<Strip id="t" />);
  frame("update", event(1, "early"));
  frame("snapshot", event(2, "cached"));
  frame("update", event(3, "cached"));
  frame("other", event(4, "implicit"));
  act(() => sink.frames([event(5, "raw")]));
  act(() => sink.status("down"));
  act(() => sink.status("live"));
  frame("update", event(6, "replay"));
  frame("snapshot", event(8));
  frame("update", event(7, "older"));
  frame("update", event(8, "same"));
  act(() => sink.resync?.());
  frame("update", event(9, "resync"));
  expect(intersect).toBeUndefined();
  frame("snapshot", event(10));
  frame("update", event(11, "fresh"));
  act(() => intersect?.(1));
  expect(reactions()).toHaveLength(2);
  const old = sink;
  view.rerender(<Strip id="other" />);
  act(() => old.frames([{ kind: "update", event: event(12, "late") }]));
  frame("update", event(13, "wrong"));
  expect(reactions()).toEqual([]);
  expect(document.querySelector("[data-bot-strip-id]")).toBeNull();
});

it.each(["clipped", "hidden", "disabled", "reduced", "late"])("drops both halves when %s, without later replay", (reason) => {
  render(<Strip id="t" />);
  frame("snapshot", event(1));
  if (reason === "disabled") act(() => useUi.setState({ botAnimations: false }));
  if (reason === "hidden") vi.spyOn(document, "visibilityState", "get").mockReturnValue("hidden");
  if (reason === "reduced") vi.stubGlobal("matchMedia", () => ({ matches: true }));
  frame("update", event(2, "task"));
  if (reason === "late") act(() => vi.advanceTimersByTime(301));
  act(() => intersect?.(reason === "clipped" ? 0.5 : 1));
  expect(reactions()).toEqual([]);
  act(() => useUi.setState({ botAnimations: true }));
  vi.spyOn(document, "visibilityState", "get").mockReturnValue("visible");
  frame("update", event(3, "task"));
  act(() => intersect?.(1));
  expect(reactions()).toEqual([]);
});

it("rejects missing, ambiguous, identical, foreign, waiting, retired and failed participants", () => {
  const live = handoffWindow("t");
  live.snapshot(event(1));
  const invalid: DelegatedBotSummary[][] = [
    bots.slice(1), [...bots, bots[0]!],
    [{ ...bots[0]!, thread_id: "foreign" }, bots[1]!],
    [bots[0]!, { ...bots[1]!, state: "paused" }],
    [bots[0]!, { ...bots[1]!, state: "retired" }],
    [{ ...bots[0]!, state: "dormant", last_error: "Failed" }, bots[1]!],
  ];
  invalid.forEach((list, i) => expect(live.update({ ...event(2, String(i)), bots: list })).toBeUndefined());
  const same = event(3, "same");
  same.handoff!.recipient_bot_id = "a";
  expect(live.update(same)).toBeUndefined();
});

it("keys handoff dedupe by explicit attempt id so a new attempt on the same task can react once", () => {
  const live = handoffWindow("t");
  live.snapshot(event(1));
  expect(live.update(event(2, "task", "attempt-1"))?.attempt_id).toBe("attempt-1");
  expect(live.update(event(3, "task", "attempt-1"))).toBeUndefined();
  expect(live.update(event(4, "task", "attempt-2"))?.attempt_id).toBe("attempt-2");
  expect(live.update(event(5, "task", "attempt-2"))).toBeUndefined();
  // Older payloads without an explicit attempt still dedupe by task id.
  expect(live.update(event(6, "legacy"))?.task_id).toBe("legacy");
  expect(live.update(event(7, "legacy"))).toBeUndefined();
});

it("requires a named legacy update and treats the shared stream's last event as a snapshot", async () => {
  vi.useRealTimers();
  vi.mocked(hub.followTopic).mockImplementation((_, _sink, legacy) => legacy());
  const encoder = new TextEncoder();
  const stream = new ReadableStream<Uint8Array>({
    start(controller) {
      controller.enqueue(encoder.encode([
        "event: snapshot\ndata: " + JSON.stringify(event(1)),
        "data: " + JSON.stringify(event(2, "implicit")),
        "event: update\ndata: " + JSON.stringify(event(3, "explicit")),
      ].join("\n\n") + "\n\n"));
    },
  });
  const fetchSpy = vi.spyOn(globalThis, "fetch").mockResolvedValue(new Response(stream));
  const updates: ThreadChannelEvent[] = [];
  const snapshots: ThreadChannelEvent[] = [];
  const stop = crew.subscribeThreadChannel("t", { onUpdate: (next) => updates.push(next) });
  try {
    await vi.waitFor(() => expect(updates).toHaveLength(2));
    expect(updates.map((next) => next.handoff?.task_id)).toEqual([undefined, "explicit"]);
    const end = crew.subscribeThreadChannel("t", {
      onSnapshot: (next) => snapshots.push(next), onUpdate: (next) => updates.push(next),
    });
    end();
    expect(snapshots).toHaveLength(1);
    expect(updates).toHaveLength(2);
    expect(fetchSpy).toHaveBeenCalledTimes(1);
  } finally {
    stop();
  }
});

it("uses the handoff's explicit attempt id for motion, falling back to the task id only when absent", () => {
  expect(handoffAttempt({ task_id: "task-1", attempt_id: "attempt-9" })).toBe("attempt-9");
  expect(handoffAttempt({ task_id: "task-1", attempt_id: "  " })).toBe("task-1");
  expect(handoffAttempt({ task_id: "task-1" })).toBe("task-1");
});
