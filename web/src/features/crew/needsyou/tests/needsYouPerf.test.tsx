import { act, render, renderHook, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import type { AutopilotAreas } from "../../../../generated/AutopilotAreas";
import type { AutopilotHeldList } from "../../../../generated/AutopilotHeldList";
import { useConnection } from "../../../../product/state/connection";
import { useTerminalWaits } from "../../../../product/state/terminalWaits";
import { installMockFetch } from "../../../../test-support";
import { NeedsYouRuntime, NeedsYouShared, refreshNeedsYou, useSharedNeeds } from "../NeedsYouShared";
import { resetPollCoordinator } from "../poll/coordinator";
import { NEEDS_REFRESH_MS, sameAreas, useNeedsYou } from "../useNeedsYou";

let mock: MockApi;
beforeAll(async () => {
  installMockFetch();
  await import("../../../../app/App");
}, 60_000);

const calls = (path: string) =>
  vi.mocked(fetch).mock.calls.filter(([url, init]) => String(url) === path && (init?.method ?? "GET") === "GET").length;
const flush = () => act(async () => { for (let step = 0; step < 20; step += 1) await Promise.resolve(); });

function Probe({ onRender, onValue }: { onRender: () => void; onValue: (value: ReturnType<typeof useSharedNeeds>) => void }) {
  onRender();
  const shared = useSharedNeeds();
  onValue(shared);
  const count = shared?.state.status === "ready" ? shared.state.items.length : -1;
  const checked = shared?.state.status === "ready" ? shared.state.checkedAt ?? "" : "";
  return <span data-testid="count" data-checked={checked}>{count}</span>;
}

beforeEach(() => {
  resetPollCoordinator();
  useTerminalWaits.setState({ waits: [] });
  mock = installMockFetch();
  useConnection.setState({ remote: false, crewPreview: true });
  window.location.hash = "";
  window.localStorage.clear();
});
afterEach(() => {
  resetPollCoordinator();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it("keeps the shared NeedsYou context steady on parent renders and quiet polls, but updates when data changes", async () => {
  mock.reset("crew-empty");
  let renders = 0;
  const values: Array<ReturnType<typeof useSharedNeeds>> = [];
  const child = <Probe onRender={() => { renders += 1; }} onValue={(value) => { values.push(value); }} />;
  const first = render(<NeedsYouShared>{child}</NeedsYouShared>);
  await screen.findByTestId("count");
  await waitFor(() => expect(screen.getByTestId("count")).toHaveTextContent("0"));
  first.unmount();

  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
  try {
    const view = render(<NeedsYouShared>{child}</NeedsYouShared>);
    await waitFor(() => expect(screen.getByTestId("count")).toHaveTextContent("0"));
    await waitFor(() => expect(screen.getByTestId("count").getAttribute("data-checked")).toMatch(/^\d+$/));
    const baselineValue = values.at(-1);

    // A parent render with the same children must not invalidate the context for its consumers.
    view.rerender(<NeedsYouShared>{child}</NeedsYouShared>);
    const afterParent = values.at(-1);
    expect(afterParent).toBe(baselineValue);
    const rendersAfterParent = renders;

    const stops = calls("/api/crew/stops");
    const index = calls("/api/crew/needs-you");
    await act(async () => { await vi.advanceTimersByTimeAsync(NEEDS_REFRESH_MS); });
    await flush();
    expect(calls("/api/crew/stops")).toBe(stops + 1);
    // The shared read, background crews and could-not-start details join one in-flight index read per tick.
    expect(calls("/api/crew/needs-you")).toBe(index + 1);
    expect(renders).toBe(rendersAfterParent);
    expect(values.at(-1)).toBe(afterParent);

    mock.reset("crew-worker-stopped-twice");
    act(() => refreshNeedsYou());
    await waitFor(() => expect(screen.getByTestId("count")).toHaveTextContent("1"));
    expect(values.at(-1)).not.toBe(afterParent);
  } finally {
    vi.useRealTimers();
  }
});

it("keeps held commands and the shared context steady when only their timing fields move", async () => {
  mock.reset("crew-held-account");
  const original = vi.mocked(fetch).getMockImplementation()!;
  let heldReads = 0;
  vi.mocked(fetch).mockImplementation(async (input, init) => {
    const response = await original(input, init);
    if (String(input) === "/api/crew/approvals/held" && response.ok) {
      heldReads += 1;
      const body = await response.json() as AutopilotHeldList;
      return Response.json({ ...body, items: body.items.map((item) => ({
        ...item, age_secs: item.age_secs + heldReads, expires_in_secs: Math.max(0, item.expires_in_secs - heldReads),
      })) });
    }
    return response;
  });
  let renders = 0;
  const values: Array<ReturnType<typeof useSharedNeeds>> = [];
  const child = <Probe onRender={() => { renders += 1; }} onValue={(value) => { values.push(value); }} />;
  const first = render(<NeedsYouShared>{child}</NeedsYouShared>);
  await waitFor(() => expect(screen.getByTestId("count").getAttribute("data-checked")).toMatch(/^\d+$/));
  expect(screen.getByTestId("count")).not.toHaveTextContent(/^(0|-1)$/);
  first.unmount();

  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval", "Date"] });
  try {
    render(<NeedsYouShared>{child}</NeedsYouShared>);
    await waitFor(() => expect(screen.getByTestId("count").getAttribute("data-checked")).toMatch(/^\d+$/));
    const baselineRenders = renders;
    const baselineValue = values.at(-1);
    const baselineHeld = heldReads;
    const baselineItems = baselineValue?.state.status === "ready" ? baselineValue.state.items : null;
    await act(async () => { await vi.advanceTimersByTimeAsync(NEEDS_REFRESH_MS); });
    await flush();
    expect(heldReads).toBeGreaterThan(baselineHeld);
    expect(renders).toBe(baselineRenders);
    expect(values.at(-1)).toBe(baselineValue);
    expect(baselineValue?.state.status === "ready" ? baselineValue.state.items : null).toBe(baselineItems);
  } finally {
    vi.useRealTimers();
  }
});

it("compares areas without their read time, and still notices a changed total", () => {
  const base: AutopilotAreas = { project: "p", ceiling: "full", as_of: 1, enforced: true, total: 0, rows: [] };
  expect(sameAreas(base, { ...base, as_of: 2 })).toBe(true);
  expect(sameAreas(base, { ...base, total: 1 })).toBe(false);
});

it("ticks terminal silence only while a terminal waits", async () => {
  mock.reset("crew-empty");
  vi.useFakeTimers();
  try {
    useTerminalWaits.setState({ waits: [{
      id: "w1", threadId: "t1", terminalId: "term-1", terminalTitle: "Term", engine: "Codex",
      kind: "question", since: Date.now() - 1000, line: "$ orbyn",
    }] });
    const { result, unmount } = renderHook(() => useNeedsYou(null));
    await flush();
    expect(result.current.status).toBe("ready");
    if (result.current.status !== "ready") throw new Error("inbox not ready");
    const before = result.current.items.find((item) => item.kind === "terminal_attention")?.cost;
    expect(before).toContain("1 s");
    await act(async () => { await vi.advanceTimersByTimeAsync(NEEDS_REFRESH_MS); });
    await flush();
    if (result.current.status !== "ready") throw new Error("inbox not ready");
    const after = result.current.items.find((item) => item.kind === "terminal_attention")?.cost;
    expect(after).toContain("31 s");
    unmount();
  } finally {
    vi.useRealTimers();
  }
});

it("loads lightweight summary at Shell root, upgrades to full on Inbox/Team, and preserves inboxProject/dismissals/questions", async () => {
  mock.reset("crew-empty");
  const original = vi.mocked(fetch).getMockImplementation()!;
  vi.mocked(fetch).mockImplementation(async (input, init) => {
    const path = String(input).split("?")[0] ?? String(input);
    if (path === "/api/crew/needs-you") {
      return Response.json({
        count: 4,
        items: [
          { kind: "worker_stopped_twice", id: "t-dismissed", since: "2026-12-20T00:00:00Z", dismissible: true, name: "Dismissed", engine: "claude", model: "default" },
          { kind: "could_not_start", id: "t-refused", since: "2026-12-20T00:00:00Z", dismissible: true, name: "Refused task", engine: "claude", model: "default" },
          { kind: "task_needs_person", id: "t-multi", question_id: "q-1", question: "First?", thread_id: "th-1", project_id: "p-app", since: "2026-12-20T00:01:00Z", dismissible: false, name: "Task multi" },
          { kind: "task_needs_person", id: "t-multi", question_id: "q-2", question: "Second?", thread_id: "th-1", project_id: "p-app", since: "2026-12-20T00:02:00Z", dismissible: false, name: "Task multi" },
        ],
      });
    }
    if (path === "/api/step-watches/needs-you") {
      return Response.json([
        { id: "sw-1", pr_id: "pr-1", project_id: "p-app", thread_id: "th-1", repo: "acme/app", number: 42, head_sha: "abc", device: "Mac", state: "waiting", needs_you: true, started_at: "2026-12-20T00:00:00Z", updated_at: "2026-12-20T00:00:00Z", last_checked_at: null, failed_at: "2026-12-20T00:00:00Z", summary: "ci", resolved_at: null, resolve_reason: null },
      ]);
    }
    if (path === "/api/crew/approvals/second-engine") {
      return Response.json({
        items: [{ id: 7, project_id: "p-app", task_id: "t-1", engine: "codex", target: "api.example", at: "2026-12-20T00:00:00Z" }],
        next_before: null,
      });
    }
    return original(input, init);
  });
  const prefix = window.location.origin;
  window.localStorage.setItem("orbyn.needsyou.dismissedStops", JSON.stringify([`${prefix}|twice:t-dismissed:2026-12-20T00:00:00Z`, `${prefix}|task:t-refused`]));
  window.location.hash = "#/";
  const values: Array<ReturnType<typeof useSharedNeeds>> = [];
  const onChange = vi.fn((value: ReturnType<typeof useSharedNeeds>) => { values.push(value); });
  const view = render(<NeedsYouRuntime onChange={onChange} />);
  await waitFor(() => expect(values.at(-1)?.state.status).toBe("ready"));
  const settledCalls = onChange.mock.calls.length;
  view.rerender(<NeedsYouRuntime onChange={onChange} />);
  expect(onChange.mock.calls.length).toBe(settledCalls);

  const latest = values.at(-1);
  if (latest?.state.status !== "ready") throw new Error("summary not ready");
  expect(latest.state.items.map((item) => item.id)).toEqual(expect.arrayContaining(["question:t-multi:q-1", "question:t-multi:q-2", "step-watch:sw-1", "second-engine:7"]));
  expect(latest.state.globalCount).toBe(4);
  expect(calls("/api/crew/needs-you")).toBe(1);
  expect(calls("/api/step-watches/needs-you")).toBe(1);
  expect(vi.mocked(fetch).mock.calls.filter(([url]) => String(url).startsWith("/api/crew/approvals/second-engine")).length).toBe(1);
  for (const heavy of ["/api/crew/stops", "/api/crew/autopilot/review", "/api/crew/approvals/held", "/api/crew/background", "/api/crew/flow/crews"]) {
    expect(calls(heavy), heavy).toBe(0);
  }

  // Transitioning Summary -> Full preserves ready local items (terminal waits) synchronously via child useLayoutEffect without flashing summary stubs.
  const hasId = (v: ReturnType<typeof useSharedNeeds> | undefined, id: string) => v?.state.status === "ready" && v.state.items.some((i) => i.id === id);
  useTerminalWaits.setState({ waits: [{ id: "w-keep", threadId: "th-1", terminalId: "term-1", terminalTitle: "Term", engine: "Codex", kind: "question", since: Date.now() - 1000, line: "$ orbyn" }] });
  await waitFor(() => expect(hasId(values.at(-1), "terminal:w-keep")).toBe(true));
  const atTransition = values.length;
  act(() => { window.location.hash = "#/crew/inbox?repo=p-app"; window.dispatchEvent(new HashChangeEvent("hashchange")); });
  expect(values.slice(atTransition).some((v) => hasId(v, "terminal:w-keep"))).toBe(true);
  expect(values.slice(atTransition).some((v) => hasId(v, "step-watch:sw-1"))).toBe(false);
  await waitFor(() => expect(calls("/api/crew/stops")).toBeGreaterThanOrEqual(1));
  await waitFor(() => expect(values.at(-1)?.inboxProject).toBe("p-app"));
  act(() => { values.at(-1)?.setRequestId("req-42"); });
  await waitFor(() => expect(values.at(-1)?.requestId).toBe("req-42"));

  // Leaving Inbox for Home/Thread keeps NeedsYouRuntimeFull latched (no remount reset or extra stops refetch) and preserves inboxProject/requestId.
  const stopsAfterInbox = calls("/api/crew/stops");
  act(() => { window.location.hash = "#/threads/th-1"; window.dispatchEvent(new HashChangeEvent("hashchange")); });
  await waitFor(() => expect(values.at(-1)?.inboxProject).toBe("p-app"));
  expect(values.at(-1)?.requestId).toBe("req-42");
  act(() => { window.location.hash = "#/crew/inbox?repo=p-app"; window.dispatchEvent(new HashChangeEvent("hashchange")); });
  expect(calls("/api/crew/stops")).toBe(stopsAfterInbox);
  view.unmount();

  // Direct boot on #/crew/team starts in full mode immediately.
  window.location.hash = "#/crew/team";
  const teamView = render(<NeedsYouRuntime onChange={onChange} />);
  await waitFor(() => expect(calls("/api/crew/stops")).toBeGreaterThan(stopsAfterInbox));
  teamView.unmount();
});
