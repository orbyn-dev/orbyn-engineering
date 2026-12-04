import userEvent from "@testing-library/user-event";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import { pullsApi } from "../../../api/pulls";
import type { FileDiff } from "../../../api/types";
import type { VcsBranch } from "../../../generated/VcsBranch";
import { useWorkspace } from "../../../product/state/workspace";
import { useExplorer } from "../../workspace";
import { DiffPanel } from "./DiffPanel";

let push: (branch: VcsBranch) => void = () => undefined;
vi.mock("../../../api/vcsBranch", () => ({
  followVcsBranch: (_pairs: unknown, onBranch: (branch: VcsBranch) => void) => {
    push = onBranch;
    return () => undefined;
  },
}));

const file = (path: string): FileDiff => ({ path, status: "modified", additions: 1, deletions: 0, patch: `@@ -1 +1,2 @@\n a\n+b\n` });
const list = (current: string) => ["A", "B"].map((name) => ({ name, current: name === current, remote: false }));
const worktree = (branch: string) => ({ id: "w", path: "/repo", name: "repo", branch, detached: false, head: "abc", is_main: true, is_subfolder: false, read_only: false, read_only_reason: null, threads: [{ id: "t", title: "T", running: false }], dirty: null });
const seed = (branch: string) =>
  useExplorer.setState({ worktrees: { p: { data: { project_id: "p", git: true, worktrees: [worktree(branch)] } as never, loading: false, error: null } } });
const frame = (branch: string, head = "abc"): VcsBranch => ({ project_id: "p", worktree_id: "w", branch, detached: false, head, upstream: null, ahead: 0, behind: 0 });

beforeEach(() => {
  Element.prototype.scrollIntoView = vi.fn();
  useExplorer.getState().reset();
  vi.spyOn(api, "checkpoints").mockResolvedValue([]);
  vi.spyOn(api, "commits").mockResolvedValue([]);
  vi.spyOn(api, "jjStatus").mockResolvedValue(null);
  vi.spyOn(pullsApi, "linked").mockResolvedValue([]);
  useWorkspace.setState({ threads: { t: { id: "t", project_id: "p", cwd: "/repo", active_run: null, worktree: { path: "/repo", branch: "A", base: "main" } } as never } });
});
afterEach(() => vi.restoreAllMocks());

it("vcs-branch-live: a branch switched outside the app reads the changes shown again, not only the branch list", async () => {
  seed("A");
  let now = "A";
  vi.spyOn(api, "branches").mockImplementation(async () => list(now));
  vi.spyOn(api, "diff").mockImplementation(async () => [file(now === "A" ? "only-on-a.ts" : "only-on-b.ts")]);
  render(<DiffPanel threadId="t" />);
  const files = async () => within(await screen.findByRole("group", { name: "Changed files" }));
  expect((await files()).getByRole("button", { name: /only-on-a\.ts/ })).toBeInTheDocument();
  now = "B";
  act(() => push(frame("B")));
  await waitFor(async () => expect((await files()).getByRole("button", { name: /only-on-b\.ts/ })).toBeInTheDocument());
  expect((await files()).queryByRole("button", { name: /only-on-a\.ts/ })).toBeNull();
});

it("vcs-branch-live: a checkout that landed after the branch list was read and before the worktree was read refreshes the list", async () => {
  // The explorer holds nothing for this project yet, and its read never answers: the list is the first thing read.
  useExplorer.setState({ loadWorktrees: () => new Promise(() => undefined) });
  let now = "A";
  const branches = vi.spyOn(api, "branches").mockImplementation(async () => list(now));
  vi.spyOn(api, "diff").mockResolvedValue([file("x.ts")]);
  render(<DiffPanel threadId="t" />);
  await screen.findByRole("button", { name: "Scope: Working tree" });
  await waitFor(() => expect(branches).toHaveBeenCalledTimes(1));
  now = "B";
  act(() => seed("B"));
  await waitFor(() => expect(branches).toHaveBeenCalledTimes(2));
});

it("vcs-branch-live: a commit made outside the app on the same branch reads the changes shown again", async () => {
  seed("A");
  let head = "abc";
  vi.spyOn(api, "branches").mockResolvedValue(list("A"));
  vi.spyOn(api, "diff").mockImplementation(async () => [file(head === "abc" ? "before-commit.ts" : "after-commit.ts")]);
  render(<DiffPanel threadId="t" />);
  const files = async () => within(await screen.findByRole("group", { name: "Changed files" }));
  expect((await files()).getByRole("button", { name: /before-commit\.ts/ })).toBeInTheDocument();
  head = "def";
  act(() => push(frame("A", "def")));
  await waitFor(async () => expect((await files()).getByRole("button", { name: /after-commit\.ts/ })).toBeInTheDocument());
});

const commit = (sha: string) => ({ sha: sha.padEnd(40, "0"), author: "Jo", date: new Date().toISOString(), subject: `Commit ${sha}` });

it("vcs-branch-live: in Commit scope a branch switched outside the app reads the commits again, and the implicit commit follows the new list", async () => {
  const user = userEvent.setup();
  seed("A");
  let now = "A";
  vi.spyOn(api, "branches").mockImplementation(async () => list(now));
  const commits = vi.spyOn(api, "commits").mockImplementation(async () => [commit(now === "A" ? "aaa1111" : "bbb2222")]);
  const diff = vi.spyOn(api, "diff").mockResolvedValue([file("x.ts")]);
  render(<DiffPanel threadId="t" />);
  await user.click(await screen.findByRole("button", { name: "Scope: Working tree" }));
  await user.click(await screen.findByRole("menuitem", { name: "Commit" }));
  await waitFor(() => expect(diff.mock.calls.some((call) => String(call[2]).includes("sha=aaa1111"))).toBe(true));
  now = "B";
  act(() => push(frame("B")));
  await waitFor(() => expect(commits.mock.calls.length).toBeGreaterThan(1));
  await waitFor(() => expect(diff.mock.calls.some((call) => String(call[2]).includes("sha=bbb2222"))).toBe(true));
});
