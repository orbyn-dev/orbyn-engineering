import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { projects } from "../../../../mock/fixtures";
import { ApiFailure, NETWORK_ERROR } from "../../../api/client";
import { dataChanged } from "../../../api/shell";
import type { SessionPlan } from "../../../generated/SessionPlan";
import { startDataRefresh } from "../../../lib/dataRefresh";
import { useConnection } from "../../../product/state/connection";
import { eligiblePlanThread, usePlanStepTarget } from "../../../product/state/planStep";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { useThreadSessionView } from "../crew/session/useThreadSessionView";
import { ChiefPlanDock } from "../crew/todos/ChiefPlanDock";
import { getThreadSessionEntryCountsForTests, resetThreadSessionStoreForTests } from "../session-plan/threadSessionStore";
import { SessionFollowTitle, useSessionFollow } from "./SessionFollow";
import { ThreadHeaderMenu } from "../header/ThreadHeaderMenu";
import * as operations from "../api";

const path = "/api/threads/t-done/session-plan";
const plan: SessionPlan = {
  id: "", title: "Invoice exports", markdown: "Private plan notes", constraints: "",
  steps: [
    { id: "dates", title: "Check dates", completed: true },
    { id: "csv", title: "Verify download", completed: false },
  ],
};
let mock: ReturnType<typeof installMockFetch>;
beforeEach(() => { mock = installMockFetch(); });
afterEach(() => { vi.restoreAllMocks(); });

function Header({ id = "t-done", project = "p-app", narrow = false }: {
  id?: string; project?: string | null; narrow?: boolean;
}) {
  const summary = useSessionFollow(id, project);
  const thread = mock.threads.find((item) => item.id === id)!;
  return <>
    <SessionFollowTitle thread={thread} summary={summary} narrow={narrow} />
    {narrow && <ThreadHeaderMenu thread={thread} sessionHint={summary} />}
  </>;
}

it("opens Session from a saved checklist and follows revisions and detach without a remount", async () => {
  const user = userEvent.setup();
  render(<Header />);
  await waitFor(() => expect(fetch).toHaveBeenCalled());
  expect(screen.queryByRole("button")).toBeNull();
  await act(async () => { await operations.updateSessionPlan("t-done", { expected_revision: 0, plan }); });
  const line = await screen.findByRole("button", { name: "Open Session · Invoice exports · 1/2 · Verify download" });
  expect(screen.queryByText(plan.markdown)).toBeNull();
  await user.click(line);
  const dialog = await screen.findByRole("dialog");
  expect(await within(dialog).findByText("1 of 2 complete")).toBeVisible();
  await user.click(within(dialog).getByRole("button", { name: "Revise plan" }));
  await user.click(screen.getByRole("checkbox", { name: "Complete step 2" }));
  await user.click(screen.getByRole("button", { name: "Save revision" }));
  expect(await screen.findByText("Invoice exports · 2/2 · All steps checked")).toBeInTheDocument();
  await user.keyboard("{Escape}");
  await act(async () => { await operations.updateSessionPlan("t-done", { expected_revision: 2, plan: null }); });
  await waitFor(() => expect(screen.queryByText(/Invoice exports ·/)).toBeNull());
});

it("uses the existing Session menu on a phone, including when there is no checklist", async () => {
  const user = userEvent.setup();
  mock.handle("POST", path, { expected_revision: 0, plan: { ...plan, steps: [] } });
  render(<Header narrow />);
  expect(await screen.findByText("Invoice exports")).toBeVisible();
  expect(screen.getAllByRole("button")).toHaveLength(1);
  expect(screen.getByRole("button", { name: "Thread menu" })).toHaveAttribute("aria-description", "Session · Invoice exports");
  await user.click(screen.getByRole("button", { name: "Thread menu" }));
  const entry = await screen.findByRole("menuitem", { name: "Session" });
  expect(entry).toHaveTextContent("Invoice exports");
  await user.click(entry);
  expect(await screen.findByText("Current revision 1")).toBeVisible();
});

it("rejects late reads across moves, thread changes and unavailable projects", async () => {
  let finish!: () => void;
  const read = vi.spyOn(operations, "readSessionPlan")
    .mockResolvedValueOnce({ revision: 1, plan })
    .mockImplementationOnce(() => new Promise((resolve) => { finish = () => resolve({ revision: 2, plan }); }))
    .mockResolvedValueOnce({ revision: 0, plan: null });
  const view = render(<Header />);
  expect(await screen.findByText(/Invoice exports ·/)).toBeVisible();
  view.rerender(<Header project="moved" />);
  expect(screen.queryByText(/Invoice exports ·/)).toBeNull();
  view.rerender(<Header id="t-approval" />);
  await act(async () => { finish(); });
  expect(screen.queryByText(/Invoice exports ·/)).toBeNull();
  view.rerender(<Header project={null} />);
  expect(read).toHaveBeenCalledTimes(3);
});

it("lets the person reopen Session after a failed read and hides inaccessible reports", async () => {
  const user = userEvent.setup();
  mock.fail(path, 1, 503, "unavailable", "Unavailable");
  const view = render(<Header />);
  await user.click(await screen.findByRole("button", { name: "Open Session · Plan unavailable" }));
  expect(await screen.findByText("No plan attached")).toBeVisible();
  view.unmount();
  mock.fail(path, 1, 403, "forbidden", "Private");
  render(<Header />);
  await waitFor(() => expect(vi.mocked(fetch).mock.calls.filter(([url]) => url === path)).toHaveLength(3));
  expect(screen.queryByRole("button")).toBeNull();
});

it("re-reads only the affected thread after another editor wins a save", async () => {
  const planRead = vi.spyOn(operations, "readSessionPlan");
  render(<Header />);
  const reads = () => vi.mocked(fetch).mock.calls.filter(([url, init]) => url === path && (init?.method ?? "GET") === "GET");
  await waitFor(() => expect(reads()).toHaveLength(1));
  await act(async () => { await operations.updateSessionPlan("t-approval", { expected_revision: 0, plan }); });
  expect(reads()).toHaveLength(1);
  mock.handle("POST", path, { expected_revision: 0, plan });
  await act(async () => {
    await expect(operations.updateSessionPlan("t-done", { expected_revision: 0, plan: null })).rejects.toMatchObject({ status: 409 });
  });
  expect(await screen.findByText("Invoice exports · 1/2 · Verify download")).toBeVisible();
  expect(reads()).toHaveLength(2);
  await act(async () => {
    await operations.updateSessionPlan("t-done", { expected_revision: 1, plan: null });
  });
  await waitFor(() => expect(screen.queryByText(/Invoice exports ·/)).toBeNull());
  expect(reads()).toHaveLength(3);
  expect(planRead.mock.calls.map(([, , options]) => options?.share)).toEqual([true, false, false]);
});

it.each(["menu", "follow"])("keeps a draft and its conflict choice across layout changes from the %s", async (entry) => {
  const user = userEvent.setup();
  mock.handle("POST", path, { expected_revision: 0, plan });
  const thread = mock.threads.find((item) => item.id === "t-done")!;
  const header = (narrow: boolean) => <>
    <SessionFollowTitle thread={thread} summary={plan.title} narrow={narrow} />
    <ThreadHeaderMenu thread={thread} sessionHint={narrow ? plan.title : null} />
  </>;
  const startsNarrow = entry === "menu";
  const view = render(header(startsNarrow));
  if (startsNarrow) {
    expect(screen.queryByRole("button", { name: "Session" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Thread menu" }));
    await user.click(await screen.findByRole("menuitem", { name: "Session" }));
  } else {
    await user.click(screen.getByRole("button", { name: "Open Session · Invoice exports" }));
  }
  await user.click(await screen.findByRole("button", { name: "Revise plan" }));
  const title = screen.getByLabelText("Title");
  await user.type(title, " draft");
  view.rerender(header(!startsNarrow));
  expect(screen.getByLabelText("Title")).toBe(title);
  expect(title).toHaveValue("Invoice exports draft");
  const saved = mock.handle("GET", path).body as { plan: SessionPlan };
  mock.handle("POST", path, { expected_revision: 1, plan: { ...saved.plan, title: "Other version" } });
  await user.click(screen.getByRole("button", { name: "Save revision" }));
  await user.click(await screen.findByRole("button", { name: "Review combined draft" }));
  const choice = screen.getByRole("radio", { name: "Your draft" });
  await user.click(choice);
  view.rerender(header(startsNarrow));
  view.rerender(header(!startsNarrow));
  expect(screen.getByRole("radio", { name: "Your draft" })).toBe(choice);
  expect(choice).toBeChecked();
  await user.click(screen.getByRole("button", { name: "Use combined draft" }));
  expect(screen.getByLabelText("Title")).toHaveValue("Invoice exports draft");
  expect(mock.handle("GET", path).body).toMatchObject({ revision: 2, plan: { title: "Other version" } });
});

it("omits plan.title from the subtitle when it matches thread.title (trimmed, case-insensitive) and keeps distinct plan titles", () => {
  const thread = { id: "t-match", title: "  Explain how the event log resumes  " };
  const view = render(
    <SessionFollowTitle
      thread={thread}
      summary="explain how the event log resumes · 3/10 · Trace replay from the last recorded event"
      narrow={false}
    />,
  );
  const matchingBtn = screen.getByRole("button", {
    name: "Open Session · 3/10 · Trace replay from the last recorded event",
  });
  expect(matchingBtn).toHaveTextContent("3/10 · Trace replay from the last recorded event");
  expect(matchingBtn).not.toHaveTextContent(/explain how the event log resumes/i);

  view.rerender(
    <SessionFollowTitle
      thread={thread}
      summary="Invoice exports · 1/2 · Verify download"
      narrow={false}
    />,
  );
  const distinctBtn = screen.getByRole("button", {
    name: "Open Session · Invoice exports · 1/2 · Verify download",
  });
  expect(distinctBtn).toHaveTextContent("Invoice exports · 1/2 · Verify download");

  view.rerender(
    <SessionFollowTitle
      thread={thread}
      summary="EXPLAIN HOW THE EVENT LOG RESUMES"
      narrow={false}
    />,
  );
  const exactMatchBtn = screen.getByRole("button", { name: "Open Session · Session plan" });
  expect(exactMatchBtn).toHaveTextContent("Session plan");

  view.rerender(
    <SessionFollowTitle
      thread={{ id: "t-empty", title: "" }}
      summary="Invoice exports · 1/2 · Verify download"
      narrow={false}
    />,
  );
  const emptyTitleBtn = screen.getByRole("button", {
    name: "Open Session · Invoice exports · 1/2 · Verify download",
  });
  expect(emptyTitleBtn).toHaveTextContent("Invoice exports · 1/2 · Verify download");
});

it("shows progress as a pill whose details name the next step and open Session", async () => {
  const user = userEvent.setup();
  mock.handle("POST", path, { expected_revision: 0, plan });
  const thread = mock.threads.find((item) => item.id === "t-done")!;
  const view = render(<SessionFollowTitle thread={thread} summary="Invoice exports · 1/2 · Verify download"
    progress={{ done: 1, total: 2, next: "Verify download" }} narrow={false} />);
  const pill = screen.getByRole("button", { name: "Plan progress, 1 of 2 steps done" });
  expect(pill).toHaveTextContent(/^1\/2$/);
  expect(screen.queryByText(/Verify download/)).toBeNull();
  await user.click(pill);
  const details = await screen.findByRole("dialog", { name: "Plan progress" });
  expect(details).toHaveTextContent("Next: Verify download");
  await user.click(within(details).getByRole("button", { name: "Open Session" }));
  expect(await screen.findByText("1 of 2 complete")).toBeVisible();
  view.rerender(<SessionFollowTitle thread={thread} summary="Invoice exports · 2/2 · All steps checked"
    progress={{ done: 2, total: 2, next: null }} narrow={false} />);
  expect(screen.getByText("2/2")).toBeInTheDocument();
});

it("closes the Plan progress popover when clicking the progress pill a second time", async () => {
  const user = userEvent.setup();
  const thread = mock.threads.find((item) => item.id === "t-done")!;
  render(<SessionFollowTitle thread={thread} summary="Invoice exports · 1/2 · Verify download"
    progress={{ done: 1, total: 2, next: "Verify download" }} narrow={false} />);
  const pill = screen.getByRole("button", { name: "Plan progress, 1 of 2 steps done" });
  expect(pill).toHaveAttribute("aria-expanded", "false");
  await user.click(pill);
  expect(await screen.findByRole("dialog", { name: "Plan progress" })).toBeVisible();
  expect(pill).toHaveAttribute("aria-expanded", "true");
  await user.click(pill);
  await waitFor(() => expect(screen.queryByRole("dialog", { name: "Plan progress" })).toBeNull());
  expect(pill).toHaveAttribute("aria-expanded", "false");
});

describe("threadSessionStore single-flight and timer sharing", () => {
  beforeEach(() => {
    resetThreadSessionStoreForTests();
    useConnection.setState({ crewPreview: true });
    useWorkspace.setState({ threads: { "t-empty": mock.threads.find((t) => t.id === "t-empty")! } });
    const cur = mock.handle("GET", "/api/threads/t-empty/session-plan").body as { revision: number };
    mock.handle("POST", "/api/threads/t-empty/session-plan", { expected_revision: cur.revision, plan });
  });
  afterEach(() => { resetThreadSessionStoreForTests(); vi.useRealTimers(); vi.unstubAllGlobals(); });

  const SessionProbe = ({ threadId, token }: { threadId: string; token: string }) => { useThreadSessionView(threadId, token); return null; };
  function Harness({ threadId, count, token = "tok" }: { threadId: string; count: number; token?: string }) {
    useSessionFollow(threadId, "p-app");
    return <><ChiefPlanDock threadId={threadId} />{Array.from({ length: count }, (_, i) => <SessionProbe key={i} threadId={threadId} token={`${token}-${i}`} />)}</>;
  }
  function spyCalls(holdFirstPlan = false) {
    const base = globalThis.fetch;
    const counts = { session: 0, plan: 0, planSignals: [] as AbortSignal[] };
    vi.stubGlobal("fetch", vi.fn((input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      if (url.includes("/session-plan") && (init?.method ?? "GET") === "GET") {
        counts.plan += 1;
        if (init?.signal) counts.planSignals.push(init.signal);
        if (holdFirstPlan && counts.plan === 1) return new Promise<Response>(() => undefined);
      } else if (url.includes("/session") && !url.includes("/session-plan")) counts.session += 1;
      return base(input, init);
    }));
    return counts;
  }

  it("deduplicates 5 concurrent mounts + Follow + Dock to 1 /session, 1 /session-plan, and 1 timer", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "setTimeout", "clearTimeout"] });
    const counts = spyCalls();
    const view = render(<Harness threadId="t-empty" count={5} />);
    await act(async () => { for (let i = 0; i < 4; i++) await Promise.resolve(); });
    expect([counts.session, counts.plan]).toEqual([1, 1]);
    await act(async () => { await vi.advanceTimersByTimeAsync(15_000); await Promise.resolve(); });
    expect(counts.session).toBe(2);
    view.rerender(<Harness threadId="t-empty" count={1} />);
    await act(async () => { await vi.advanceTimersByTimeAsync(15_000); await Promise.resolve(); });
    await act(async () => { view.unmount(); await vi.advanceTimersByTimeAsync(30_000); });
    expect(counts.session).toBe(3);
  });

  it("invalidates on mutation/SSE, aborts /session-plan on switch, coalesces burst force-refresh, and evicts on unmount", async () => {
    const counts = spyCalls(true);
    const { startAppDataRefresh } = await import("../../../app/shell/dataRefresh");
    const stopRefresh = startAppDataRefresh();
    const view = render(<Harness threadId="t-empty" count={2} />);
    try {
      await waitFor(() => expect([counts.session, counts.plan]).toEqual([1, 1]));
      expect(counts.planSignals[0]?.aborted).toBe(false);
      view.rerender(<Harness threadId="t-done" count={2} />);
      expect(counts.planSignals[0]?.aborted).toBe(true);
      await waitFor(() => expect([counts.session, counts.plan]).toEqual([2, 2]));
      const cur = mock.handle("GET", path).body as { revision: number; plan: SessionPlan | null };
      await act(async () => { await operations.updateSessionPlan("t-done", { expected_revision: cur.revision, plan: { ...(cur.plan ?? plan), title: "Updated" } }); });
      await waitFor(() => expect(counts.plan).toBe(3));
      await act(async () => { dataChanged("crew"); dataChanged("session-plan:t-done"); });
      await waitFor(() => expect([counts.session, counts.plan]).toEqual([3, 4]));
      view.rerender(<Harness threadId="t-done" count={3} token="b" />);
      await waitFor(() => expect(counts.session).toBe(4));
      await act(async () => { await Promise.resolve(); });
      expect(counts.session).toBe(4);
    } finally { view.unmount(); stopRefresh(); }
    expect(getThreadSessionEntryCountsForTests()).toEqual({ session: 0, plan: 0 });
  });
});

describe("UX-971: session plan draft across connection interruptions", () => {
  const ready = <T,>(data: T) => ({ data, error: null, loading: false });
  const online = { offline: false, serviceDown: false, remote: false };
  const targetStep = { projectId: "p-app", thread_id: "t-done", plan_id: "synthetic-plan", revision: 1, step_id: "csv" };

  afterEach(() => {
    usePlanStepTarget.setState(null, true);
    useConnection.setState(online);
    resetThreadSessionStoreForTests();
  });

  for (const direct of [false, true]) {
    for (const interruption of ["offline", "serviceDown", "none"] as const) {
      it(`preserves draft on ${interruption} step target ${direct}`, async () => {
        const user = userEvent.setup();
        const id = "t-done";
        mock.reset("invoice-jump");
        window.location.hash = "#/threads/t-done";
        useConnection.setState(online);
        const thread = mock.threads.find((x) => x.id === id)!;
        useWorkspace.setState({ projects: ready(projects), threads: { [id]: thread }, threadIds: { "p-app": ready([id]) } });
        expect(eligiblePlanThread(useWorkspace.getState(), id)).toBe("p-app");
        const saved = { revision: 1, plan: { ...plan, id: "synthetic-plan" } };
        vi.spyOn(operations, "readSessionPlan").mockResolvedValue(saved as never);
        const update = vi.spyOn(operations, "updateSessionPlan").mockResolvedValue(saved as never);
        if (direct) usePlanStepTarget.setState(targetStep, true);
        render(<SessionFollowTitle thread={thread} summary={plan.title} narrow={false} />);
        if (!direct) await user.click(screen.getByRole("button", { name: "Open Session · Invoice exports" }));
        await user.click(await screen.findByRole("button", { name: "Revise plan" }));
        const title = screen.getByLabelText("Title");
        await user.type(title, " unsent");
        expect(title).toHaveValue("Invoice exports unsent");
        if (interruption !== "none") await act(async () => { useConnection.setState({ ...online, [interruption]: true }); });
        await act(async () => { useConnection.setState(online); });
        expect(update).not.toHaveBeenCalled();
        expect(await screen.findByLabelText("Title")).toHaveValue("Invoice exports unsent");
      });
    }
  }

  it.each(["offline", "serviceDown"] as const)(
    "blocks saving on %s and while workspace errors remain after reconnect, then saves once revalidated",
    async (kind) => {
      const user = userEvent.setup();
      const stopRefresh = startDataRefresh();
      try {
        const id = "t-done";
        mock.reset("invoice-jump");
        window.location.hash = "#/threads/t-done";
        useConnection.setState(online);
        const thread = mock.threads.find((x) => x.id === id)!;
        useWorkspace.setState({ projects: ready(projects), threads: { [id]: thread }, threadIds: { "p-app": ready([id]) } });
        const rev1 = { revision: 1, plan: { ...plan, id: "synthetic-plan" } };
        const rev2 = { revision: 2, plan: { ...rev1.plan, title: "Server revision 2" } };
        const read = vi.spyOn(operations, "readSessionPlan").mockResolvedValueOnce(rev1 as never).mockResolvedValue(rev2 as never);
        const update = vi.spyOn(operations, "updateSessionPlan").mockResolvedValue({ revision: 3, plan: { ...rev1.plan, title: "Invoice exports unsent" } } as never);
        usePlanStepTarget.setState(targetStep, true);
        render(<SessionFollowTitle thread={thread} summary={plan.title} narrow={false} />);
        await user.click(await screen.findByRole("button", { name: "Revise plan" }));
        await user.type(screen.getByLabelText("Title"), " unsent");
        const netErr = new ApiFailure(NETWORK_ERROR, "Can't reach the Orbyn service.", 0);
        await act(async () => {
          useConnection.setState({ ...online, [kind]: true });
          useWorkspace.setState({
            projects: { data: projects, error: netErr, loading: false },
            threadIds: { "p-app": { data: [id], error: netErr, loading: false } },
          });
        });
        await user.click(screen.getByRole("button", { name: "Save revision" }));
        expect(await screen.findByRole("alert")).toHaveTextContent(
          kind === "offline" ? "You're offline. Reconnect before saving." : "Can't reach the Orbyn service. Reconnect before saving.",
        );
        expect(update).not.toHaveBeenCalled();
        await act(async () => {
          useConnection.setState(online);
          dataChanged(`session_plan:${id}`);
        });
        await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
        expect(screen.getByLabelText("Title")).toHaveValue("Invoice exports unsent");
        await user.click(screen.getByRole("button", { name: "Save revision" }));
        expect(await screen.findByRole("alert")).toHaveTextContent("Reconnecting… wait for workspace sync before saving.");
        expect(update).not.toHaveBeenCalled();
        await act(async () => {
          useWorkspace.setState({ projects: ready(projects), threadIds: { "p-app": ready([id]) } });
        });
        await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
        await user.click(screen.getByRole("button", { name: "Save revision" }));
        await waitFor(() => expect(update).toHaveBeenCalledWith(id, expect.objectContaining({ expected_revision: 1 })));
      } finally {
        stopRefresh();
      }
    },
  );

  it.each(["untrusted", "moved", "remote", "forbidden", "cancel-close"] as const)(
    "clears a search-opened plan and draft cleanly on %s",
    async (cause) => {
      const user = userEvent.setup();
      const id = "t-done";
      mock.reset("invoice-jump");
      window.location.hash = "#/threads/t-done";
      useConnection.setState(online);
      const thread = mock.threads.find((x) => x.id === id)!;
      useWorkspace.setState({ projects: ready(projects), threads: { [id]: thread }, threadIds: { "p-app": ready([id]) } });
      const saved = { revision: 1, plan: { ...plan, id: "synthetic-plan" } };
      vi.spyOn(operations, "readSessionPlan").mockResolvedValue(saved as never);
      usePlanStepTarget.setState(targetStep, true);
      render(<SessionFollowTitle thread={thread} summary={plan.title} narrow={false} />);
      await user.click(await screen.findByRole("button", { name: "Revise plan" }));
      await user.type(screen.getByLabelText("Title"), " unsent");
      if (cause === "cancel-close") {
        await user.click(screen.getByRole("button", { name: "Cancel" }));
        expect(await screen.findByRole("button", { name: "Revise plan" })).toBeVisible();
        await user.click(screen.getByRole("button", { name: "Close" }));
      } else {
        await act(async () => {
          if (cause === "untrusted") {
            useWorkspace.setState({ projects: ready(projects.map((p) => (p.id === "p-app" ? { ...p, trusted: false } : p))) });
          } else if (cause === "moved") {
            useWorkspace.setState({
              threads: { [id]: { ...thread, project_id: "p-other" } },
              threadIds: { "p-app": ready([]), "p-other": ready([id]) },
            });
          } else if (cause === "remote") {
            useConnection.setState({ ...online, remote: true });
          } else {
            useWorkspace.setState({
              projects: { data: projects, error: new ApiFailure("forbidden", "Private", 403), loading: false },
            });
          }
        });
      }
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
      expect(usePlanStepTarget.getState()).toBeNull();
    },
  );
});
