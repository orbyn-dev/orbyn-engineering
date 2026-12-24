import { act, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Run, Thread } from "../../api/types";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { BackgroundAnnouncer, resetNotificationAudio, useThreadNotifications } from "./notifications";

const run = (state: Run["state"], threadId = "t1"): Run => ({
  id: `run-${threadId}`,
  thread_id: threadId,
  state,
  error: null,
  started_at: "2026-01-01T00:00:00Z",
  ended_at: null,
});

const thread = (id: string, over: Partial<Thread> = {}): Thread => ({
  id,
  project_id: "p1",
  title: id === "t1" ? "First" : "Second",
  engine: "codex",
  model: null,
  cwd: "/code",
  worktree: null,
  skill_profile: null,
  active_run: null,
  last_run_state: null,
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  scratch: false,
  ...over,
});

function Probe({ openId = null }: { openId?: string | null }) {
  useThreadNotifications(openId);
  return <BackgroundAnnouncer />;
}

/** A workspace update is what the subscription listens for; the first one only records where each thread started. */
const seed = (...entries: Thread[]) =>
  act(() =>
    useWorkspace.setState({
      threads: Object.fromEntries(entries.map((entry): [string, Thread] => [entry.id, entry])),
    }),
  );

const status = () => screen.getByRole("status", { name: "Background threads" });
const toasts = () => useUi.getState().toasts.map((toast) => ({ text: toast.text, kind: toast.kind }));

beforeEach(() => {
  vi.useFakeTimers();
  resetNotificationAudio();
  useUi.setState({ toasts: [], inAppNotifications: true, threadNotifications: false, threadSound: false });
  Object.defineProperty(document, "hidden", { configurable: true, value: false });
  vi.spyOn(document, "hasFocus").mockReturnValue(true);
});

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
  Object.defineProperty(document, "hidden", { configurable: true, value: false });
});

describe("thread notifications", () => {
  it("announces and toasts finished, waiting and failed once each, and nothing for working or idle", () => {
    render(<Probe />);
    expect(status()).toHaveAttribute("aria-atomic", "true");
    seed(thread("t1"), thread("t2"));
    seed(thread("t1", { last_run_state: "completed" }), thread("t2"));
    expect(status()).toHaveTextContent("First finished");
    expect(toasts()).toEqual([{ text: "First finished", kind: "done" }]);

    seed(thread("t1", { last_run_state: "completed" }), thread("t2"));
    expect(toasts()).toHaveLength(1);

    seed(thread("t1", { active_run: run("running") }), thread("t2"));
    expect(toasts()).toHaveLength(1);

    seed(thread("t1", { active_run: run("awaiting_approval") }), thread("t2"));
    expect(status()).toHaveTextContent("First needs you");
    expect(toasts()).toHaveLength(2);
    expect(toasts()[1]).toEqual({ text: "First needs you", kind: "needs" });

    seed(thread("t1", { last_run_state: "failed" }), thread("t2"));
    expect(status()).toHaveTextContent("First failed");
    expect(toasts()).toHaveLength(3);
    expect(toasts()[2]).toEqual({ text: "First failed", kind: "failed" });

    seed(thread("t1"), thread("t2"));
    expect(toasts()).toHaveLength(3);
    expect(status()).toHaveTextContent("First failed");
  });

  it("leaves the thread on screen alone, and starts watching again when that changes", () => {
    const view = render(<Probe openId="t1" />);
    seed(thread("t1"), thread("t2"));
    seed(thread("t1", { last_run_state: "completed" }), thread("t2", { last_run_state: "completed" }));
    expect(status()).toHaveTextContent("Second finished");
    expect(toasts()).toEqual([{ text: "Second finished", kind: "done" }]);

    seed(thread("t1", { last_run_state: "failed" }), thread("t2", { last_run_state: "completed" }));
    expect(toasts()).toHaveLength(1);

    view.rerender(<Probe openId={null} />);
    seed(thread("t1"), thread("t2", { last_run_state: "completed" }));
    seed(thread("t1", { last_run_state: "completed" }), thread("t2", { last_run_state: "completed" }));
    expect(status()).toHaveTextContent("First finished");
    expect(toasts()).toHaveLength(2);
  });

  it("does not announce a thread whose first sight is already finished", () => {
    render(<Probe />);
    seed(thread("t1"));
    seed(thread("t1"), thread("t2", { last_run_state: "completed" }));
    expect(toasts()).toHaveLength(0);
  });

  it("still announces when in-app notices are off", () => {
    useUi.setState({ inAppNotifications: false });
    render(<Probe />);
    seed(thread("t1"));
    seed(thread("t1", { last_run_state: "completed" }));
    expect(status()).toHaveTextContent("First finished");
    expect(toasts()).toHaveLength(0);
  });

  it("raises a system notice only in the background and with permission", () => {
    const sent: { title: string; body?: string }[] = [];
    class SentNotification {
      static permission: NotificationPermission = "granted";
      constructor(title: string, options?: NotificationOptions) {
        sent.push({ title, body: options?.body });
      }
    }
    vi.stubGlobal("Notification", SentNotification);
    Object.defineProperty(document, "hidden", { configurable: true, value: true });
    useUi.setState({ inAppNotifications: false, threadNotifications: true });
    render(<Probe />);
    seed(thread("t1"), thread("t2"));
    seed(thread("t1", { last_run_state: "completed" }), thread("t2"));
    expect(sent).toEqual([{ title: "First", body: "finished" }]);

    Object.defineProperty(document, "hidden", { configurable: true, value: false });
    seed(thread("t1", { last_run_state: "completed" }), thread("t2", { last_run_state: "failed" }));
    expect(sent).toHaveLength(1);

    SentNotification.permission = "denied";
    Object.defineProperty(document, "hidden", { configurable: true, value: true });
    seed(thread("t1", { active_run: run("awaiting_approval") }), thread("t2", { last_run_state: "failed" }));
    expect(sent).toHaveLength(1);

    SentNotification.permission = "granted";
    seed(thread("t1", { last_run_state: "completed" }), thread("t2", { last_run_state: "failed" }));
    expect(sent).toHaveLength(2);
    expect(sent[1]).toEqual({ title: "First", body: "finished" });

    Object.defineProperty(document, "hidden", { configurable: true, value: false });
    vi.spyOn(document, "hasFocus").mockReturnValue(false);
    seed(thread("t1", { last_run_state: "failed" }), thread("t2", { last_run_state: "failed" }));
    expect(sent).toHaveLength(3);
    expect(sent[2]).toEqual({ title: "First", body: "failed" });
  });

  it("reuses one shared AudioContext across chimes with a 400ms cooldown", () => {
    class FakeOscillator {
      frequency = { value: 0 };
      onended: (() => void) | null = null;
      start = vi.fn();
      stop = vi.fn();
      disconnect = vi.fn();
      connect(node: FakeGain) {
        return node;
      }
    }
    class FakeGain {
      gain = { value: 1, setValueAtTime: vi.fn(), exponentialRampToValueAtTime: vi.fn() };
      disconnect = vi.fn();
      connect(node: unknown) {
        return node;
      }
    }
    class FakeAudioContext {
      static instances: FakeAudioContext[] = [];
      state = "running";
      currentTime = 0;
      destination = {};
      oscillator = new FakeOscillator();
      gain = new FakeGain();
      close = vi.fn();
      constructor() {
        FakeAudioContext.instances.push(this);
      }
      createOscillator() {
        return this.oscillator;
      }
      createGain() {
        return this.gain;
      }
    }
    vi.stubGlobal("AudioContext", FakeAudioContext);
    useUi.setState({ threadSound: true, inAppNotifications: false });
    render(<Probe />);
    seed(thread("t1"), thread("t2"));
    seed(thread("t1", { last_run_state: "completed" }), thread("t2", { last_run_state: "completed" }));
    const audio = FakeAudioContext.instances.at(-1) ?? null;
    expect(FakeAudioContext.instances).toHaveLength(1);
    expect(audio?.oscillator.frequency.value).toBe(660);
    expect(audio?.oscillator.start).toHaveBeenCalledTimes(1);
    expect(audio?.oscillator.stop).toHaveBeenCalledWith(0.18);
    expect(audio?.gain.gain.setValueAtTime).toHaveBeenCalledWith(0.06, 0);
    expect(audio?.gain.gain.exponentialRampToValueAtTime).toHaveBeenCalledWith(0.001, 0.18);
    audio?.oscillator.onended?.();
    expect(audio?.oscillator.disconnect).toHaveBeenCalledTimes(1);
    expect(audio?.close).not.toHaveBeenCalled();
    vi.advanceTimersByTime(450);
    seed(thread("t1", { last_run_state: "failed" }), thread("t2", { last_run_state: "completed" }));
    expect(FakeAudioContext.instances).toHaveLength(1);
    expect(audio?.oscillator.start).toHaveBeenCalledTimes(2);
  });

  it("keeps its other notices when there is no audio device", () => {
    class NoAudio {
      constructor() {
        throw new Error("no audio device");
      }
    }
    vi.stubGlobal("AudioContext", NoAudio);
    useUi.setState({ threadSound: true });
    render(<Probe />);
    seed(thread("t1"));
    expect(() => seed(thread("t1", { last_run_state: "completed" }))).not.toThrow();
    expect(status()).toHaveTextContent("First finished");
    expect(toasts()).toEqual([{ text: "First finished", kind: "done" }]);
  });

  it("suppresses done alerts on silent Chief handoffs and notifies when a later turn completes normally", () => {
    const sent: { title: string; body?: string }[] = [];
    class SentNotification {
      static permission: NotificationPermission = "granted";
      constructor(title: string, options?: NotificationOptions) {
        sent.push({ title, body: options?.body });
      }
    }
    vi.stubGlobal("Notification", SentNotification);
    Object.defineProperty(document, "hidden", { configurable: true, value: true });
    useUi.setState({ inAppNotifications: true, threadNotifications: true });

    render(<Probe />);
    seed(thread("t1", { title: "Quiet Chief", active_run: run("running") }), thread("t2"));
    seed(
      thread("t1", { title: "Quiet Chief", active_run: null, last_run_state: "completed", last_run_silent_handoff: true }),
      thread("t2"),
    );
    expect(toasts()).toHaveLength(0);
    expect(sent).toHaveLength(0);
    expect(status()).not.toHaveTextContent("Quiet Chief");

    seed(thread("t1", { title: "Quiet Chief", active_run: run("running") }), thread("t2"));
    seed(
      thread("t1", { title: "Quiet Chief", active_run: null, last_run_state: "completed", last_run_silent_handoff: false }),
      thread("t2"),
    );
    expect(status()).toHaveTextContent("Quiet Chief finished");
    expect(toasts()).toEqual([{ text: "Quiet Chief finished", kind: "done" }]);
    expect(sent).toEqual([{ title: "Quiet Chief", body: "finished" }]);
  });

  it("stops listening when it unmounts", () => {
    const view = render(<Probe />);
    seed(thread("t1"));
    view.unmount();
    seed(thread("t1", { last_run_state: "completed" }));
    expect(toasts()).toHaveLength(0);
  });
});
