/**
 * Deterministic Web Cross-Layer Pilot Qualification Checks (#4438 / A06).
 *
 * Exercises LiveCrewBoard, WorkerStrip, WorkerPreviewTile, and useWorkerPreviewBindings
 * with a deterministic fake WebSocket and ResizeObserver harness (no live daemon or
 * Chromium processes).
 */
import { act, cleanup, render, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { CrewGoal } from "../../../../generated/CrewGoal";
import type { DelegatedBotSummary } from "../../../../generated/DelegatedBotSummary";
import type { ThreadChannelEvent } from "../../../../generated/ThreadChannelEvent";
import type { WorkerPointerEvent, WorkerPreviewFrame } from "../../../../ui/workerPreview/coordinateTransform";
import { LiveCrewBoard } from "./LiveCrewBoard";
import { applyLiveChannelEvent } from "./liveBoardModel";

const BASE_TIME = 1_760_000_000_000;

class FakeWebSocket {
  static instances: FakeWebSocket[] = [];
  readonly url: string;
  onmessage: ((event: MessageEvent) => void) | null = null;
  onclose: (() => void) | null = null;
  onerror: (() => void) | null = null;
  closed = false;

  constructor(url: string) {
    this.url = url;
    FakeWebSocket.instances.push(this);
  }
  emit(payload: unknown) {
    if (!this.closed) this.onmessage?.({ data: JSON.stringify(payload) } as MessageEvent);
  }
  close() {
    this.closed = true;
    this.onclose?.();
  }
}

class FakeResizeObserver {
  constructor(private readonly cb: ResizeObserverCallback) {}
  observe() { this.cb([], this as unknown as ResizeObserver); }
  unobserve() {}
  disconnect() {}
}

let origWebSocket: typeof WebSocket | undefined;
let origResizeObserver: typeof ResizeObserver | undefined;
let origClientWidth: PropertyDescriptor | undefined;
let origClientHeight: PropertyDescriptor | undefined;

beforeEach(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(BASE_TIME);
  FakeWebSocket.instances = [];
  origWebSocket = globalThis.WebSocket;
  origResizeObserver = globalThis.ResizeObserver;
  origClientWidth = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientWidth");
  origClientHeight = Object.getOwnPropertyDescriptor(HTMLElement.prototype, "clientHeight");
  globalThis.WebSocket = FakeWebSocket as unknown as typeof WebSocket;
  globalThis.ResizeObserver = FakeResizeObserver as unknown as typeof ResizeObserver;
  Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, value: 640 });
  Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, value: 400 });
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
  if (origWebSocket) globalThis.WebSocket = origWebSocket;
  else delete (globalThis as Record<string, unknown>).WebSocket;
  if (origResizeObserver) globalThis.ResizeObserver = origResizeObserver;
  else delete (globalThis as { ResizeObserver?: unknown }).ResizeObserver;
  if (origClientWidth) Object.defineProperty(HTMLElement.prototype, "clientWidth", origClientWidth);
  else delete (HTMLElement.prototype as { clientWidth?: number }).clientWidth;
  if (origClientHeight) Object.defineProperty(HTMLElement.prototype, "clientHeight", origClientHeight);
  else delete (HTMLElement.prototype as { clientHeight?: number }).clientHeight;
});

function makePilotGoal(): CrewGoal {
  return {
    id: "goal-4438",
    baseline_head: "786072650abc",
    baseline_branch: "main",
    checks: ["npm test"],
    origin: "https://github.com/orbyn/app",
    state: "active",
    created_at: "2026-12-21T05:00:00Z",
    updated_at: "2026-12-21T05:05:00Z",
    summary: null,
    plan: {
      objective: "Two-worker isolated pilot qualification",
      acceptance: "Isolated workers run in parallel without state leakage",
      delivery: "pr",
      steps: [
        { id: "s-code", title: "Patch API handler", kind: "work", depends_on: [] },
        { id: "s-browser-a", title: "Verify checkout flow A", kind: "work", depends_on: [] },
        { id: "s-browser-b", title: "Verify checkout flow B", kind: "work", depends_on: [] },
        { id: "s-blocked", title: "Merge release gate", kind: "review", depends_on: ["s-browser-a"] },
        { id: "s-check-fail", title: "Contract smoke check", kind: "check", depends_on: [] },
      ],
    },
    attempts: [
      {
        task_id: "t-code", step_id: "s-code", attempt_number: 1,
        bot_id: "bot-code", bot_name: "Builder", reason: "Editing api/handler.ts",
        state: "running", queued_at: "2026-12-21T05:00:00Z", started_at: "2026-12-21T05:01:00Z",
        ended_at: null, evidence: null, writer_head: "7860726",
      },
      {
        task_id: "t-browser-a", step_id: "s-browser-a", attempt_number: 1,
        bot_id: "bot-browser-a", bot_name: "Browser Alpha", reason: "Isolated browser A",
        state: "running", queued_at: "2026-12-21T05:00:30Z", started_at: "2026-12-21T05:01:30Z",
        ended_at: null, evidence: null,
      },
      {
        task_id: "t-browser-b", step_id: "s-browser-b", attempt_number: 1,
        bot_id: "bot-browser-b", bot_name: "Browser Beta", reason: "Isolated browser B",
        state: "running", queued_at: "2026-12-21T05:00:45Z", started_at: "2026-12-21T05:01:45Z",
        ended_at: null, evidence: null,
      },
      {
        task_id: "t-check-fail", step_id: "s-check-fail", attempt_number: 1,
        bot_id: "bot-qa", bot_name: "QA", reason: "Contract schema mismatch",
        state: "failed", queued_at: "2026-12-21T05:02:00Z", started_at: "2026-12-21T05:02:10Z",
        ended_at: "2026-12-21T05:02:40Z",
        evidence: "Failed check https://github.com/orbyn/app/actions/runs/443801",
      },
    ],
  };
}

function makePilotBots(browserAState: DelegatedBotSummary["state"] = "executing"): DelegatedBotSummary[] {
  return [
    {
      thread_id: "thread-4438", bot_id: "bot-code", bot_name: "Builder", role: "builder",
      face_shape: "circle", face_color: "#2563eb", state: "executing", status_label: "Editing",
      queue_depth: 0, owned_paths: ["src/api/handler.ts"], last_summary: "Patched handler",
      active_tool_calls: [{ id: "tc-1", kind: "run", label: "cargo test", running: true }],
      started_at: "2026-12-21T05:01:00Z",
      workspace: { workspace_id: "ws-code-1", mode: "code", generation: 1, checkout: "wt/builder-4438" },
    },
    {
      thread_id: "thread-4438", bot_id: "bot-browser-a", bot_name: "Browser Alpha", role: "tester",
      face_shape: "squircle", face_color: "#059669", state: browserAState, status_label: "Verifying A",
      queue_depth: 0, owned_paths: ["tests/e2e/checkout-a.spec.ts"], started_at: "2026-12-21T05:01:30Z",
      workspace: { workspace_id: "ws-browser-a", mode: "browser", generation: 2, preview_tab_id: "tab-alpha" },
    },
    {
      thread_id: "thread-4438", bot_id: "bot-browser-b", bot_name: "Browser Beta", role: "tester",
      face_shape: "hex", face_color: "#d97706", state: "executing", status_label: "Verifying B",
      queue_depth: 0, owned_paths: ["tests/e2e/checkout-b.spec.ts"], started_at: "2026-12-21T05:01:45Z",
      workspace: { workspace_id: "ws-browser-b", mode: "browser", generation: 3, preview_tab_id: "tab-beta" },
    },
  ];
}

function makeFrame(
  workspaceId: string,
  generation: number,
  surfaceId: string,
  sequence: number,
  jpeg: string | undefined = "QUxQSEE=",
  redacted = false,
  redactReason?: string,
): WorkerPreviewFrame {
  return {
    meta: {
      workspace_id: workspaceId, generation, surface_id: surfaceId, viewport_epoch: 1,
      sequence, captured_at_ms: BASE_TIME, width: 1280, height: 800,
      scroll_x: 0, scroll_y: 0, scale: 1, redacted, redact_reason: redactReason,
    },
    jpeg_base64: jpeg,
  };
}

function makePointer(
  workspaceId: string,
  generation: number,
  surfaceId: string,
  workerId: string,
  workerName: string,
  sequence: number,
  x: number,
  y: number,
  actionLabel = "Click Submit",
): WorkerPointerEvent {
  return {
    workspace_id: workspaceId, generation, surface_id: surfaceId, viewport_epoch: 1,
    sequence, captured_at_ms: BASE_TIME, x, y, width: 1280, height: 800, scale: 1,
    worker_id: workerId, worker_name: workerName, kind: "action_marker",
    phase: "click", acknowledged: true, action_label: actionLabel,
  };
}

function findSocket(tabId: string): FakeWebSocket {
  const match = FakeWebSocket.instances.find((ws) =>
    ws.url.includes(`/ws/preview/thread-4438/${tabId}/worker`),
  );
  if (!match) throw new Error(`Expected WebSocket for ${tabId}`);
  return match;
}

describe("A06 Two-Worker Pilot Qualification (#4438)", () => {
  it("isolates two simultaneous browser workers + a Code worker and rejects cross-worker injection", () => {
    const { container } = render(
      <LiveCrewBoard goal={makePilotGoal()} threadId="thread-4438" bots={makePilotBots()} />,
    );

    expect(FakeWebSocket.instances).toHaveLength(2);
    const socketA = findSocket("tab-alpha");
    const socketB = findSocket("tab-beta");

    act(() => {
      socketA.emit({ type: "frame", frame: makeFrame("ws-browser-a", 2, "tab-alpha", 1, "QUxQSEE=") });
      socketA.emit({ type: "pointer", pointer: makePointer("ws-browser-a", 2, "tab-alpha", "bot-browser-a", "Browser Alpha", 1, 320, 200) });
      socketB.emit({ type: "frame", frame: makeFrame("ws-browser-b", 3, "tab-beta", 1, "QkVUQQ==") });
      socketB.emit({ type: "pointer", pointer: makePointer("ws-browser-b", 3, "tab-beta", "bot-browser-b", "Browser Beta", 1, 960, 600) });
    });

    const tileA = container.querySelector<HTMLElement>('[data-workspace-id="ws-browser-a"]')!;
    const tileB = container.querySelector<HTMLElement>('[data-workspace-id="ws-browser-b"]')!;
    const codeCard = container.querySelector<HTMLElement>('[data-worker-card="bot-code"]')!;

    expect(tileA.querySelector<HTMLImageElement>("[data-worker-preview-image]")?.src).toContain("QUxQSEE=");
    expect(tileA.querySelector("[data-worker-preview-cursor]")?.textContent).toContain("Browser Alpha");
    expect(tileA.querySelector("[data-worker-preview-cursor]")?.textContent).toContain("Action marker");

    expect(tileB.querySelector<HTMLImageElement>("[data-worker-preview-image]")?.src).toContain("QkVUQQ==");
    expect(tileB.querySelector("[data-worker-preview-cursor]")?.textContent).toContain("Browser Beta");
    expect(tileB.querySelector("[data-worker-preview-cursor]")?.textContent).toContain("Action marker");

    expect(codeCard.querySelector('[data-code-summary="true"]')).not.toBeNull();
    expect(codeCard.querySelector("[data-worker-preview-cursor]")).toBeNull();
    expect(codeCard.querySelector("[data-worker-preview-tile]")).toBeNull();

    // Cross-worker frame/pointer injection (wrong workspace_id or stale generation) is rejected.
    act(() => {
      socketA.emit({ type: "frame", frame: makeFrame("ws-browser-b", 3, "tab-alpha", 2, "SU5KRUNU") });
      socketA.emit({ type: "frame", frame: makeFrame("ws-browser-a", 1, "tab-alpha", 3, "U1RBTEU=") });
      socketA.emit({ type: "pointer", pointer: makePointer("ws-browser-b", 3, "tab-alpha", "bot-browser-b", "Injected Beta", 2, 100, 100) });
    });

    expect(tileA.querySelector<HTMLImageElement>("[data-worker-preview-image]")?.src).toContain("QUxQSEE=");
    expect(tileA.querySelector("[data-worker-preview-cursor]")?.textContent).toContain("Browser Alpha");
    expect(tileA.querySelector("[data-worker-preview-cursor]")?.textContent).not.toContain("Injected Beta");
    expect(tileB.querySelector<HTMLImageElement>("[data-worker-preview-image]")?.src).toContain("QkVUQQ==");
    expect(tileB.querySelector("[data-worker-preview-cursor]")?.textContent).toContain("Browser Beta");
  });

  it("pauses Worker A only while Worker B continues receiving live frames and cursor updates", async () => {
    const user = userEvent.setup();
    const onPauseWorkerInput = vi.fn();
    const goal = makePilotGoal();

    const { container, rerender } = render(
      <LiveCrewBoard goal={goal} threadId="thread-4438" bots={makePilotBots()} onPauseWorkerInput={onPauseWorkerInput} />,
    );

    const socketA = findSocket("tab-alpha");
    const socketB = findSocket("tab-beta");

    const workerACard = container.querySelector<HTMLElement>('[data-worker-card="bot-browser-a"]')!;
    await user.click(within(workerACard).getByRole("button", { name: /Browser Alpha/i }));
    await user.click(within(container).getByRole("button", { name: /^Pause$/i }));
    await user.click(container.querySelector<HTMLButtonElement>('[data-pause-action="stop-worker"]')!);

    expect(onPauseWorkerInput).toHaveBeenCalledTimes(1);
    expect(onPauseWorkerInput).toHaveBeenCalledWith("bot-browser-a");

    rerender(
      <LiveCrewBoard goal={goal} threadId="thread-4438" bots={makePilotBots("paused")} onPauseWorkerInput={onPauseWorkerInput} />,
    );

    expect(socketA.closed).toBe(true);
    expect(socketB.closed).toBe(false);
    expect(container.querySelector('[data-workspace-id="ws-browser-a"]')?.getAttribute("data-preview-paused")).toBe("true");

    act(() => {
      socketB.emit({ type: "frame", frame: makeFrame("ws-browser-b", 3, "tab-beta", 2, "TElWRUI=") });
      socketB.emit({ type: "pointer", pointer: makePointer("ws-browser-b", 3, "tab-beta", "bot-browser-b", "Browser Beta", 2, 700, 350) });
    });

    const tileB = container.querySelector<HTMLElement>('[data-workspace-id="ws-browser-b"]')!;
    expect(tileB.getAttribute("data-preview-paused")).toBe("false");
    expect(tileB.querySelector<HTMLImageElement>("[data-worker-preview-image]")?.src).toContain("TElWRUI=");
    expect(tileB.querySelector("[data-worker-preview-cursor]")?.textContent).toContain("Browser Beta");
  });

  it("enforces privacy redaction shields without leaking action labels and recovers monotonically on reconnect", () => {
    const goal = makePilotGoal();
    const initialBots = makePilotBots();
    const { container, rerender } = render(
      <LiveCrewBoard goal={goal} threadId="thread-4438" bots={initialBots} />,
    );
    const socketA = findSocket("tab-alpha");

    act(() => {
      socketA.emit({ type: "frame", frame: makeFrame("ws-browser-a", 2, "tab-alpha", 1, "QUxQSEE=") });
      socketA.emit({ type: "pointer", pointer: makePointer("ws-browser-a", 2, "tab-alpha", "bot-browser-a", "Browser Alpha", 1, 500, 300, "Click Sign In") });
    });

    const tileA = container.querySelector<HTMLElement>('[data-workspace-id="ws-browser-a"]')!;
    expect(tileA.querySelector("[data-worker-preview-image]")).not.toBeNull();
    expect(tileA.querySelector("[data-worker-preview-cursor]")).not.toBeNull();

    act(() => {
      socketA.emit({ type: "frame", frame: makeFrame("ws-browser-a", 2, "tab-alpha", 2, undefined, true, "Private auth origin hidden") });
      socketA.emit({ type: "pointer", pointer: makePointer("ws-browser-a", 2, "tab-alpha", "bot-browser-a", "Browser Alpha", 2, 510, 310, "Type secret password") });
    });

    expect(tileA.querySelector("[data-worker-preview-image]")).toBeNull();
    expect(tileA.querySelector("[data-worker-preview-cursor]")).toBeNull();
    expect(tileA.querySelector("[data-worker-action-fallback]")).toBeNull();
    expect(tileA.querySelector("[data-worker-preview-redacted]")?.textContent).toContain("Private auth origin hidden");
    expect(tileA.textContent).not.toContain("Type secret password");
    expect(tileA.textContent).not.toContain("Click Sign In");

    // Reconnect monotonic seq guard with real typed ThreadChannelEvent payloads rejects stale/duplicate events.
    const makeChannelEvent = (seq: number, bots: DelegatedBotSummary[]): ThreadChannelEvent => ({
      thread_id: "thread-4438",
      state: "dispatched",
      bots,
      timestamp: "2026-12-21T05:06:00Z",
      seq,
    });
    const ev10 = makeChannelEvent(10, initialBots);
    const ev11 = makeChannelEvent(11, makePilotBots("paused"));

    const r1 = applyLiveChannelEvent(null, ev10);
    expect(r1).toMatchObject({ accepted: true, nextSeq: 10 });
    expect(applyLiveChannelEvent(r1.nextSeq, ev10)).toEqual({ accepted: false, nextSeq: 10, event: null });
    expect(applyLiveChannelEvent(r1.nextSeq, makeChannelEvent(9, initialBots))).toEqual({
      accepted: false,
      nextSeq: 10,
      event: null,
    });
    const r2 = applyLiveChannelEvent(r1.nextSeq, ev11);
    expect(r2).toMatchObject({ accepted: true, nextSeq: 11 });

    const initialWorkerCount = container.querySelectorAll("[data-worker-card]").length;
    expect(initialWorkerCount).toBe(4);

    // Applying the accepted reconnect event updates Worker A without duplicating worker cards.
    rerender(<LiveCrewBoard goal={goal} threadId="thread-4438" bots={r2.event!.bots} />);
    expect(container.querySelectorAll("[data-worker-card]")).toHaveLength(initialWorkerCount);
    expect(container.querySelector('[data-workspace-id="ws-browser-a"]')?.getAttribute("data-preview-paused")).toBe("true");
  });

  it("surfaces blocked task reason and failing check deep link immediately on a single LiveCrewBoard render", () => {
    const onSelectStep = vi.fn();

    const { container } = render(
      <LiveCrewBoard
        goal={makePilotGoal()}
        threadId="thread-4438"
        bots={makePilotBots()}
        onSelectStep={onSelectStep}
      />,
    );

    const blockedCard = container.querySelector<HTMLElement>('[data-task-id="s-blocked"]')!;
    expect(blockedCard.getAttribute("data-evidence-state")).toBe("waiting");
    expect(blockedCard.textContent).toContain("Waiting");
    expect(blockedCard.querySelector('[data-dependency-chip="true"]')?.textContent).toContain(
      "Blocked by Verify checkout flow A",
    );

    const failedCard = container.querySelector<HTMLElement>('[data-task-id="s-check-fail"]')!;
    expect(failedCard.getAttribute("data-evidence-state")).toBe("failed");
    expect(failedCard.textContent).toContain("Failed");
    expect(failedCard.querySelector<HTMLAnchorElement>('a[data-deep-link="check"]')?.href).toBe(
      "https://github.com/orbyn/app/actions/runs/443801",
    );

    // Both diagnostics are visible directly on the board without step drill-down or route navigation.
    expect(onSelectStep).not.toHaveBeenCalled();
  });
});
