import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../../api/client";
import type { Run, Thread } from "../../../../api/types";
import { runShellCommand } from "../../../../app/shell/commands";
import { REMOTE_STOP_TTL_MS, resetStopRunRegistry, STOP_RUNS_CHANNEL } from "../../../../product/runs/stopRunRegistry";
import { runHandlers } from "../../../../product/shell/shortcuts";
import { useComposerChips } from "../../../../product/state/composerChipStore";
import { useModelStore } from "../../../../product/state/modelStore";
import { parseRoute } from "../../../../product/state/route";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { api } from "../../api";
import { Composer } from "../Composer";
import { installComposerTransport, type ComposerTransport } from "../support/composerTransport";
import { FORCE_STOP_AFTER_MS, StopNotice } from "./ComposerExtras";

const makeRun = (id: string, threadId = "t1"): Run => ({
  id,
  thread_id: threadId,
  state: "running",
  error: null,
  started_at: "2026-01-01T00:00:00Z",
  ended_at: null,
});

const makeThread = (id: string, activeRun: Run | null = null): Thread => ({
  id,
  project_id: "p",
  title: `Thread ${id}`,
  engine: "claude",
  model: "opus",
  cwd: `/r/${id}`,
  worktree: null,
  skill_profile: null,
  scratch: false,
  active_run: activeRun,
  last_run_state: null,
  created_at: "",
  updated_at: "",
});

let transport: ComposerTransport;

beforeEach(() => {
  useComposerChips.setState({ chips: {}, reviewDrafts: {} });
  useModelStore.setState(useModelStore.getInitialState(), true);
  useUi.setState({ drafts: {} });
  useWorkspace.setState({ approvals: { data: [], error: null, loading: false } });
  transport = installComposerTransport({
    threads: { t1: makeThread("t1", makeRun("r1", "t1")), t2: makeThread("t2", makeRun("r2", "t2")) },
    run: makeRun("r1", "t1"),
  });
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("Composer stop run guard, keyboard routing and focus", () => {
  it("sends one cancel on rapid double-click, stays disabled until a new run starts, and allows retry after failure", async () => {
    const firstCancel = transport.defer("POST", "/api/runs/r1/cancel");
    const running1 = makeThread("t1", makeRun("r1", "t1"));
    const { rerender } = render(<Composer thread={running1} engine={null} showContext />);

    const stopBtn = screen.getByRole("button", { name: "Stop" });
    act(() => {
      fireEvent.click(stopBtn);
      fireEvent.click(stopBtn);
    });

    await waitFor(() => expect(transport.requestsFor("POST", "/api/runs/r1/cancel")).toHaveLength(1));
    expect(stopBtn).toBeDisabled();

    // First cancel fails -> re-enables Stop so the user can retry.
    await act(async () => firstCancel.resolveError("internal", "Engine busy", 500));
    await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("Couldn't stop the run. Engine busy"));
    expect(screen.getByRole("button", { name: "Stop" })).toBeEnabled();

    // Retry succeeds -> stays disabled while the same run is still active.
    const retryCancel = transport.defer("POST", "/api/runs/r1/cancel");
    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    await waitFor(() => expect(transport.requestsFor("POST", "/api/runs/r1/cancel")).toHaveLength(2));
    await act(async () => retryCancel.resolveEmpty(204));
    expect(screen.getByRole("button", { name: "Stop" })).toBeDisabled();

    // A new run starts on the same thread -> Stop re-enables.
    rerender(<Composer thread={makeThread("t1", makeRun("r2", "t1"))} engine={null} showContext />);
    expect(screen.getByRole("button", { name: "Stop" })).toBeEnabled();
  });

  it("resets stopping state on thread switch, blocks duplicate cancel on A->B->A revisit, and ignores stale errors", async () => {
    const t1Cancel = transport.defer("POST", "/api/runs/r1/cancel");
    const t1 = makeThread("t1", makeRun("r1", "t1"));
    const t2 = makeThread("t2", makeRun("r2", "t2"));
    const { rerender } = render(<Composer thread={t1} engine={null} showContext />);

    fireEvent.click(screen.getByRole("button", { name: "Stop" }));
    await waitFor(() => expect(transport.requestsFor("POST", "/api/runs/r1/cancel")).toHaveLength(1));
    expect(screen.getByRole("button", { name: "Stop" })).toBeDisabled();

    // Switch to t2 -> Stop is immediately enabled for t2.
    rerender(<Composer thread={t2} engine={null} showContext />);
    expect(screen.getByRole("button", { name: "Stop" })).toBeEnabled();

    // Revisit t1 while its cancelRun is still in flight -> stays disabled and blocks duplicate cancels.
    rerender(<Composer thread={t1} engine={null} showContext />);
    expect(screen.getByRole("button", { name: "Stop" })).toBeDisabled();
    act(() => {
      expect(runHandlers("thread.stop")).toBe(true);
    });
    expect(transport.requestsFor("POST", "/api/runs/r1/cancel")).toHaveLength(1);

    // Late error from prior visit's epoch is ignored and Stop re-enables cleanly.
    await act(async () => t1Cancel.resolveError("internal", "Old thread failed", 500));
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByRole("button", { name: "Stop" })).toBeEnabled();
  });

  it("keeps Stop disabled and enables Force stop when cancelRun resolves after an A->B->A thread switch", async () => {
    vi.useFakeTimers();
    const t1Cancel = transport.defer("POST", "/api/runs/r1/cancel");
    const t1 = makeThread("t1", makeRun("r1", "t1"));
    const t2 = makeThread("t2", makeRun("r2", "t2"));
    const { rerender } = render(<Composer thread={t1} engine={null} showContext />);

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Stop" }));
      await Promise.resolve();
    });
    expect(transport.requestsFor("POST", "/api/runs/r1/cancel")).toHaveLength(1);
    expect(screen.getByRole("button", { name: "Stop" })).toBeDisabled();

    // Switch A -> B -> A while cancelRun("r1") is still in flight.
    rerender(<Composer thread={t2} engine={null} showContext />);
    expect(screen.getByRole("button", { name: "Stop" })).toBeEnabled();
    rerender(<Composer thread={t1} engine={null} showContext />);
    expect(screen.getByRole("button", { name: "Stop" })).toBeDisabled();

    // cancelRun("r1") resolves after returning to A: stays stopped and starts Force stop timer.
    await act(async () => {
      t1Cancel.resolveEmpty(204);
      await Promise.resolve();
    });
    expect(screen.getByRole("button", { name: "Stop" })).toBeDisabled();
    act(() => {
      fireEvent.click(screen.getByRole("button", { name: "Stop" }));
      expect(runHandlers("thread.stop")).toBe(true);
    });
    expect(transport.requestsFor("POST", "/api/runs/r1/cancel")).toHaveLength(1);

    act(() => {
      vi.advanceTimersByTime(FORCE_STOP_AFTER_MS);
    });
    expect(screen.getByRole("button", { name: "Force stop" })).toBeInTheDocument();
  });

  it("preserves the in-flight stop guard across Composer unmount/remount and shell thread.stop", async () => {
    vi.useFakeTimers();
    const cancel = transport.defer("POST", "/api/runs/r1/cancel");
    const t1 = makeThread("t1", makeRun("r1", "t1"));
    useWorkspace.setState({ threads: { t1 } });
    const first = render(<Composer thread={t1} engine={null} showContext />);

    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Stop" }));
      await Promise.resolve();
    });
    expect(transport.requestsFor("POST", "/api/runs/r1/cancel")).toHaveLength(1);
    expect(screen.getByRole("button", { name: "Stop" })).toBeDisabled();

    // Unmount Composer while cancelRun("r1") is still in flight: fallback shell command deduplicates too.
    first.unmount();
    expect(runShellCommand("thread.stop", parseRoute("#/threads/t1"))).toBe(true);
    expect(transport.requestsFor("POST", "/api/runs/r1/cancel")).toHaveLength(1);

    // Remount Composer while cancelRun("r1") is still in flight: Stop stays disabled and deduplicated.
    render(<Composer thread={t1} engine={null} showContext />);
    expect(screen.getByRole("button", { name: "Stop" })).toBeDisabled();
    act(() => {
      fireEvent.click(screen.getByRole("button", { name: "Stop" }));
      expect(runHandlers("thread.stop")).toBe(true);
    });
    expect(transport.requestsFor("POST", "/api/runs/r1/cancel")).toHaveLength(1);

    // Once cancel resolves, remounted Composer records stopped state and offers Force stop.
    await act(async () => {
      cancel.resolveEmpty(204);
      await Promise.resolve();
    });
    expect(screen.getByRole("button", { name: "Stop" })).toBeDisabled();
    act(() => {
      vi.advanceTimersByTime(FORCE_STOP_AFTER_MS);
    });
    expect(screen.getByRole("button", { name: "Force stop" })).toBeInTheDocument();
  });

  it("routes keyboard thread.stop through useStopRun without duplicates and shows Force stop", async () => {
    vi.useFakeTimers();
    const cancel = transport.defer("POST", "/api/runs/r1/cancel");
    const t1 = makeThread("t1", makeRun("r1", "t1"));
    render(<Composer thread={t1} engine={null} showContext />);

    const stopBtn = screen.getByRole("button", { name: "Stop" });
    await act(async () => {
      expect(runHandlers("thread.stop")).toBe(true);
      expect(runHandlers("thread.stop")).toBe(true);
      fireEvent.click(stopBtn);
      await Promise.resolve();
    });

    expect(transport.requestsFor("POST", "/api/runs/r1/cancel")).toHaveLength(1);
    expect(stopBtn).toBeDisabled();

    await act(async () => {
      cancel.resolveEmpty(204);
      await Promise.resolve();
    });

    act(() => {
      vi.advanceTimersByTime(FORCE_STOP_AFTER_MS);
    });
    expect(screen.getByRole("button", { name: "Force stop" })).toBeInTheDocument();
  });

  it("restores focus to the composer textarea on Stop while preserving unsaved draft text", async () => {
    useUi.setState({ drafts: { t1: "unsaved follow-up draft" } });
    const t1 = makeThread("t1", makeRun("r1", "t1"));
    const { rerender } = render(<Composer thread={t1} engine={null} showContext />);

    const textarea = screen.getByRole("textbox");
    const stopBtn = screen.getByRole("button", { name: "Stop" });
    stopBtn.focus();
    expect(stopBtn).toHaveFocus();

    fireEvent.click(stopBtn);
    expect(textarea).toHaveFocus();
    expect(textarea).toHaveValue("unsaved follow-up draft");

    // Also restore focus when the Stop button unmounts while holding focus (e.g. run finishes).
    const t1New = makeThread("t1", makeRun("r2", "t1"));
    rerender(<Composer thread={t1New} engine={null} showContext />);
    const nextStopBtn = screen.getByRole("button", { name: "Stop" });
    nextStopBtn.focus();
    expect(nextStopBtn).toHaveFocus();

    rerender(<Composer thread={makeThread("t1", null)} engine={null} showContext />);
    expect(textarea).toHaveFocus();
    expect(textarea).toHaveValue("unsaved follow-up draft");
  });

  it("syncs Stop state across sibling windows via BroadcastChannel without duplicate cancel requests", async () => {
    const origBC = globalThis.BroadcastChannel;
    const channels: FakeBroadcastChannel[] = [];
    class FakeBroadcastChannel {
      readonly name: string;
      onmessage: ((event: MessageEvent) => void) | null = null;
      closed = false;
      constructor(name: string) {
        this.name = name;
        channels.push(this);
      }
      postMessage(data: unknown) {
        if (this.closed) return;
        for (const peer of channels) {
          if (peer !== this && !peer.closed && peer.name === this.name) {
            peer.onmessage?.({ data } as MessageEvent);
          }
        }
      }
      close() {
        this.closed = true;
      }
    }
    globalThis.BroadcastChannel = FakeBroadcastChannel as unknown as typeof BroadcastChannel;
    resetStopRunRegistry();

    try {
      const sibling = new FakeBroadcastChannel(STOP_RUNS_CHANNEL);
      const received: unknown[] = [];
      sibling.onmessage = (event) => received.push(event.data);

      const t1 = makeThread("t1", makeRun("r1", "t1"));
      render(<Composer thread={t1} engine={null} showContext />);
      expect(screen.getByRole("button", { name: "Stop" })).toBeEnabled();

      // Sibling window initiates Stop for r1 -> local Stop immediately disables and ignores clicks.
      act(() => sibling.postMessage({ type: "begin", runId: "r1" }));
      expect(screen.getByRole("button", { name: "Stop" })).toBeDisabled();
      act(() => {
        fireEvent.click(screen.getByRole("button", { name: "Stop" }));
        expect(runHandlers("thread.stop")).toBe(true);
      });
      expect(transport.requestsFor("POST", "/api/runs/r1/cancel")).toHaveLength(0);

      // Sibling window's cancel fails -> local Stop re-enables for retry.
      act(() => sibling.postMessage({ type: "fail", runId: "r1" }));
      expect(screen.getByRole("button", { name: "Stop" })).toBeEnabled();

      // Local window clicks Stop -> broadcasts begin and complete to sibling window.
      const cancel = transport.defer("POST", "/api/runs/r1/cancel");
      fireEvent.click(screen.getByRole("button", { name: "Stop" }));
      await waitFor(() => expect(transport.requestsFor("POST", "/api/runs/r1/cancel")).toHaveLength(1));
      expect(received).toEqual([{ type: "begin", runId: "r1" }]);

      await act(async () => cancel.resolveEmpty(204));
      expect(received).toEqual([
        { type: "begin", runId: "r1" },
        { type: "complete", runId: "r1" },
      ]);
      expect(screen.getByRole("button", { name: "Stop" })).toBeDisabled();
    } finally {
      resetStopRunRegistry();
      if (origBC) globalThis.BroadcastChannel = origBC;
      else delete (globalThis as { BroadcastChannel?: unknown }).BroadcastChannel;
    }
  });

  it("auto-expires remote Stop locks after REMOTE_STOP_TTL_MS and ignores remote fail for an active local Stop", async () => {
    vi.useFakeTimers();
    const origBC = globalThis.BroadcastChannel;
    const channels: FakeBroadcastChannel[] = [];
    class FakeBroadcastChannel {
      readonly name: string;
      onmessage: ((event: MessageEvent) => void) | null = null;
      closed = false;
      constructor(name: string) {
        this.name = name;
        channels.push(this);
      }
      postMessage(data: unknown) {
        if (this.closed) return;
        for (const peer of channels) {
          if (peer !== this && !peer.closed && peer.name === this.name) {
            peer.onmessage?.({ data } as MessageEvent);
          }
        }
      }
      close() {
        this.closed = true;
      }
    }
    globalThis.BroadcastChannel = FakeBroadcastChannel as unknown as typeof BroadcastChannel;
    resetStopRunRegistry();

    try {
      const sibling = new FakeBroadcastChannel(STOP_RUNS_CHANNEL);
      const t1 = makeThread("t1", makeRun("r1", "t1"));
      render(<Composer thread={t1} engine={null} showContext />);

      // Remote begin disables Stop, then auto-expires after REMOTE_STOP_TTL_MS if sibling crashes.
      act(() => sibling.postMessage({ type: "begin", runId: "r1" }));
      expect(screen.getByRole("button", { name: "Stop" })).toBeDisabled();

      act(() => vi.advanceTimersByTime(REMOTE_STOP_TTL_MS - 1));
      expect(screen.getByRole("button", { name: "Stop" })).toBeDisabled();

      act(() => vi.advanceTimersByTime(1));
      expect(screen.getByRole("button", { name: "Stop" })).toBeEnabled();

      // Local Stop is in flight: a remote fail must NOT clear the local Stop lock.
      const cancel = transport.defer("POST", "/api/runs/r1/cancel");
      await act(async () => {
        fireEvent.click(screen.getByRole("button", { name: "Stop" }));
        await Promise.resolve();
      });
      expect(screen.getByRole("button", { name: "Stop" })).toBeDisabled();

      act(() => sibling.postMessage({ type: "fail", runId: "r1" }));
      expect(screen.getByRole("button", { name: "Stop" })).toBeDisabled();

      await act(async () => {
        cancel.resolveEmpty(204);
        await Promise.resolve();
      });
      expect(screen.getByRole("button", { name: "Stop" })).toBeDisabled();
    } finally {
      resetStopRunRegistry();
      if (origBC) globalThis.BroadcastChannel = origBC;
      else delete (globalThis as { BroadcastChannel?: unknown }).BroadcastChannel;
    }
  });

  it("offers Force stop after a sibling confirms Stop even if the local cancel hangs then fails", async () => {
    vi.useFakeTimers();
    resetStopRunRegistry();
    const post = vi.fn();
    let peer!: BroadcastChannel;
    vi.stubGlobal("BroadcastChannel", class {
      constructor(name: string) {
        if (name === STOP_RUNS_CHANNEL) peer = this as unknown as BroadcastChannel;
      }
      postMessage = post;
      close() {}
    });
    try {
      const cancel = transport.defer("POST", "/api/runs/r1/cancel");
      render(<Composer thread={makeThread("t1", makeRun("r1"))} engine={null} showContext />);
      await act(async () => { fireEvent.click(screen.getByRole("button", { name: "Stop" })); });
      expect(post).toHaveBeenCalledWith({ type: "begin", runId: "r1" });
      act(() => peer.onmessage?.(new MessageEvent("message", { data: { type: "complete", runId: "r1" } })));
      act(() => vi.advanceTimersByTime(FORCE_STOP_AFTER_MS));
      expect(screen.getByRole("button", { name: "Force stop" })).toBeEnabled();

      await act(async () => cancel.resolveError("internal", "Late local error", 500));
      expect(screen.queryByText(/Late local error/)).toBeNull();
      expect(post).not.toHaveBeenCalledWith({ type: "fail", runId: "r1" });
      expect(screen.getByRole("button", { name: "Force stop" })).toBeEnabled();
      expect(transport.requestsFor("POST", "/api/runs/r1/cancel")).toHaveLength(1);
    } finally {
      act(() => resetStopRunRegistry());
      vi.unstubAllGlobals();
    }
  });

  it("resets StopNotice late, forcing, and error state across runId/threadId changes and ignores stale forceStop settlements", async () => {
    vi.useFakeTimers();
    try {
      let rejectForce!: (error: unknown) => void;
      const pending = new Promise<unknown>((_resolve, reject) => {
        rejectForce = reject;
      });
      vi.spyOn(api, "forceStop").mockReturnValueOnce(pending);
      const view = render(<StopNotice threadId="t1" runId="r1" />);
      act(() => vi.advanceTimersByTime(FORCE_STOP_AFTER_MS));
      fireEvent.click(screen.getByRole("button", { name: "Force stop" }));
      expect(screen.getByRole("button", { name: "Force stopping..." })).toBeDisabled();

      view.rerender(<StopNotice threadId="t1" runId="r2" />);
      expect(screen.queryByRole("status")).toBeNull();

      await act(async () => {
        rejectForce(new ApiFailure("unavailable", "Old run failed.", 503));
        await Promise.resolve();
      });
      act(() => vi.advanceTimersByTime(FORCE_STOP_AFTER_MS));
      expect(screen.getByRole("status")).toHaveTextContent("Not responding. Force stop kills processes.");
      expect(screen.getByRole("button", { name: "Force stop" })).toBeEnabled();

      view.rerender(<StopNotice threadId="t2" runId="r2" />);
      expect(screen.queryByRole("status")).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });
});
