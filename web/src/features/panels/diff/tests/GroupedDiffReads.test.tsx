import { render, renderHook, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { createReposMock } from "../../../../../mock/repos";
import { api, ApiFailure } from "../../../../api/client";
import { pullsApi } from "../../../../api/pulls";
import type { FileDiff } from "../../../../api/types";
import type { ResolvedForgeIdentity } from "../../../../generated/ResolvedForgeIdentity";
import { useWorkspace } from "../../../../product/state/workspace";
import { chooseRepo, setReposApi, usePickedRepo, type ThreadRepo } from "../../../repos";
import { DiffPanel } from "../DiffPanel";
import { useDiffData } from "../sections/useDiffData";

const FILE: FileDiff = {
  path: "auth/redirect.ts",
  status: "modified",
  additions: 2,
  deletions: 1,
  patch:
    "diff --git a/auth/redirect.ts b/auth/redirect.ts\nindex 1111111..2222222 100644\n--- a/auth/redirect.ts\n+++ b/auth/redirect.ts\n@@ -14,3 +14,4 @@ after(req)\n export function after(req) {\n-  return \"/home\"\n+  const next = req.query.next\n+  return inside(next) ? next : \"/\"\n }\n",
};

const repos: ThreadRepo[] = [
  { repo_id: "p", name: "app", branch: "fix/login", base_branch: "main", added: 2, deleted: 1, trusted: true, files: ["auth/redirect.ts"] },
  { repo_id: "planner", name: "orbyn-planner", branch: "fix/plan", base_branch: "develop", added: 2, deleted: 1, trusted: true, files: ["auth/redirect.ts"] },
];

const READY_IDENTITY: ResolvedForgeIdentity = {
  provider: "github",
  host: "github.com",
  repository: "team/a",
  account: "red",
  rule_scope: "repository",
  rule_target: "team/a",
  rule_label: "repository rule",
  status: "ready",
  available_accounts: ["red"],
  problem: null,
  origin_id: "origin-1",
};

function setupDiffMocks() {
  const diff = vi.spyOn(api, "diff").mockResolvedValue([FILE]);
  vi.spyOn(api, "turnTotals").mockResolvedValue([]);
  vi.spyOn(api, "checkpoints").mockResolvedValue([]);
  vi.spyOn(api, "commits").mockResolvedValue([{ sha: "aaa1111", subject: "subject aaa", author: "Dev", date: "2026-11-20T10:00:00Z" }]);
  vi.spyOn(api, "jjStatus").mockResolvedValue(null);
  vi.spyOn(api, "branches").mockResolvedValue([
    { name: "fix/login", current: true, remote: false },
    { name: "main", current: false, remote: false },
  ] as never);
  vi.spyOn(api, "projectForgeIdentity").mockResolvedValue(READY_IDENTITY);
  vi.spyOn(pullsApi, "linked").mockResolvedValue([]);
  useWorkspace.setState({
    threads: {
      t: { id: "t", project_id: "p", cwd: "/repo", active_run: null, worktree: { path: "/repo", branch: "fix/login", base: "main" } } as never,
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
  vi.unstubAllGlobals();
});

for (const state of ["empty-peer", "visible-peer", "both-fail", "success"] as const) {
  it(`UX-960 grouped working-tree diff ${state}`, async () => {
    vi.stubGlobal("fetch", vi.fn(async () => {
      throw new Error("unexpected synthetic fetch");
    }));
    const mock = createReposMock({ threads: { t: repos } });
    setReposApi(mock);
    const { diff } = setupDiffMocks();
    diff.mockImplementation(async (_t, _s, _scope, id) => {
      if (state === "both-fail" || (id === "planner" && state !== "success")) {
        throw new ApiFailure("unavailable", "Synthetic repository unavailable", 503);
      }
      return state === "empty-peer" ? [] : [FILE];
    });

    render(<DiffPanel threadId="t" />);
    await waitFor(() => expect(diff.mock.calls.some((call) => call[3] === "planner")).toBe(true));

    if (state === "success") {
      expect(await screen.findByRole("button", { name: "Git actions for app" })).toBeVisible();
      expect(await screen.findByRole("button", { name: "Git actions for orbyn-planner" })).toBeVisible();
      expect(screen.queryByRole("alert")).toBeNull();
    } else if (state === "both-fail") {
      const alert = await screen.findByRole("alert");
      expect(alert).toHaveTextContent(/Couldn’t read the changes\./);
      expect(alert).toHaveTextContent(/Synthetic repository unavailable/);
      expect(within(alert).getByRole("button", { name: "Try again" })).toBeVisible();
    } else {
      if (state === "visible-peer") {
        expect(await screen.findByRole("button", { name: "Git actions for app" })).toBeVisible();
      }
      const alert = await screen.findByRole("alert");
      if (state === "empty-peer") {
        expect(screen.queryByText(/No working tree changes/i)).toBeNull();
      }
      expect(alert).toHaveTextContent(/orbyn-planner/);
      expect(alert).toHaveTextContent(/unavailable|incomplete|couldn.t (load|read)|failed to (load|read)/i);
      expect(within(alert).getByRole("button", { name: "Retry" })).toBeVisible();
    }
    expect(mock.writes).toEqual([]);
  });
}

it("UX-960 Retry recovers cleanly from empty-peer and visible-peer partial read failures", async () => {
  vi.stubGlobal("fetch", vi.fn(async () => {
    throw new Error("unexpected synthetic fetch");
  }));
  const mock = createReposMock({ threads: { t: repos } });
  setReposApi(mock);
  const { diff } = setupDiffMocks();
  let failPlanner = true;
  let emptyPeer = true;
  diff.mockImplementation(async (_t, _s, _scope, id) => {
    if (id === "planner" && failPlanner) {
      throw new ApiFailure("unavailable", "Synthetic repository unavailable", 503);
    }
    return emptyPeer && id !== "planner" ? [] : [FILE];
  });

  const user = userEvent.setup();
  render(<DiffPanel threadId="t" />);

  // Empty peer + failed planner: never shows No changes; Retry recovers to planner diff.
  const emptyPeerAlert = await screen.findByRole("alert");
  expect(emptyPeerAlert).toHaveTextContent(/orbyn-planner/);
  expect(screen.queryByText(/No working tree changes/i)).toBeNull();
  failPlanner = false;
  await user.click(within(emptyPeerAlert).getByRole("button", { name: "Retry" }));
  expect(await screen.findByRole("button", { name: "Git actions for orbyn-planner" })).toBeVisible();
  expect(screen.queryByRole("alert")).toBeNull();

  // Visible peer + failed planner: Retry recovers both groups and clears the warning.
  emptyPeer = false;
  failPlanner = true;
  await user.click(screen.getByRole("button", { name: "Refresh" }));
  const visiblePeerAlert = await screen.findByRole("alert");
  expect(visiblePeerAlert).toHaveTextContent(/orbyn-planner/);
  expect(screen.getByRole("button", { name: "Git actions for app" })).toBeVisible();
  failPlanner = false;
  await user.click(within(visiblePeerAlert).getByRole("button", { name: "Retry" }));
  expect(await screen.findByRole("button", { name: "Git actions for orbyn-planner" })).toBeVisible();
  expect(screen.getByRole("button", { name: "Git actions for app" })).toBeVisible();
  expect(screen.queryByRole("alert")).toBeNull();
});

it("UX-960 Retry recovers to empty state when all peers are genuinely clean after recovery", async () => {
  const mock = createReposMock({ threads: { t: repos } });
  setReposApi(mock);
  const { diff } = setupDiffMocks();
  let failPlanner = true;
  diff.mockImplementation(async (_t, _s, _scope, id) => {
    if (id === "planner" && failPlanner) {
      throw new ApiFailure("unavailable", "Synthetic repository unavailable", 503);
    }
    return [];
  });

  const user = userEvent.setup();
  render(<DiffPanel threadId="t" />);
  const alert = await screen.findByRole("alert");
  expect(screen.queryByText(/No working tree changes/i)).toBeNull();

  failPlanner = false;
  await user.click(within(alert).getByRole("button", { name: "Retry" }));
  expect(await screen.findByText("No working tree changes")).toBeVisible();
  expect(screen.queryByRole("alert")).toBeNull();
});

it("UX-960 does not treat an untrusted peer repository as a failed diff read", async () => {
  const withUntrusted: ThreadRepo[] = [
    repos[0]!,
    { ...repos[1]!, trusted: false, added: 0, deleted: 0, files: null },
  ];
  setReposApi(createReposMock({ threads: { t: withUntrusted } }));
  const { diff } = setupDiffMocks();
  diff.mockResolvedValue([]);

  render(<DiffPanel threadId="t" />);
  expect(await screen.findByText("No working tree changes")).toBeVisible();
  expect(screen.queryByRole("alert")).toBeNull();
  expect(diff.mock.calls.some((call) => call[3] === "planner")).toBe(false);
});

it("UX-961 reloads secondary file rows and membership totals after a grouped commit", async () => {
  vi.stubGlobal("fetch", vi.fn(async () => {
    throw new Error("unexpected synthetic fetch");
  }));
  const mock = createReposMock({ threads: { t: repos } });
  setReposApi(mock);
  const { diff } = setupDiffMocks();
  let committed = false;
  const git = vi.spyOn(mock, "threadGit").mockImplementation(async () => {
    committed = true;
  });
  const membership = vi.spyOn(mock, "threadRepos").mockImplementation(async () =>
    repos.map((repo) => (committed && repo.repo_id === "planner" ? { ...repo, added: 0, deleted: 0, files: [] } : repo)),
  );
  diff.mockImplementation(async (_t, _s, _scope, id) => (committed && id === "planner" ? [] : [FILE]));

  const user = userEvent.setup();
  render(<DiffPanel threadId="t" />);
  await user.click(await screen.findByRole("button", { name: "Git actions for orbyn-planner" }));
  await user.click(await screen.findByRole("menuitem", { name: "Commit…" }));
  const dialog = await screen.findByRole("dialog", { name: "Commit orbyn-planner" });
  await user.type(within(dialog).getByRole("textbox", { name: "Message" }), "synthetic");

  const initialMembership = membership.mock.calls.length;
  const plannerReads = () => diff.mock.calls.filter((call) => call[3] === "planner").length;
  const beforeReads = plannerReads();

  await user.click(within(dialog).getByRole("button", { name: "Commit" }));
  await waitFor(() => expect(git).toHaveBeenCalledTimes(1));
  expect(git.mock.calls[0]?.[1]).toBe("planner");
  await waitFor(() => expect(membership.mock.calls.length).toBeGreaterThan(initialMembership));
  await waitFor(() => expect(plannerReads()).toBeGreaterThan(beforeReads));

  // Committed secondary files no longer remain stale while primary changes stay visible.
  await waitFor(() => expect(screen.queryByRole("group", { name: "orbyn-planner changes" })).toBeNull());
  expect(screen.getByRole("group", { name: "app changes" })).toBeVisible();
  expect(mock.writes).toEqual([]);
});

it("UX-961 reloads primary file rows and membership totals after a grouped commit on the primary repository", async () => {
  const mock = createReposMock({ threads: { t: repos } });
  setReposApi(mock);
  const { diff } = setupDiffMocks();
  let committedPrimary = false;
  const git = vi.spyOn(mock, "threadGit").mockImplementation(async () => {
    committedPrimary = true;
  });
  const membership = vi.spyOn(mock, "threadRepos").mockImplementation(async () =>
    repos.map((repo) => (committedPrimary && repo.repo_id === "p" ? { ...repo, added: 0, deleted: 0, files: [] } : repo)),
  );
  diff.mockImplementation(async (_t, _s, _scope, id) => (committedPrimary && id === undefined ? [] : [FILE]));

  const user = userEvent.setup();
  render(<DiffPanel threadId="t" />);
  await user.click(await screen.findByRole("button", { name: "Git actions for app" }));
  await user.click(await screen.findByRole("menuitem", { name: "Commit…" }));
  const dialog = await screen.findByRole("dialog", { name: "Commit app" });
  await user.type(within(dialog).getByRole("textbox", { name: "Message" }), "commit primary");

  const initialMembership = membership.mock.calls.length;
  const primaryReads = () => diff.mock.calls.filter((call) => call[2] === "worktree" && call[3] === undefined).length;
  const beforeReads = primaryReads();

  await user.click(within(dialog).getByRole("button", { name: "Commit" }));
  await waitFor(() => expect(git).toHaveBeenCalledTimes(1));
  expect(git.mock.calls[0]?.[1]).toBeNull();
  await waitFor(() => expect(membership.mock.calls.length).toBeGreaterThan(initialMembership));
  await waitFor(() => expect(primaryReads()).toBeGreaterThan(beforeReads));

  await waitFor(() => expect(screen.queryByRole("group", { name: "app changes" })).toBeNull());
  expect(screen.getByRole("group", { name: "orbyn-planner changes" })).toBeVisible();
});

it("UX-960 reloads diff when a peer repository's trusted flag flips in threadRepos", async () => {
  const { diff } = setupDiffMocks();
  const reloadRepos = vi.fn();
  const setSource = vi.fn();
  const untrustedPeer: ThreadRepo[] = [
    repos[0]!,
    { ...repos[1]!, trusted: false, added: 0, deleted: 0, files: null },
  ];
  const { result, rerender } = renderHook(
    ({ list }: { list: ThreadRepo[] }) =>
      useDiffData({
        threadId: "t",
        version: 0,
        source: "worktree",
        setSource,
        resume: null,
        threadRepos: { repos: list, settled: true, failed: false, reload: reloadRepos },
        choice: usePickedRepo("t", list, reloadRepos),
        turnPickerOpen: false,
      }),
    { initialProps: { list: repos } },
  );

  const worktreeCalls = () => diff.mock.calls.filter((call) => call[2] === "worktree");
  await waitFor(() => expect(result.current.diff.status).toBe("ready"));
  expect(worktreeCalls().some((call) => call[3] === "planner")).toBe(true);
  expect(result.current.diffFiles.map((file) => file.repo_id)).toEqual(["p", "planner"]);

  const beforeCount = worktreeCalls().length;
  rerender({ list: untrustedPeer });

  await waitFor(() => {
    expect(worktreeCalls().length).toBeGreaterThan(beforeCount);
    expect(result.current.diff.status).toBe("ready");
    expect(result.current.diffFiles.map((file) => file.repo_id)).toEqual(["p"]);
  });
  const reloadCalls = worktreeCalls().slice(beforeCount);
  expect(reloadCalls).toHaveLength(1);
  expect(reloadCalls[0]?.[3]).toBeUndefined();
});
