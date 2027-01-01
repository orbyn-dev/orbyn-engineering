import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as client from "../../../../api/client";
import type { CrewContinuityState } from "../../../../generated/CrewContinuityState";
import { ActivityRecords, RecordDestination } from "../ActivityRecords";
import { ContinuityCard } from "../ContinuityCard";

const base = "/api/crew/projects/p1", endpoint = `${base}/continuity`, writes = `${endpoint}/checkpoints/ckpt-synthetic`;
const cp = (status: string, id = "ckpt-synthetic") => ({ id, objective: "Review synthetic change", status, interruptionReason: "Paused for owner" });
const cState = (status: string, projectId = "p1", id = "ckpt-synthetic") => ({ projectId, activeHolds: [], policies: [], checkpoints: status ? [cp(status, id)] : [] });
const emptyDefaults = (): Record<string, unknown> => ({
  [`${base}/briefing`]: { projectId: "p1", verifiedOutcomes: [], unresolvedBlockers: [], decisionsNeedingAttention: [], pausedCheckpoints: [], discoveredRegressions: [], recommendedNextActions: [], routines: [], pausedRoutineReceipts: [] },
  [`${base}/profile`]: { project_id: "p1", roster: [{ id: "builder", enabled: true }] },
  [`${base}/workspaces`]: { projectId: "p1", workspaces: [], grants: [], takeovers: [] },
  [`${base}/always-on`]: { projectId: "p1", observations: [], runnerLeases: [] },
  [`${base}/reality`]: { projectId: "p1", runs: [] },
  [`${base}/maintenance`]: { projectId: "p1", features: [] },
});
function deferred<T = void>() { let release!: (value: T | PromiseLike<T>) => void; const promise = new Promise<T>((res) => { release = res; }); return { promise, release }; }
function mountDestination(read: (count: number) => unknown, post: (path: string) => unknown) {
  const user = userEvent.setup(), posts: string[] = [], unexpected: string[] = []; let reads = 0;
  vi.spyOn(client, "request").mockImplementation(async (method, path) => {
    if (method === "GET" && path === `${base}/profile`) return { project_id: "p1", roster: [{ id: "builder", enabled: true }] } as never;
    if (method === "GET" && path === endpoint) return (await read(++reads)) as never;
    if (method === "POST" && (path === `${writes}/resume` || path === `${writes}/abandon`)) { posts.push(path); return (await post(path)) as never; }
    unexpected.push(`${method} ${path}`); throw new Error("No other requests accepted");
  });
  render(<RecordDestination projectId="p1" destination="continuity" onBack={vi.fn()} />);
  return { user, posts, reads: () => reads, unexpected };
}
afterEach(() => { cleanup(); vi.restoreAllMocks(); });
const resumeName = "Resume checkpoint ckpt-synthetic", abandonName = "Abandon checkpoint ckpt-synthetic";
const findAbandonDialog = (id = "ckpt-synthetic") => screen.findByRole("dialog", { name: new RegExp(`Abandon checkpoint “${id}”\\?`) });

describe("Continuity safeguards (UX-1007 and UX-1008)", () => {
  it("UX-1007: requires confirmation on Enter activation and defaults initial focus to Cancel", async () => {
    const h = mountDestination(() => cState("paused_for_owner"), () => cp("abandoned"));
    const abandonBtn = await screen.findByRole("button", { name: abandonName });
    abandonBtn.focus();
    await h.user.keyboard("{Enter}");
    expect(h.posts).toEqual([]);
    const dialog = await findAbandonDialog();
    expect(dialog).toHaveTextContent(/Review synthetic change.*Paused for owner|Paused for owner.*Review synthetic change/);
    expect(within(dialog).getByRole("button", { name: "Cancel" })).toHaveFocus();
    await h.user.keyboard("{Enter}");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(h.posts).toEqual([]);
    expect(screen.getByRole("button", { name: resumeName })).toBeEnabled();
    await waitFor(() => expect(abandonBtn).toHaveFocus());
  });

  it("UX-1007: supports Cancel/Escape focus return and abandons only on explicit confirm", async () => {
    const h = mountDestination((n) => cState(n === 1 ? "paused_for_owner" : "abandoned"), () => cp("abandoned"));
    const abandonBtn = await screen.findByRole("button", { name: abandonName });
    await h.user.click(abandonBtn);
    await h.user.click(within(await findAbandonDialog()).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(abandonBtn).toHaveFocus());
    await h.user.click(abandonBtn);
    fireEvent(await findAbandonDialog(), new Event("cancel", { cancelable: true }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(abandonBtn).toHaveFocus());
    expect(h.posts).toEqual([]);
    await h.user.click(abandonBtn);
    await h.user.click(within(await findAbandonDialog()).getByRole("button", { name: "Abandon checkpoint" }));
    expect(h.posts).toEqual([`${writes}/abandon`]);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(screen.queryByRole("button", { name: resumeName })).toBeNull());
    const status = await screen.findByText("Abandoned checkpoint ckpt-synthetic.");
    await waitFor(() => expect(status).toHaveFocus());
    await waitFor(() => expect(h.reads()).toBe(2));
  });

  it("UX-1007: keeps dialog open with single inline alert on Abandon failure and allows retry", async () => {
    let fail = true;
    const h = mountDestination((n) => cState(n === 1 ? "paused_for_owner" : "abandoned"), () => { if (fail) throw new Error("Refused abandon"); return cp("abandoned"); });
    const abandonBtn = await screen.findByRole("button", { name: abandonName });
    await h.user.click(abandonBtn);
    const dialog = await findAbandonDialog();
    await h.user.click(within(dialog).getByRole("button", { name: "Abandon checkpoint" }));
    expect(await screen.findAllByRole("alert")).toHaveLength(1);
    expect(within(dialog).getByRole("alert")).toHaveTextContent("Could not abandon checkpoint.");
    await h.user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(abandonBtn).toHaveFocus());
    fail = false;
    await h.user.click(abandonBtn);
    await h.user.click(within(await findAbandonDialog()).getByRole("button", { name: "Abandon checkpoint" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: abandonName })).toBeNull());
    expect(h.posts).toEqual([`${writes}/abandon`, `${writes}/abandon`]);
    await waitFor(() => expect(h.reads()).toBe(2));
  });

  it("UX-1008: locks during Resume and removes stale Abandon immediately before refresh finishes", async () => {
    const mutation = deferred(), refresh = deferred();
    const h = mountDestination(async (n) => { if (n === 1) return cState("paused_for_owner"); await refresh.promise; return cState("resumed"); },
      async (path) => { if (path === `${writes}/resume`) { await mutation.promise; return cp("resumed"); } return cp("abandoned"); });
    try {
      await h.user.click(await screen.findByRole("button", { name: resumeName }));
      expect(screen.getByRole("button", { name: abandonName })).toBeDisabled();
      await act(async () => { mutation.release(); });
      await waitFor(() => expect(h.reads()).toBe(2));
      expect(screen.queryByRole("button", { name: abandonName })).toBeNull();
      expect(screen.getByRole("combobox", { name: "Policy bot" })).toBeDisabled();
      await act(async () => { refresh.release(); });
      await waitFor(() => expect(screen.getByRole("combobox", { name: "Policy bot" })).toBeEnabled());
    } finally { await act(async () => { mutation.release(); refresh.release(); }); }
    expect(h.posts).toEqual([`${writes}/resume`]);
  });

  it("UX-1008: never restores stale Abandon on post-Resume refresh failure and recovers on Retry", async () => {
    const mutation = deferred(), refresh = deferred();
    const h = mountDestination(async (n) => { if (n === 1) return cState("paused_for_owner"); if (n === 2) { await refresh.promise; throw new Error("Refresh failed"); } return cState("resumed"); },
      async () => { await mutation.promise; return cp("resumed"); });
    try {
      await h.user.click(await screen.findByRole("button", { name: resumeName }));
      await act(async () => { mutation.release(); });
      await waitFor(() => expect(h.reads()).toBe(2));
      expect(screen.queryByRole("button", { name: abandonName })).toBeNull();
      await act(async () => { refresh.release(); });
      expect(await screen.findByRole("alert")).toHaveTextContent("Could not refresh continuity.");
      expect(screen.queryByRole("button", { name: abandonName })).toBeNull();
      await h.user.click(screen.getByRole("button", { name: "Retry" }));
      await waitFor(() => expect(h.reads()).toBe(3));
      expect(screen.queryByRole("alert")).toBeNull();
      expect(screen.queryByRole("button", { name: abandonName })).toBeNull();
    } finally { await act(async () => { mutation.release(); refresh.release(); }); }
    expect(h.posts).toEqual([`${writes}/resume`]);
  });

  it("Retry after rejected Resume refreshes without resending the mutation", async () => {
    const h = mountDestination(() => cState("paused_for_owner"), () => { throw new Error("Refused"); });
    await h.user.click(await screen.findByRole("button", { name: resumeName }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Could not resume checkpoint.");
    await h.user.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(h.reads()).toBe(2));
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByRole("button", { name: resumeName })).toBeEnabled();
    expect(h.posts).toEqual([`${writes}/resume`]);
  });

  it("UX-1007/1008: closes dialog cleanly on external checkpoint removal and ignores stale cross-project completions", async () => {
    const user = userEvent.setup(), resumeGate = deferred<boolean>(), abandonGate = deferred<boolean>();
    const onResume = vi.fn(() => resumeGate.promise), onAbandon = vi.fn(() => abandonGate.promise);
    const p1 = { projectId: "p1", activeHolds: [], policies: [], checkpoints: [cp("paused_for_owner"), cp("paused_for_owner", "ckpt-other")] } as unknown as CrewContinuityState;
    const p1Empty = cState("", "p1") as unknown as CrewContinuityState, p2 = cState("paused_for_owner", "p2", "ckpt-2") as unknown as CrewContinuityState;
    const view = render(<><h1 data-page-title tabIndex={-1}>Crew</h1><ContinuityCard state={p1} onResumeCheckpoint={onResume} onAbandonCheckpoint={onAbandon} /></>);
    await user.click(screen.getByRole("button", { name: abandonName }));
    await findAbandonDialog();
    view.rerender(<><h1 data-page-title tabIndex={-1}>Crew</h1><ContinuityCard state={p1Empty} disabled onResumeCheckpoint={onResume} onAbandonCheckpoint={onAbandon} /></>);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(document.activeElement).not.toBe(document.body));
    view.rerender(<ContinuityCard state={p1} onResumeCheckpoint={onResume} onAbandonCheckpoint={onAbandon} />);
    await user.click(screen.getByRole("button", { name: resumeName }));
    await user.click(screen.getByRole("button", { name: "Abandon checkpoint ckpt-other" }));
    await user.click(within(await findAbandonDialog("ckpt-other")).getByRole("button", { name: "Abandon checkpoint" }));
    view.rerender(<ContinuityCard state={p2} onResumeCheckpoint={onResume} onAbandonCheckpoint={onAbandon} />);
    await user.click(screen.getByRole("button", { name: "Abandon checkpoint ckpt-2" }));
    const p2Dialog = await findAbandonDialog("ckpt-2");
    await act(async () => { abandonGate.release(true); resumeGate.release(true); });
    expect(p2Dialog).toBeVisible();
    expect(screen.queryByText("Abandoned checkpoint ckpt-other.")).toBeNull();
    expect(screen.getByRole("button", { name: "Resume checkpoint ckpt-2" })).toBeEnabled();
  });

  it("UX-1008: inline Resume clears before refresh, sync throw never deadlocks writes, and Retry keeps Dismiss label", async () => {
    const user = userEvent.setup(), mutation = deferred(), refresh = deferred(), obsGate = deferred(), posts: string[] = [];
    let cReads = 0, aReads = 0;
    vi.spyOn(client, "request").mockImplementation(async (method, path) => {
      const defaults = emptyDefaults();
      if (method === "GET" && path === endpoint) {
        if (++cReads === 1) return cState("paused_for_owner", "p1", "bad/id") as never;
        if (cReads === 2) return cState("paused_for_owner") as never;
        await refresh.promise; return cState("resumed") as never;
      }
      if (method === "GET" && path === `${base}/always-on`) {
        if (++aReads > 1) await obsGate.promise;
        return { projectId: "p1", observations: [{ id: "obs-1", kind: "design_drift", revision: "a1", status: "open" }], runnerLeases: [] } as never;
      }
      if (method === "GET" && path in defaults) return defaults[path] as never;
      if (method === "POST" && path === `${writes}/resume`) { posts.push(path); await mutation.promise; return cp("resumed") as never; }
      if (method === "POST" && path.endsWith("/dismiss")) throw new Error("dismiss fail");
      throw new Error(`unexpected ${method} ${path}`);
    });
    try {
      render(<ActivityRecords projectId="p1" />);
      await user.click(await screen.findByRole("button", { name: "Resume" }));
      expect(await screen.findByText("Could not resume checkpoint.")).toBeVisible();
      await user.click(screen.getByRole("button", { name: "Retry" }));
      await waitFor(() => expect(cReads).toBe(2));
      await user.click(await screen.findByRole("button", { name: "Resume" }));
      await act(async () => { mutation.release(); });
      await waitFor(() => expect(cReads).toBe(3));
      expect(screen.queryByRole("button", { name: "Resume" })).toBeNull();
      await user.click(screen.getByRole("button", { name: "Dismiss" }));
      expect(await screen.findByText(/Could not dismiss observation\./)).toBeVisible();
      await user.click(screen.getByRole("button", { name: "Retry" }));
      await waitFor(() => expect(aReads).toBe(2));
      const dismissBtn = screen.getByRole("button", { name: "Dismiss" });
      expect(dismissBtn).toBeDisabled();
      expect(dismissBtn.closest("[data-record='always-on']")).toHaveAttribute("data-state", "ready");
      expect(screen.queryByRole("button", { name: "Dismissing…" })).toBeNull();
      await act(async () => { obsGate.release(); refresh.release(); });
      expect(posts).toEqual([`${writes}/resume`]);
    } finally { await act(async () => { mutation.release(); refresh.release(); obsGate.release(); }); }
  });
});
