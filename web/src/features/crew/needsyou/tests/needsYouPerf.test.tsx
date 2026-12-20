import { act, render, renderHook, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeAll, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import type { AutopilotAreas } from "../../../../generated/AutopilotAreas";
import type { AutopilotHeldList } from "../../../../generated/AutopilotHeldList";
import { useConnection } from "../../../../product/state/connection";
import { useTerminalWaits } from "../../../../product/state/terminalWaits";
import { installMockFetch } from "../../../../test-support";
import { NeedsYouShared, refreshNeedsYou, useSharedNeeds } from "../NeedsYouShared";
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
