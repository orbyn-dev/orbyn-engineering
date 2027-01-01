import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { Checkpoint, FileDiff } from "../../../../api/types";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { DiffPanel } from "../DiffPanel";
import {
  apiError,
  createFakeDiffServer,
  deferredResponse,
  type DiffRequest,
  type FakeDiffServer,
} from "../support/fakeDiffServer";

const TURN_A: Checkpoint = { run_id: "run-a", start: "s-a", end: "e-a", created_at: "2026-11-12T14:12:00" };
const TURN_B: Checkpoint = { run_id: "run-b", start: "s-b", end: "e-b", created_at: "2026-11-12T14:31:00" };

const FILE_WORKTREE: FileDiff = {
  path: "worktree/scratch.ts",
  status: "modified",
  additions: 1,
  deletions: 0,
  patch: "@@ -1 +1,2 @@\n same\n+worktree edit\n",
};
const FILE_TURN_A: FileDiff = {
  path: "turn-a/alpha.ts",
  status: "modified",
  additions: 2,
  deletions: 1,
  patch: "@@ -1 +1,2 @@\n-old a\n+new a1\n+new a2\n",
};
const FILE_TURN_B: FileDiff = {
  path: "turn-b/beta.ts",
  status: "modified",
  additions: 3,
  deletions: 0,
  patch: "@@ -1 +1,4 @@\n base\n+b1\n+b2\n+b3\n",
};

let activeServer: FakeDiffServer | null = null;

function setThreadState(activeRunId: string | null = null) {
  useWorkspace.setState({
    threads: {
      t: {
        id: "t",
        cwd: "/repo",
        active_run: activeRunId ? { id: activeRunId, state: "running" } : null,
        worktree: { path: "/repo", branch: "fix/login", base: "main" },
      } as never,
    },
  });
}

function setupTwoTurnServer(initialCheckpoints: Checkpoint[] = [TURN_A]) {
  const server = createFakeDiffServer();
  activeServer = server;
  server.setCheckpoints(initialCheckpoints);
  server.onDiff((req: DiffRequest) => {
    if (req.scope === "turn") {
      if (req.run === TURN_A.run_id) return [FILE_TURN_A];
      if (req.run === TURN_B.run_id) return [FILE_TURN_B];
      return [];
    }
    return [FILE_WORKTREE];
  });
  setThreadState(null);
  return server;
}

async function openTurnScope(user: ReturnType<typeof userEvent.setup>) {
  render(<DiffPanel threadId="t" />);
  await screen.findByRole("button", { name: "Scope: Working tree" });
  await user.click(screen.getByRole("button", { name: "Scope: Working tree" }));
  await user.click(await screen.findByRole("menuitem", { name: "Turn" }));
  return screen.findByRole("menu", { name: "Turn" });
}

beforeEach(() => {
  Element.prototype.scrollIntoView = () => undefined;
});

afterEach(() => {
  activeServer?.restore();
  activeServer = null;
});

describe("UX-1109: Restore files binds to the reviewed turn across checkpoint updates", () => {
  it("implicit latest turn A after dismissing Turn picker with Escape keeps restoring turn A when turn B appends", async () => {
    const user = userEvent.setup();
    const server = setupTwoTurnServer([TURN_A]);
    await openTurnScope(user);

    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Turn" })).toBeNull());
    expect(await screen.findByRole("button", { name: "Compare start to turn 1" })).toBeInTheDocument();
    await screen.findByText("new a1");

    await user.click(await screen.findByRole("button", { name: "Restore files to before this response" }));
    const dialog = await screen.findByRole("dialog", { name: "Restore files?" });
    expect(dialog).toHaveTextContent(/before Turn 1\./);
    expect(within(dialog).getByText("Target: Turn 1 · 14:12 · +2 −1 · 1 file")).toBeInTheDocument();
    expect(server.restoreCalls).toHaveLength(0);

    server.setCheckpoints([TURN_A, TURN_B]);
    act(() => {
      useThreadLogs.getState().touchDiff("t");
    });

    await waitFor(() => expect(screen.getByRole("button", { name: "Compare turn 1 to turn 2" })).toBeInTheDocument());
    expect(dialog).toHaveTextContent(/before Turn 1\./);
    expect(within(dialog).getByRole("status")).toHaveTextContent("Changes now shows Turn 2; confirming still restores Turn 1.");

    const confirm = within(dialog).getByRole("button", { name: "Restore files" });
    await waitFor(() => expect(confirm).toBeEnabled());
    await user.click(confirm);

    await waitFor(() => expect(server.restoreCalls).toEqual([{ threadId: "t", run_id: TURN_A.run_id, point: "start" }]));
  });

  it("explicit turn A survives turn B append and unrelated worktree refresh, restoring turn A", async () => {
    const user = userEvent.setup();
    const server = setupTwoTurnServer([TURN_A]);
    const menu = await openTurnScope(user);

    await user.click(within(menu).getByRole("menuitem", { name: /^Turn 1/ }));
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Turn" })).toBeNull());
    await screen.findByText("new a1");

    await user.click(await screen.findByRole("button", { name: "Restore files to before this response" }));
    const dialog = await screen.findByRole("dialog", { name: "Restore files?" });
    expect(within(dialog).getByText("Target: Turn 1 · 14:12 · +2 −1 · 1 file")).toBeInTheDocument();

    // First an unrelated worktree refresh bumps diffVersion with checkpoints unchanged, then turn B appends.
    act(() => {
      useThreadLogs.getState().touchDiff("t");
    });
    await waitFor(() => expect(within(dialog).getByRole("button", { name: "Restore files" })).toBeEnabled());

    server.setCheckpoints([TURN_A, TURN_B]);
    act(() => {
      useThreadLogs.getState().touchDiff("t");
    });

    await waitFor(() => expect(within(dialog).getByRole("button", { name: "Restore files" })).toBeEnabled());
    expect(screen.getByRole("button", { name: "Compare start to turn 1" })).toBeInTheDocument();
    expect(within(dialog).queryByRole("alert")).toBeNull();

    await user.click(within(dialog).getByRole("button", { name: "Restore files" }));
    await waitFor(() => expect(server.restoreCalls).toEqual([{ threadId: "t", run_id: TURN_A.run_id, point: "start" }]));
  });

  it("explicit turn A invalidates confirmation when turn A is removed and never falls back to turn B", async () => {
    const user = userEvent.setup();
    const server = setupTwoTurnServer([TURN_A]);
    const menu = await openTurnScope(user);

    await user.click(within(menu).getByRole("menuitem", { name: /^Turn 1/ }));
    await screen.findByText("new a1");

    await user.click(await screen.findByRole("button", { name: "Restore files to before this response" }));
    const dialog = await screen.findByRole("dialog", { name: "Restore files?" });
    expect(within(dialog).getByRole("button", { name: "Restore files" })).toBeEnabled();

    server.setCheckpoints([TURN_B]);
    act(() => {
      useThreadLogs.getState().touchDiff("t");
    });

    const alert = await within(dialog).findByRole("alert");
    expect(alert).toHaveTextContent("Turn 1 is no longer available in this thread.");
    expect(within(dialog).getByRole("button", { name: "Restore files" })).toBeDisabled();
    expect(server.restoreCalls).toHaveLength(0);

    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Restore files?" })).toBeNull());
    await screen.findByText("b1");
    expect(server.restoreCalls).toHaveLength(0);
  });

  it("stays mounted while checkpoints refresh in flight, and stays invalidated if a run starts", async () => {
    const user = userEvent.setup();
    const server = setupTwoTurnServer([TURN_A]);
    await openTurnScope(user);
    await user.keyboard("{Escape}");
    await screen.findByText("new a1");

    await user.click(await screen.findByRole("button", { name: "Restore files to before this response" }));
    const dialog = await screen.findByRole("dialog", { name: "Restore files?" });

    const deferred = deferredResponse<Checkpoint[]>();
    server.onCheckpoints(() => deferred.promise);
    act(() => {
      useThreadLogs.getState().touchDiff("t");
    });

    expect(screen.getByRole("dialog", { name: "Restore files?" })).toBe(dialog);
    expect(within(dialog).getByRole("status")).toHaveTextContent("Verifying turn availability…");
    expect(within(dialog).getByRole("button", { name: "Restore files" })).toBeDisabled();

    await act(async () => {
      deferred.resolve([TURN_A, TURN_B]);
    });
    await waitFor(() => expect(within(dialog).getByRole("button", { name: "Restore files" })).toBeEnabled());

    // Starting an active run invalidates eligibility and latches until dismissed.
    act(() => setThreadState("run-live"));

    expect(await within(dialog).findByRole("alert")).toHaveTextContent("A run is in progress.");
    expect(within(dialog).getByRole("button", { name: "Restore files" })).toBeDisabled();

    act(() => setThreadState(null));
    expect(within(dialog).getByRole("button", { name: "Restore files" })).toBeDisabled();
    expect(server.restoreCalls).toHaveLength(0);
  });

  it("explicit Turn 1 survives switching to Working tree and back to Turn, and Target keeps full totals with Hide test files on", async () => {
    const user = userEvent.setup();
    const turnATest: FileDiff = { path: "turn-a/alpha.test.ts", status: "modified", additions: 4, deletions: 0, patch: "@@ -1 +1 @@\n-old\n+new\n" };
    useUi.setState({ diffHideTests: true });
    const server = setupTwoTurnServer([TURN_A, TURN_B]);
    server.onDiff((req) => (req.scope === "turn" && req.run === TURN_A.run_id ? [FILE_TURN_A, turnATest] : [FILE_TURN_B]));
    const menu = await openTurnScope(user);

    await user.click(within(menu).getByRole("menuitem", { name: /^Turn 1/ }));
    expect(await screen.findByRole("button", { name: "Compare start to turn 1" })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Scope: Turn" }));
    await user.click(await screen.findByRole("menuitem", { name: "Working tree" }));
    expect(await screen.findByRole("button", { name: "Scope: Working tree" })).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Scope: Working tree" }));
    await user.click(await screen.findByRole("menuitem", { name: "Turn" }));
    await user.keyboard("{Escape}");
    expect(await screen.findByRole("button", { name: "Compare start to turn 1" })).toBeInTheDocument();

    await user.click(await screen.findByRole("button", { name: "Restore files to before this response" }));
    const dialog = await screen.findByRole("dialog", { name: "Restore files?" });
    expect(within(dialog).getByText("Target: Turn 1 · 14:12 · +6 −1 · 2 files")).toBeInTheDocument();
  });

  it("checkpoint refresh 500 latches invalidation, Cancel recovers focus inside Changes, and reopening clears the latch", async () => {
    const user = userEvent.setup();
    const server = setupTwoTurnServer([TURN_A, TURN_B]);
    const menu = await openTurnScope(user);
    await user.click(within(menu).getByRole("menuitem", { name: /^Turn 1/ }));
    await screen.findByText("new a1");

    await user.click(await screen.findByRole("button", { name: "Restore files to before this response" }));
    const dialog = await screen.findByRole("dialog", { name: "Restore files?" });

    server.onCheckpoints(() => apiError("internal", "Failed", 500));
    act(() => {
      useThreadLogs.getState().touchDiff("t");
    });

    const alert = await within(dialog).findByRole("alert");
    expect(alert).toHaveTextContent("Couldn’t verify whether Turn 1 is still available.");
    expect(within(dialog).getByRole("button", { name: "Restore files" })).toBeDisabled();

    // Cancel after invalidation keeps focus inside Changes via fallbackFocus.
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog", { name: "Restore files?" })).toBeNull());
    await waitFor(() => expect(screen.getByRole("button", { name: "Create pull request" })).toHaveFocus());

    // Recover checkpoints and reopen Restore: latch is cleared and confirming succeeds.
    server.setCheckpoints([TURN_A, TURN_B]);
    act(() => {
      useThreadLogs.getState().touchDiff("t");
    });
    const reopen = await screen.findByRole("button", { name: "Restore files to before this response" });
    await user.click(reopen);
    const fresh = await screen.findByRole("dialog", { name: "Restore files?" });
    expect(within(fresh).queryByRole("alert")).toBeNull();
    const confirm = within(fresh).getByRole("button", { name: "Restore files" });
    await waitFor(() => expect(confirm).toBeEnabled());
    await user.click(confirm);
    await waitFor(() => expect(server.restoreCalls).toEqual([{ threadId: "t", run_id: TURN_A.run_id, point: "start" }]));
  });
});
