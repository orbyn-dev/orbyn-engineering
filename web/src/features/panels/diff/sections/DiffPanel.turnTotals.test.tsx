import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createReposMock } from "../../../../../mock/repos";
import { ApiFailure, api } from "../../../../api/client";
import { pullsApi } from "../../../../api/pulls";
import type { FileDiff } from "../../../../api/types";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import { useWorkspace } from "../../../../product/state/workspace";
import { chooseRepo, setReposApi, type ThreadRepo } from "../../../repos";
import * as panelsApi from "../../api";
import type { DiffBookmark } from "../diffBookmark";
import { DiffPanel } from "../DiffPanel";

const FILE: FileDiff = {
  path: "auth/redirect.ts",
  status: "modified",
  additions: 2,
  deletions: 1,
  patch: "diff --git a/auth/redirect.ts b/auth/redirect.ts\nindex 1111111..2222222 100644\n--- a/auth/redirect.ts\n+++ b/auth/redirect.ts\n@@ -14,3 +14,4 @@ after(req)\n export function after(req) {\n-  return \"/home\"\n+  const next = req.query.next\n+  return inside(next) ? next : \"/\"\n }\n",
};
const DISK = `${"// filler\n".repeat(13)}export function after(req) {\n  const next = req.query.next\n  return inside(next) ? next : "/"\n}\n`;
const repos: ThreadRepo[] = [
  { repo_id: "p", name: "app", branch: "fix/login", base_branch: "main", added: 1, deleted: 0, trusted: true, files: ["auth/redirect.ts"] },
  { repo_id: "planner", name: "orbyn-planner", branch: "fix/plan", base_branch: "develop", added: 2, deleted: 1, trusted: true, files: ["auth/redirect.ts"] },
];
const patchOf = (additions: number, deletions: number, path: string): FileDiff => ({
  path,
  status: "modified",
  additions,
  deletions,
  patch: "",
});

function setup() {
  const diff = vi.spyOn(api, "diff").mockResolvedValue([FILE]);
  vi.spyOn(api, "checkpoints").mockResolvedValue([]);
  vi.spyOn(api, "commits").mockResolvedValue([]);
  vi.spyOn(api, "jjStatus").mockResolvedValue(null);
  vi.spyOn(api, "branches").mockResolvedValue([]);
  vi.spyOn(pullsApi, "linked").mockResolvedValue([]);
  vi.spyOn(api, "resolveThreadPath").mockResolvedValue({
    cwd: "/repo",
    checkout_path: "auth/redirect.ts",
    repository_path: "auth/redirect.ts",
  });
  vi.spyOn(panelsApi, "readThreadFile").mockResolvedValue({
    path: "auth/redirect.ts",
    content: DISK,
    revision: "r1",
    size: DISK.length,
    binary: false,
    truncated: false,
    max_bytes: 1048576,
    read_only: false,
  });
  vi.spyOn(panelsApi, "saveThreadFile").mockResolvedValue({ revision: "r2" } as never);
  useWorkspace.setState({
    threads: {
      t: {
        id: "t",
        project_id: "p",
        cwd: "/repo",
        active_run: null,
        worktree: { path: "/repo", branch: "fix/login", base: "main" },
      } as never,
    },
  });
  return { diff };
}

beforeEach(() => {
  Element.prototype.scrollIntoView = vi.fn();
  HTMLDialogElement.prototype.showModal ??= function showModal(this: HTMLDialogElement) {
    this.setAttribute("open", "");
  };
});
afterEach(() => {
  chooseRepo("t", null);
  setReposApi(null);
  vi.restoreAllMocks();
});

it("loads turn totals lazily in one summary read and does not re-fetch unchanged turns on reopen", async () => {
  const user = userEvent.setup();
  setReposApi(createReposMock({ threads: { t: repos } }));
  const { diff } = setup();
  const totalsRead = vi.spyOn(api, "turnTotals").mockResolvedValue([
    { run_id: "r1", added: 1, removed: 0, files: 1, skipped: 0 },
    { run_id: "r2", added: 2, removed: 1, files: 2, skipped: 1 },
    { run_id: "r3", added: 3, removed: 1, files: 2, skipped: 0 },
  ]);
  vi.spyOn(api, "checkpoints").mockResolvedValue([
    { run_id: "r1", start: "s1", end: "e1", created_at: "2026-11-12T14:10:00" },
    { run_id: "r2", start: "s2", end: "e2", created_at: "2026-11-12T14:20:00" },
    { run_id: "r3", start: "s3", end: "e3", created_at: "2026-11-12T14:30:00" },
  ]);
  diff.mockImplementation(async (_t, _s, scope, repoId) => {
    if (typeof scope === "string" && scope.startsWith("turn")) {
      return repoId === "planner" ? [patchOf(2, 1, "b.ts")] : [patchOf(1, 0, "a.ts")];
    }
    return [];
  });
  const bookmark: { current: DiffBookmark | null } = {
    current: {
      threadId: "t",
      repoId: undefined,
      scope: "turn&run=r3",
      source: "turn",
      pickedRun: null,
      picked: null,
      pickedBase: null,
      path: null,
      top: 0,
      listTop: 0,
      full: false,
      filter: "",
      allFiles: false,
      collapsed: false,
    },
  };
  render(<DiffPanel threadId="t" bookmark={bookmark} />);
  await screen.findByRole("button", { name: "Compare turn 2 to turn 3" });
  await waitFor(() => expect(diff.mock.calls.some((call) => call[2] === "turn&run=r3")).toBe(true));

  // Only the active turn (r3) is fetched while the Turn picker is closed — never r1 or r2.
  const nonActiveCalls = () => diff.mock.calls.filter((call) => call[2] === "turn&run=r1" || call[2] === "turn&run=r2");
  expect(nonActiveCalls()).toHaveLength(0);
  expect(totalsRead).not.toHaveBeenCalled();

  // Bumping diffVersion while the Turn picker stays closed must still NOT trigger N × R turn-totals fan-out.
  const activeCountBefore = diff.mock.calls.filter((call) => call[2] === "turn&run=r3").length;
  act(() => useThreadLogs.getState().touchDiff("t"));
  await waitFor(() => expect(diff.mock.calls.filter((call) => call[2] === "turn&run=r3").length).toBeGreaterThan(activeCountBefore));
  expect(nonActiveCalls()).toHaveLength(0);
  expect(totalsRead).not.toHaveBeenCalled();

  // Opening the Turn picker lazily reads the summary once, with no full diff per turn or repository.
  await user.click(screen.getByRole("button", { name: "Compare turn 2 to turn 3" }));
  const picker = await screen.findByRole("menu", { name: "Turn" });
  const rows = within(picker).getAllByRole("menuitem");
  expect(rows.map((item) => item.getAttribute("data-label"))).toEqual(["Turn 3", "Turn 2", "Turn 1"]);
  await waitFor(() => {
    expect(rows[0]).toHaveTextContent("14:30 · +3 −1 · 2 files");
    expect(rows[1]).toHaveTextContent("14:20 · +2 −1 · 2 files · 1 repo not counted");
    expect(rows[2]).toHaveTextContent("14:10 · +1 −0 · 1 file");
  });
  expect(totalsRead).toHaveBeenCalledTimes(1);
  expect(totalsRead).toHaveBeenCalledWith("t", expect.any(AbortSignal));
  expect(nonActiveCalls()).toHaveLength(0);

  // Closing and reopening the Turn picker without version/turns changing must NOT re-fetch totals.
  await user.keyboard("{Escape}");
  expect(screen.queryByRole("menu", { name: "Turn" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Compare turn 2 to turn 3" }));
  const reopened = await screen.findByRole("menu", { name: "Turn" });
  expect(within(reopened).getAllByRole("menuitem")[0]).toHaveTextContent("14:30 · +3 −1 · 2 files");
  expect(totalsRead).toHaveBeenCalledTimes(1);
  expect(nonActiveCalls()).toHaveLength(0);
});

it.each([404, 405])("keeps per-turn reads only when the summary route is missing (%i)", async (status) => {
  const user = userEvent.setup();
  setReposApi(createReposMock({ threads: { t: repos } }));
  const { diff } = setup();
  vi.spyOn(api, "turnTotals").mockRejectedValue(new ApiFailure("not_found", "No such route.", status));
  vi.spyOn(api, "checkpoints").mockResolvedValue([
    { run_id: "r1", start: "s1", end: "e1", created_at: "2026-11-12T14:10:00" },
    { run_id: "r2", start: "s2", end: "e2", created_at: "2026-11-12T14:20:00" },
  ]);
  diff.mockResolvedValue([patchOf(1, 0, "a.ts")]);
  render(<DiffPanel threadId="t" />);
  await screen.findByRole("button", { name: "Scope: Working tree" });
  await user.click(screen.getByRole("button", { name: "Scope: Working tree" }));
  await user.click(await screen.findByRole("menuitem", { name: "Turn" }));
  const picker = await screen.findByRole("menu", { name: "Turn" });
  await waitFor(() => expect(within(picker).getAllByRole("menuitem")[0]).toHaveTextContent("14:20 · +2 −0 · 2 files"));
  expect(diff.mock.calls.filter((call) => call[2] === "turn&run=r1")).toHaveLength(2);
});

it.each([[500, "http_500"], [0, "network_error"]] as const)("does not fan out per-turn reads when the summary read fails (%i)", async (status, code) => {
  const user = userEvent.setup();
  setReposApi(createReposMock({ threads: { t: repos } }));
  const { diff } = setup();
  vi.spyOn(api, "turnTotals").mockRejectedValue(new ApiFailure(code, "The summary failed.", status));
  vi.spyOn(api, "checkpoints").mockResolvedValue([
    { run_id: "r1", start: "s1", end: "e1", created_at: "2026-11-12T14:10:00" },
    { run_id: "r2", start: "s2", end: "e2", created_at: "2026-11-12T14:20:00" },
  ]);
  diff.mockResolvedValue([patchOf(1, 0, "a.ts")]);
  render(<DiffPanel threadId="t" />);
  await screen.findByRole("button", { name: "Scope: Working tree" });
  await user.click(screen.getByRole("button", { name: "Scope: Working tree" }));
  await user.click(await screen.findByRole("menuitem", { name: "Turn" }));
  const picker = await screen.findByRole("menu", { name: "Turn" });
  await waitFor(() => expect(within(picker).getAllByRole("menuitem")[0]).toHaveTextContent("14:20"));
  expect(within(picker).getAllByRole("menuitem")[0]).not.toHaveTextContent("+");
  expect(diff.mock.calls.filter((call) => call[2] === "turn&run=r1")).toHaveLength(0);
});
