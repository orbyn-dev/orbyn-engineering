import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { EngineStatus, QueuedMessage, Thread } from "../../../../../api/types";
import type { ThreadSessionView } from "../../../../../generated/ThreadSessionView";
import { createMockApi } from "../../../../../../mock/api.ts";
import { clearCrewPreviewOnProbeFailure, setCrewPreviewFromInfo, useConnection, watchConnection } from "../../../../../product/state/connection";
import { installMockFetch } from "../../../../../test-support";
import { refreshThreadSession, resetThreadSessionStoreForTests } from "../../../session-plan/threadSessionStore";
import { ComposerBannersStack } from "../ComposerBannersStack";

afterEach(() => {
  vi.restoreAllMocks(); vi.unstubAllGlobals(); resetThreadSessionStoreForTests();
  useConnection.setState({ crewPreview: false, crewPreviewUncertain: false, offline: false, serviceDown: false });
});

const THREAD: Thread = {
  id: "t-interrupted", project_id: "p-app", title: "Backfill", engine: "local", model: "default",
  cwd: "/w", worktree: null, skill_profile: null, scratch: false, active_run: null,
  last_run_state: "interrupted", created_at: "", updated_at: "",
};
const ENGINE = { id: "local", name: "Local", installed: true, capabilities: {} } as unknown as EngineStatus;
const QUEUED_HELD: QueuedMessage[] = [{
  id: "q-held-interrupted", thread_id: "t-interrupted", prompt: "Backfill audit rows.",
  attachment_ids: [], held: true, created_at: "",
}];

const bannersEl = (o: { thread?: Thread; side?: boolean; queued?: QueuedMessage[] } = {}) => (
  <ComposerBannersStack
    thread={o.thread ?? THREAD} engine={ENGINE} error={null} busy={false} canSteer={false}
    runId={null} stoppedRun={null} queued={o.queued ?? QUEUED_HELD} side={o.side ?? false}
    stashes={[]} stashOpen={false} limitsOpen={false} hostLine={null} gateCards={null} crewSetupBanner={null}
    onReloadQueue={vi.fn()} onQueueSaved={vi.fn()} onQueueReordered={vi.fn()} onQueueClose={vi.fn()}
    steeringQueue={false} isSteeringQueue={() => false} acquireSteerQueue={() => null}
    onEditingQueueChange={vi.fn()} onReorderingQueueChange={vi.fn()}
    onCloseLimits={vi.fn()} onRestoreStash={vi.fn()} onDeleteStash={vi.fn()} onCloseStash={vi.fn()}
  />
);
const renderBanners = (o?: { thread?: Thread; side?: boolean; queued?: QueuedMessage[] }) => render(bannersEl(o));
const jsonOk = (body: unknown) => new Response(JSON.stringify(body), { status: 200, headers: { "Content-Type": "application/json" } });
const jsonErr = (message: string, status = 500) => new Response(JSON.stringify({ message }), { status });
const expectGuarded = () => {
  expect(screen.queryByRole("button", { name: "Resume" })).not.toBeInTheDocument();
  expect(screen.queryByRole("button", { name: /Send now:/ })).not.toBeInTheDocument();
};
const expectClear = async () => {
  expect(await screen.findByRole("button", { name: "Resume" })).toBeEnabled();
  expect(screen.getByRole("button", { name: /Send now:/ })).toBeEnabled();
};

function sessionFixture(scenario: "crew" | "crew-crash-loop"): ThreadSessionView {
  const api = createMockApi({ stepMs: 0 });
  api.reset(scenario);
  return api.handle("GET", "/api/crew/threads/t-interrupted/session").body as ThreadSessionView;
}

function stubSessionFetch(onSession: (step: number, signal?: AbortSignal) => Promise<Response> | Response, onMutation?: () => void) {
  installMockFetch();
  const baseFetch = globalThis.fetch;
  let step = 0;
  vi.stubGlobal("fetch", vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    if ((init?.method ?? "GET") === "POST" && (url.includes("/queue/resume") || url.includes("/send-now"))) onMutation?.();
    if (url.includes("/api/crew/threads/t-interrupted/session")) { step += 1; return Promise.resolve(onSession(step, init?.signal ?? undefined)); }
    return baseFetch(input, init);
  }));
  return () => step;
}

describe("UX-996 held queue session-status guard", () => {
  it("guards Resume and Send now across loading, stale disconnected, held worker, and reconnect reconfirmation", async () => {
    const user = userEvent.setup();
    const clearView = sessionFixture("crew");
    const heldView = sessionFixture("crew-crash-loop");
    let resolveStep1!: (res: Response) => void;
    let resolveReconnect!: (res: Response) => void;
    let queueMutations = 0;
    const steps = stubSessionFetch((step) => {
      if (step === 1) return new Promise((r) => { resolveStep1 = r; });
      if (step === 2) return jsonErr("Service disconnected");
      if (step === 3) return jsonOk(heldView);
      if (step === 4) return jsonOk(clearView);
      return new Promise((r) => { resolveReconnect = r; });
    }, () => { queueMutations += 1; });

    useConnection.setState({ crewPreview: true });
    renderBanners();
    await waitFor(() => expect(steps()).toBe(1));
    expectGuarded();
    expect(screen.getByRole("status")).toHaveTextContent(/checking whether a task needs attention/i);
    expect(screen.getByRole("button", { name: /^Edit:/ })).toBeEnabled();
    expect(screen.getByRole("button", { name: /^Remove:/ })).toBeEnabled();

    await act(async () => resolveStep1(jsonOk(clearView)));
    await expectClear();

    await act(async () => { await refreshThreadSession(THREAD.id, { force: true }); });
    await waitFor(() => expect(steps()).toBe(2));
    await waitFor(expectGuarded);
    await user.click(screen.getByRole("button", { name: "Check again" }));
    await waitFor(() => expect(steps()).toBe(3));
    expect(await screen.findByRole("button", { name: "Inspect held task" })).toBeEnabled();
    expectGuarded();

    await act(async () => { await refreshThreadSession(THREAD.id, { force: true }); });
    await waitFor(() => expect(steps()).toBe(4));
    await expectClear();

    act(() => useConnection.setState({ serviceDown: true }));
    expectGuarded();
    act(() => useConnection.setState({ serviceDown: false, offline: true }));
    expectGuarded();

    // F1: clearing offline/serviceDown must reconfirm via a fresh session read before re-enabling Resume/Send now.
    act(() => useConnection.setState({ serviceDown: false, offline: false }));
    expectGuarded();
    expect(screen.getByRole("status")).toHaveTextContent(/checking whether a task needs attention/i);
    await waitFor(() => expect(steps()).toBe(5));

    await act(async () => resolveReconnect(jsonOk(clearView)));
    await expectClear();
    expect(queueMutations).toBe(0);
    await user.click(screen.getByRole("button", { name: "Resume" }));
    await waitFor(() => expect(queueMutations).toBe(1));
  });

  it("F1a & R2-1: withholds Resume on heldQueue flip over cached clear view and through superseding force refresh", async () => {
    const clearView = sessionFixture("crew");
    const heldView = sessionFixture("crew-crash-loop");
    let resolveSuperseding!: (res: Response) => void;
    let firstAborted = false;
    const steps = stubSessionFetch((step, signal) => {
      if (step === 1) return jsonOk(clearView);
      if (step === 2) return new Promise((_, rej) => signal?.addEventListener("abort", () => {
        firstAborted = true; rej(new DOMException("Aborted", "AbortError"));
      }, { once: true }));
      return new Promise((r) => { resolveSuperseding = r; });
    });
    useConnection.setState({ crewPreview: true });
    await act(async () => { await refreshThreadSession(THREAD.id); });

    const view = renderBanners({ queued: [] });
    view.rerender(bannersEl({ queued: QUEUED_HELD }));
    expectGuarded();
    await waitFor(() => expect(steps()).toBe(2));

    // Superseding force:true refresh aborts Fetch 1 while Fetch 2 stays pending; Resume must remain withheld.
    await act(async () => { await Promise.resolve(); void refreshThreadSession(THREAD.id, { force: true }); });
    await waitFor(() => { expect(firstAborted).toBe(true); expect(steps()).toBe(3); });
    expectGuarded();
    expect(screen.getByRole("status")).toHaveTextContent(/checking whether a task needs attention/i);

    await act(async () => resolveSuperseding(jsonOk(heldView)));
    expect(await screen.findByRole("button", { name: "Inspect held task" })).toBeEnabled();
    expectGuarded();
  });

  it("F2: keeps held queue guarded when failed /api/info flips crewPreview false during disconnect", async () => {
    const clearView = sessionFixture("crew");
    let resolveReconnect!: (res: Response) => void;
    const steps = stubSessionFetch((step) =>
      step === 1 ? jsonOk(clearView) : new Promise((r) => { resolveReconnect = r; }),
    );
    useConnection.setState({ crewPreview: true });
    renderBanners();
    await expectClear();

    act(() => { useConnection.setState({ serviceDown: true }); clearCrewPreviewOnProbeFailure(); });
    expect(useConnection.getState().crewPreview).toBe(false);
    expectGuarded();
    expect(screen.getByRole("button", { name: "Check again" })).toBeEnabled();

    act(() => useConnection.setState({ serviceDown: false }));
    expectGuarded();
    await waitFor(() => expect(steps()).toBe(2));
    await act(async () => resolveReconnect(jsonOk(clearView)));
    await expectClear();

    act(() => setCrewPreviewFromInfo(false));
    await expectClear();
  });

  it("F3: Check again while serviceDown invokes checkConnectionNow alongside session refresh", async () => {
    const user = userEvent.setup();
    const clearView = sessionFixture("crew");
    let resolveProbe!: () => void;
    let probeCalls = 0;
    const stopWatch = watchConnection(() => { probeCalls += 1; return new Promise<void>((r) => { resolveProbe = r; }); });
    try {
      const steps = stubSessionFetch((step) => (step === 2 ? jsonErr("Down") : jsonOk(clearView)));
      useConnection.setState({ crewPreview: true });
      renderBanners();
      await expectClear();
      act(() => useConnection.setState({ serviceDown: true }));
      await user.click(screen.getByRole("button", { name: "Check again" }));
      await waitFor(() => expect(probeCalls).toBe(1));
      expect(steps()).toBeGreaterThanOrEqual(2);
      await act(async () => resolveProbe());
      await waitFor(() => expect(useConnection.getState().serviceDown).toBe(false));
      await expectClear();
    } finally { stopWatch(); }
  });

  it("F4 & R2-2: distinct button across Retry/Check again -> Resume, role=status, busy, and focus recovery without stealing focus", async () => {
    const user = userEvent.setup();
    const clearView = sessionFixture("crew");
    const heldView = sessionFixture("crew-crash-loop");
    let resolveToHeld!: (res: Response) => void;
    let resolveToClear!: (res: Response) => void;
    const steps = stubSessionFetch((step) => {
      if (step === 1 || step === 3) return jsonErr("Unavailable");
      if (step === 2) return new Promise((r) => { resolveToHeld = r; });
      return new Promise((r) => { resolveToClear = r; });
    });
    useConnection.setState({ crewPreview: true });
    renderBanners();

    const retry = await screen.findByRole("button", { name: "Retry" });
    expect(screen.getByRole("status")).toContainElement(retry);

    // Unavailable -> held unmounts Retry, dropping activeElement to body; focus must restore to Inspect held task.
    retry.focus();
    await user.click(retry);
    await waitFor(() => expect(steps()).toBe(2));
    expect(retry).toBeDisabled();
    expect(retry).toHaveAttribute("aria-busy", "true");
    await act(async () => resolveToHeld(jsonOk(heldView)));
    expect(await screen.findByRole("button", { name: "Inspect held task" })).toHaveFocus();

    await act(async () => { await refreshThreadSession(THREAD.id, { force: true }); });
    await waitFor(() => expect(steps()).toBe(3));
    const checkAgain = await screen.findByRole("button", { name: "Check again" });
    await user.click(checkAgain);
    await waitFor(() => expect(steps()).toBe(4));
    const editBtn = screen.getByRole("button", { name: /^Edit:/ });
    editBtn.focus();

    await act(async () => resolveToClear(jsonOk(clearView)));
    expect(await screen.findByRole("button", { name: "Resume" })).not.toBe(checkAgain);
    expect(editBtn).toHaveFocus();
  });

  it("blocks Resume and Send now when only a worker attention row indicates needs_person", async () => {
    const clearView = sessionFixture("crew");
    stubSessionFetch(() => jsonOk({
      ...clearView,
      shared_tasks: clearView.shared_tasks.map((t) => ({ ...t, state: "in_progress" })),
      workers: [{ ...(clearView.workers[0]!), group: "attention", status_label: "Needs person · automatic resume paused" }],
    }));
    useConnection.setState({ crewPreview: true });
    renderBanners();
    expect(await screen.findByRole("button", { name: "Inspect held task" })).toBeEnabled();
    expectGuarded();
  });

  it("preserves immediate Resume and Send now in standard chat, side chat, and scratch threads without querying Crew session", async () => {
    const steps = stubSessionFetch(() => jsonOk(sessionFixture("crew")));
    useConnection.setState({ crewPreview: false });
    const std = renderBanners(); await expectClear(); std.unmount();
    useConnection.setState({ crewPreview: true });
    const side = renderBanners({ side: true }); await expectClear(); side.unmount();
    const scratch = renderBanners({ thread: { ...THREAD, scratch: true } }); await expectClear(); scratch.unmount();
    expect(steps()).toBe(0);
  });
});
