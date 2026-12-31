import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as client from "../../../../api/client";
import { ActivityRecords, RecordDestination } from "../ActivityRecords";

afterEach(() => { vi.restoreAllMocks(); });

const rectOf = (left: number, top: number, width: number, height: number): DOMRect =>
  ({ x: left, y: top, left, top, width, height, right: left + width, bottom: top + height, toJSON: () => ({}) }) as DOMRect;

async function withZoomViewport(scale: number, innerHeight: number, run: () => Promise<void>) {
  const prevZoom = document.documentElement.style.getPropertyValue("zoom");
  const prevHeight = window.innerHeight;
  document.documentElement.style.setProperty("zoom", String(scale));
  Object.defineProperty(window, "innerHeight", { configurable: true, value: innerHeight });
  try { await run(); } finally {
    if (prevZoom) document.documentElement.style.setProperty("zoom", prevZoom);
    else document.documentElement.style.removeProperty("zoom");
    Object.defineProperty(window, "innerHeight", { configurable: true, value: prevHeight });
  }
}

function mockElementScroller(el: HTMLElement, opts: { initialTop: number; clientHeight: number; scrollHeight: number; top?: number; height?: number }) {
  let scrollTop = opts.initialTop;
  const saved = (["clientHeight", "scrollHeight", "scrollTop"] as const).map((key) => [key, Object.getOwnPropertyDescriptor(el, key)] as const);
  const origRect = el.getBoundingClientRect;
  Object.defineProperty(el, "clientHeight", { configurable: true, value: opts.clientHeight });
  Object.defineProperty(el, "scrollHeight", { configurable: true, value: opts.scrollHeight });
  Object.defineProperty(el, "scrollTop", {
    configurable: true,
    get: () => scrollTop,
    set: (next: number) => { scrollTop = Math.min(Math.max(0, opts.scrollHeight - opts.clientHeight), Math.max(0, next)); },
  });
  if (opts.top !== undefined && opts.height !== undefined) el.getBoundingClientRect = () => rectOf(0, opts.top!, 320, opts.height!);
  return {
    getTop: () => scrollTop,
    restore: () => {
      for (const [key, desc] of saved) {
        if (desc) Object.defineProperty(el, key, desc);
        else Reflect.deleteProperty(el, key);
      }
      el.getBoundingClientRect = origRect;
    },
  };
}

async function withRootScroller(opts: { initialTop: number; clientHeight: number; scrollHeight: number }, run: (getTop: () => number) => Promise<void>) {
  const origScrollingEl = Object.getOwnPropertyDescriptor(document, "scrollingElement");
  Object.defineProperty(document, "scrollingElement", { configurable: true, value: document.documentElement });
  const scroller = mockElementScroller(document.documentElement, opts);
  try { await run(scroller.getTop); } finally {
    scroller.restore();
    if (origScrollingEl) Object.defineProperty(document, "scrollingElement", origScrollingEl);
    else Reflect.deleteProperty(document, "scrollingElement");
  }
}

const maintenancePayload = () => ({
  projectId: "p1",
  features: [{
    id: "feat-smoke", projectId: "p1", featureKey: "smoke", title: "Smoke test passed", healthState: "restored",
    watcherEnabled: false, boundDecisionIds: ["dec-theme"], boundCheckIds: ["chk-smoke"], boundPaths: [], boundDesignFrames: [],
    repairAttemptsForRev: 0, createdAt: "2026-11-07T15:00:00Z", updatedAt: "2026-11-07T15:00:00Z",
  }],
});

const decisionsPayload = () => ({
  projectId: "p1",
  decisions: [{
    id: "dec-theme", projectId: "p1", domain: "preferences", title: "Theme rule", currentVersionId: "dec-theme-v1",
    currentVersion: {
      id: "dec-theme-v1", decisionId: "dec-theme", versionNum: 1n, ruleSummary: "Persist workspace theme.", choiceKind: "custom",
      rationale: "Keep rule.", assumptions: [], invalidationConditions: [], lifecycleState: "applicable" as const,
      sourceKind: "person_direct" as const, originRevision: "a41c9e2", approvedBy: "person", createdAt: "2026-11-07T15:00:00Z", scopes: [], evidence: [],
    },
    versions: [], createdAt: "2026-11-07T15:00:00Z", updatedAt: "2026-11-07T15:00:00Z",
  }],
});

const recordDefaults = (): Record<string, () => unknown> => ({
  "GET /api/crew/projects/p1/briefing": () => ({ projectId: "p1", unresolvedBlockers: [{ id: "b1", title: "Blocker" }], decisionsNeedingAttention: [], routines: [], pausedRoutineReceipts: [], pausedCheckpoints: [], discoveredRegressions: [], verifiedOutcomes: [], recommendedNextActions: [] }),
  "GET /api/crew/projects/p1/continuity": () => ({ projectId: "p1", checkpoints: [{ id: "c1", objective: "Export", interruptionReason: "Builder paused", status: "paused_for_owner" }], activeHolds: [], policies: [{ mode: "strict" }] }),
  "GET /api/crew/projects/p1/profile": () => ({ project_id: "p1", roster: [{ id: "builder", enabled: true }] }),
  "GET /api/crew/projects/p1/workspaces": () => ({ projectId: "p1", workspaces: [], grants: [], takeovers: [] }),
  "GET /api/crew/projects/p1/always-on": () => ({ projectId: "p1", observations: [], runnerLeases: [] }),
  "GET /api/crew/projects/p1/reality": () => ({ projectId: "p1", runs: [] }),
  "GET /api/crew/projects/p1/maintenance": maintenancePayload,
});

describe("Crew Activity scroll reveal (UX-643 and UX-644)", () => {
  it("UX-643: reveals offscreen Back to Feature health under zoom 1.25 when opening a bound decision", async () => {
    const user = userEvent.setup();
    let releaseDecisions!: () => void;
    const decisionsGate = new Promise<void>((resolve) => { releaseDecisions = resolve; });
    vi.spyOn(client, "request").mockImplementation(async (method, path) => {
      if (method === "GET" && path === "/api/crew/projects/p1/maintenance") return maintenancePayload();
      if (method === "GET" && path === "/api/crew/projects/p1/decisions") { await decisionsGate; return decisionsPayload(); }
      throw new Error(`unexpected ${method} ${path}`);
    });

    await withZoomViewport(1.25, 844, async () => {
      const { container } = render(<div className="ch-body" style={{ overflowY: "auto" }}><RecordDestination projectId="p1" destination="feature-health" onBack={vi.fn()} /></div>);
      const scroller = mockElementScroller(container.querySelector<HTMLElement>(".ch-body")!, { initialTop: 180, clientHeight: 675, scrollHeight: 1100, top: 0, height: 844 });
      try {
        await user.click(await screen.findByRole("button", { name: "View bound decision: Smoke test passed" }));
        const decisionBack = await screen.findByRole("button", { name: "Back to Feature health" });
        decisionBack.getBoundingClientRect = () => rectOf(15, -70 - (scroller.getTop() - 180) * 1.25, 130, 32.5);
        await act(async () => { releaseDecisions(); });
        await screen.findByText("Theme rule");
        expect(decisionBack).toHaveFocus();
        expect(scroller.getTop()).toBeCloseTo(114, 2);
        expect(decisionBack.getBoundingClientRect().top).toBeCloseTo(12.5, 1);
      } finally { scroller.restore(); }
    });
  });

  it.each([1.25, 0.875] as const)("UX-643: reveals clipped Back to Activity on sibling views at zoom %s without fallback and skips when focus moves", async (scale) => {
    const scrollIntoView = vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(() => undefined);
    let release!: () => void;
    let gate = new Promise<void>((resolve) => { release = resolve; });
    vi.spyOn(client, "request").mockImplementation(async (method, path) => {
      if (method === "GET" && (path === "/api/crew/projects/p1/reality" || path === "/api/crew/projects/p1/briefing")) {
        await gate;
        return path.endsWith("briefing") ? recordDefaults()["GET /api/crew/projects/p1/briefing"]!() : { projectId: "p1", runs: [] };
      }
      throw new Error(`unexpected ${method} ${path}`);
    });

    await withZoomViewport(scale, 844, async () => {
      for (const [dest, moveFocusAway] of [["compare", false], ["while-away", false], ["compare", true]] as const) {
        gate = new Promise<void>((resolve) => { release = resolve; });
        scrollIntoView.mockClear();
        await withRootScroller({ initialTop: 140, clientHeight: 844, scrollHeight: 1400 }, async (getRootTop) => {
          const view = render(<><button type="button">Outside</button><RecordDestination projectId="p1" destination={dest} onBack={vi.fn()} /></>);
          const back = screen.getByRole("button", { name: "Back to Activity" });
          const outside = screen.getByRole("button", { name: "Outside" });
          let settled = false;
          back.getBoundingClientRect = () => rectOf(15, (settled ? -5 : 20) - (getRootTop() - 140), 77, 32.5);
          if (moveFocusAway) outside.focus();
          settled = true;
          await act(async () => { release(); });
          if (moveFocusAway) {
            expect(outside).toHaveFocus();
            expect(getRootTop()).toBe(140);
          } else {
            expect(back).toHaveFocus();
            expect(getRootTop()).toBeCloseTo(140 - (5 + 10 * scale), 2);
            expect(back.getBoundingClientRect().top).toBeCloseTo(10 * scale, 1);
            expect(scrollIntoView).not.toHaveBeenCalled();
          }
          view.unmount();
        });
      }
    });
  });

  it.each([1.25, 0.875] as const)("UX-644: reveals Open feature health detail after sibling receipts expand at zoom %s without fallback, unless focus moved", async (scale) => {
    const scrollIntoView = vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(() => undefined);
    await withZoomViewport(scale, 844, async () => {
      for (const moveFocusAway of [false, true]) {
        let releaseContinuity!: () => void;
        const continuityGate = new Promise<void>((resolve) => { releaseContinuity = resolve; });
        let continuitySettled = false;
        const defaults = recordDefaults();
        vi.spyOn(client, "request").mockImplementation(async (method, path) => {
          const key = `${method} ${path}`;
          if (key === "GET /api/crew/projects/p1/continuity") { await continuityGate; continuitySettled = true; }
          const handler = defaults[key];
          if (!handler) throw new Error(`unexpected ${key}`);
          return handler();
        });

        await withRootScroller({ initialTop: 0, clientHeight: 844, scrollHeight: 1600 }, async (getRootTop) => {
          let returning: string | null = "feature-health";
          const onOpenerReady = (dest: string, button: HTMLButtonElement) => {
            if (returning !== dest) return;
            returning = null;
            button.focus({ preventScroll: true });
          };
          const view = render(<><button type="button">Reviewer</button><ActivityRecords projectId="p1" onOpenerReady={onOpenerReady} /></>);
          const opener = await screen.findByRole("button", { name: "Open feature health detail" });
          const pushedTop = scale === 1.25 ? 900.69 : 860;
          opener.getBoundingClientRect = () => rectOf(236.5, (continuitySettled ? pushedTop : 750) - getRootTop(), 57.5, 30);
          expect(opener).toHaveFocus();
          expect(getRootTop()).toBe(0);

          const reviewer = screen.getByRole("button", { name: "Reviewer" });
          if (moveFocusAway) reviewer.focus();
          scrollIntoView.mockClear();
          await act(async () => { releaseContinuity(); });
          await screen.findByText(/Builder paused/);

          if (moveFocusAway) {
            expect(reviewer).toHaveFocus();
            expect(getRootTop()).toBe(0);
          } else {
            expect(opener).toHaveFocus();
            await waitFor(() => expect(opener.getBoundingClientRect().bottom).toBeCloseTo(844 - 10 * scale, 1));
            expect(getRootTop()).toBeCloseTo(pushedTop + 30 + 10 * scale - 844, 2);
            expect(scrollIntoView).not.toHaveBeenCalled();
          }
          view.unmount();
        });
      }
    });
  });
});
