import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import type { FileDiff, Thread } from "../../../api/types";
import type { BranchDetail } from "../../../generated/BranchDetail";
import { useWorkspace } from "../../../product/state/workspace";
import { pullsApi, threadApi } from "../api";
import { BranchNoPull, type BranchGitDialog } from "./BranchNoPull";

const Dialog: BranchGitDialog = ({ plan, initialTitle, onClose }) => (
  <div role="dialog" aria-label={plan.title}>
    <input aria-label="Pull request title" defaultValue={initialTitle} />
    <button onClick={onClose}>Close</button>
  </div>
);

const thread = { id: "t1", project_id: "p", title: "Return to the page people came from", worktree: { path: "/w", branch: "fix/login", base: "main" } } as Thread;
const none = (over: Partial<BranchDetail> = {}): BranchDetail => ({ repo_id: "r", branch: "fix/login", remote_ref: null, pull_request: null, ...over });
const rows = [
  { path: "a.ts", status: "M", additions: 3, deletions: 1, patch: "" },
  { path: "b.ts", status: "M", additions: 1, deletions: 2, patch: "" },
] as FileDiff[];

beforeEach(() => {
  useWorkspace.setState({ threads: { t1: thread }, projects: { data: [{ id: "p", name: "orbyn-engineering" }], error: null, loading: false } } as never);
  vi.spyOn(threadApi, "diff").mockResolvedValue(rows);
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useWorkspace.setState({ threads: {} } as never);
});

describe("BranchNoPull", () => {
  it("pr-detail-none: names the branch and project, drafts the title and counts what changed", async () => {
    vi.spyOn(pullsApi, "branchDetail").mockResolvedValue(none());
    render(<BranchNoPull projectId="p" branch="fix/login" GitDialog={Dialog} />);
    expect(await screen.findByText("No pull request for fix/login")).toBeInTheDocument();
    expect(screen.getByText("orbyn-engineering")).toBeInTheDocument();
    expect(await screen.findByText("2 files changed, +4 −3, not pushed.")).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Title" })).toHaveValue("Return to the page people came from");
    expect(screen.getByRole("button", { name: "Open a pull request" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Push" })).toBeInTheDocument();
  });

  it("pr-detail-none: Open a pull request opens the git dialog with the title as typed", async () => {
    vi.spyOn(pullsApi, "branchDetail").mockResolvedValue(none());
    render(<BranchNoPull projectId="p" branch="fix/login" GitDialog={Dialog} />);
    fireEvent.change(await screen.findByRole("textbox", { name: "Title" }), { target: { value: "Go back" } });
    fireEvent.click(screen.getByRole("button", { name: "Open a pull request" }));
    expect(screen.getByRole("dialog", { name: "Create pull request" })).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Pull request title" })).toHaveValue("Go back");
  });

  it("pr-detail-none: Push opens the push dialog, and closing it reads the branch again", async () => {
    const read = vi.spyOn(pullsApi, "branchDetail").mockResolvedValue(none());
    render(<BranchNoPull projectId="p" branch="fix/login" GitDialog={Dialog} />);
    fireEvent.click(await screen.findByRole("button", { name: "Push" }));
    expect(screen.getByRole("dialog", { name: "Push" })).toBeInTheDocument();
    read.mockResolvedValue(none({ remote_ref: "origin/fix/login" }));
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Push" })).not.toBeInTheDocument());
    expect(screen.getByText("2 files changed, +4 −3, pushed.")).toBeInTheDocument();
  });

  it("pr-detail-none: with no thread on the branch there is nothing to push from", async () => {
    useWorkspace.setState({ threads: {} } as never);
    vi.spyOn(pullsApi, "branchDetail").mockResolvedValue(none());
    render(<BranchNoPull projectId="p" branch="fix/login" GitDialog={Dialog} />);
    expect(await screen.findByText("No pull request for fix/login")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Open a pull request" })).not.toBeInTheDocument();
  });

  it("pr-detail-none: a failed read offers a retry", async () => {
    const read = vi.spyOn(pullsApi, "branchDetail").mockRejectedValue(new ApiFailure("internal", "boom", 500));
    render(<BranchNoPull projectId="p" branch="fix/login" GitDialog={Dialog} />);
    const retry = await screen.findByRole("button", { name: /retry/i });
    read.mockResolvedValue(none());
    fireEvent.click(retry);
    expect(await screen.findByText("No pull request for fix/login")).toBeInTheDocument();
  });
});
