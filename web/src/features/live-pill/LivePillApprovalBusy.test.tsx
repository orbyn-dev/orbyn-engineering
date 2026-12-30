import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { LivePillView } from "./LivePillView";
import { shouldClearBusyApprovalOnSync, type LivePillSnapshot } from "./livePillModel";

function installMockTauriBridge(
  onApprovalDecide?: () => Promise<unknown>,
) {
  const listeners = new Map<string, (event: unknown) => void>();
  const callbacks = new Map<number, (event: unknown) => void>();
  let nextCb = 1;

  const invoke = vi.fn((command: string, args?: Record<string, unknown>) => {
    if (command === "plugin:event|listen" && args) {
      const cb = callbacks.get(Number(args.handler));
      if (cb) listeners.set(String(args.event), cb);
      return Promise.resolve(Number(args.handler));
    }
    if (
      command === "live_pill_action" &&
      (args?.action as { kind?: string } | undefined)?.kind === "approval_decide" &&
      onApprovalDecide
    ) {
      return onApprovalDecide();
    }
    if (command === "live_pill_state") {
      return Promise.resolve({ visible: true, mode: "ready" });
    }
    return Promise.resolve(null);
  });

  (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {
    invoke,
    transformCallback: (cb: (event: unknown) => void) => {
      const id = nextCb++;
      callbacks.set(id, cb);
      return id;
    },
    unregisterCallback: (id: number) => {
      callbacks.delete(id);
    },
  };

  return {
    invoke,
    listeners,
    emitSync: (payload: Partial<LivePillSnapshot>) => {
      act(() => {
        listeners.get("live-pill://sync")?.({ payload });
      });
    },
  };
}

function approvalDecideCalls(invoke: ReturnType<typeof vi.fn>) {
  return invoke.mock.calls.filter(
    ([cmd, args]) =>
      cmd === "live_pill_action" &&
      (args?.action as { kind?: string } | undefined)?.kind === "approval_decide",
  );
}

function expectButtonsDisabled(disabled: boolean) {
  for (const label of ["Reject", "Allow once", "Always allow"]) {
    const btn = screen.getByRole("button", { name: label });
    if (disabled) expect(btn).toBeDisabled();
    else expect(btn).toBeEnabled();
  }
}

describe("LivePillView approval busy tracking", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
  });

  afterEach(() => {
    cleanup();
    vi.useRealTimers();
    delete (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__;
    vi.restoreAllMocks();
  });

  it("clears busy only for relevant sync transitions", () => {
    const same = { id: "ap-1", appName: "Terminal", actionSummary: "Run" };
    expect(shouldClearBusyApprovalOnSync(null, { pendingApproval: null })).toBe(false);
    expect(shouldClearBusyApprovalOnSync("ap-1", { voiceCaption: "Hello" })).toBe(false);
    expect(shouldClearBusyApprovalOnSync("ap-1", { pendingApproval: same, decisionError: null })).toBe(false);
    expect(shouldClearBusyApprovalOnSync("ap-1", { decisionError: "Failed. Try again." })).toBe(true);
    expect(shouldClearBusyApprovalOnSync("ap-1", { pendingApproval: { ...same, id: "ap-2" }, decisionError: null })).toBe(true);
    expect(shouldClearBusyApprovalOnSync("ap-1", { pendingApproval: null, decisionError: null })).toBe(true);
  });

  it("keeps choices locked across same-ID full snapshots, pause snapshots, and caption updates during delayed decisions", async () => {
    let resolveDecision!: (val: unknown) => void;
    const { invoke, listeners, emitSync } = installMockTauriBridge(
      () => new Promise((resolve) => { resolveDecision = resolve; }),
    );
    const pendingApproval = {
      id: "ap-delay-1",
      appName: "Terminal",
      appId: "terminal",
      bundleOrAumid: "com.apple.Terminal",
      actionSummary: "Run integration tests",
    };

    render(
      <LivePillView
        initialState={{ mode: "approval", computerActive: true, computerAppName: "Terminal", pendingApproval }}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "Allow once" }));
    fireEvent.click(screen.getByRole("button", { name: "Reject" }));
    expect(approvalDecideCalls(invoke)).toHaveLength(1);
    expectButtonsDisabled(true);

    // Same-ID full snapshot with decisionError: null preserves the lock.
    emitSync({
      mode: "approval",
      pendingApproval: { ...pendingApproval },
      computerActive: true,
      computerPaused: false,
      voiceCaption: "Transcript updated while deciding",
      decisionError: null,
    });
    expectButtonsDisabled(true);
    fireEvent.click(screen.getByRole("button", { name: "Always allow" }));
    expect(approvalDecideCalls(invoke)).toHaveLength(1);

    // Pause snapshot with the same approval ID preserves the lock and sends zero duplicates.
    emitSync({
      mode: "approval",
      pendingApproval: { ...pendingApproval },
      computerActive: true,
      computerPaused: true,
      pauseReason: "Paused — pointer moved",
      decisionError: null,
    });
    expectButtonsDisabled(true);
    fireEvent.click(screen.getByRole("button", { name: "Reject" }));
    expect(approvalDecideCalls(invoke)).toHaveLength(1);

    // Caption-only partial update and transcript event preserve the lock.
    emitSync({ voiceCaption: "Partial caption update" });
    act(() => {
      listeners.get("orbyn://voice-transcript")?.({
        payload: { text: "Live speech", is_final: false, vad_active: true, audio_level: 0.4 },
      });
    });
    expectButtonsDisabled(true);

    // Resolving the IPC dispatch without clearing pendingApproval keeps choices locked.
    await act(async () => {
      resolveDecision(null);
      await Promise.resolve();
    });
    emitSync({
      mode: "approval",
      pendingApproval: { ...pendingApproval },
      computerActive: true,
      computerPaused: true,
      decisionError: null,
    });
    expectButtonsDisabled(true);

    // Dismissal/completion clears pendingApproval and exits approval mode cleanly.
    emitSync({
      mode: "ready",
      pendingApproval: null,
      computerActive: false,
      computerPaused: false,
      pauseReason: null,
      decisionError: null,
    });
    expect(screen.getByTestId("live-pill")).toHaveAttribute("data-mode", "ready");
    expect(screen.queryByRole("button", { name: "Allow once" })).toBeNull();
  });

  it("clears busy for a replacement approval ID and ignores late rejection of the replaced request", async () => {
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => undefined);
    let rejectFirst!: (reason: unknown) => void;
    let callCount = 0;
    const { invoke, emitSync } = installMockTauriBridge(() => {
      callCount += 1;
      return callCount === 1
        ? new Promise((_resolve, reject) => { rejectFirst = reject; })
        : Promise.resolve(null);
    });

    render(
      <LivePillView
        initialState={{
          mode: "approval",
          computerActive: true,
          pendingApproval: { id: "ap-replace-1", appName: "Figma", actionSummary: "Click Export" },
        }}
      />,
    );

    fireEvent.click(screen.getByRole("button", { name: "Allow once" }));
    expectButtonsDisabled(true);

    emitSync({
      mode: "approval",
      computerActive: true,
      computerPaused: false,
      pendingApproval: { id: "ap-replace-2", appName: "Finder", actionSummary: "Open folder" },
      decisionError: null,
    });
    expect(screen.getByText("Open folder")).toBeVisible();
    expectButtonsDisabled(false);

    fireEvent.click(screen.getByRole("button", { name: "Reject" }));
    expect(invoke).toHaveBeenCalledWith("live_pill_action", {
      action: expect.objectContaining({ kind: "approval_decide", approvalId: "ap-replace-2", decision: "reject" }),
    });
    expectButtonsDisabled(true);

    await act(async () => {
      rejectFirst(new Error("late failure for old request"));
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.queryByRole("alert")).toBeNull();
    expectButtonsDisabled(true);
    errorSpy.mockRestore();
  });

  it("re-enables cleanly when the delayed decision promise rejects and clears busy on abort", async () => {
    const errorSpy = vi.spyOn(console, "error").mockImplementation(() => undefined);
    let rejectFirst!: (reason: unknown) => void;
    let callCount = 0;
    const { invoke, listeners, emitSync } = installMockTauriBridge(() => {
      callCount += 1;
      return callCount === 1
        ? new Promise((_resolve, reject) => { rejectFirst = reject; })
        : new Promise(() => undefined);
    });
    const pendingApproval = { id: "ap-retry-1", appName: "Terminal", actionSummary: "Run deploy check" };

    render(
      <LivePillView initialState={{ mode: "approval", computerActive: true, pendingApproval }} />,
    );

    fireEvent.click(screen.getByRole("button", { name: "Allow once" }));
    emitSync({
      mode: "approval",
      pendingApproval: { ...pendingApproval },
      computerActive: true,
      computerPaused: true,
      decisionError: null,
    });
    expectButtonsDisabled(true);

    await act(async () => {
      rejectFirst(new Error("ipc timeout"));
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.getByRole("alert")).toHaveTextContent("Couldn't send decision to Orbyn. Try again.");
    expectButtonsDisabled(false);

    fireEvent.click(screen.getByRole("button", { name: "Always allow" }));
    expect(invoke).toHaveBeenLastCalledWith("live_pill_action", {
      action: expect.objectContaining({ kind: "approval_decide", approvalId: "ap-retry-1", decision: "always_allow" }),
    });
    expect(screen.queryByRole("alert")).toBeNull();
    expectButtonsDisabled(true);

    act(() => {
      listeners.get("computer:aborted")?.({});
    });
    expect(screen.getByTestId("live-pill")).toHaveAttribute("data-mode", "ready");

    emitSync({
      mode: "approval",
      computerActive: true,
      pendingApproval: { ...pendingApproval },
      decisionError: null,
    });
    expectButtonsDisabled(false);
    errorSpy.mockRestore();
  });
});
