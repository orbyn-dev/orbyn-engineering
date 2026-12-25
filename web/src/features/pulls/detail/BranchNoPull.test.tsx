import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import type { BranchDetail } from "../../../generated/BranchDetail";
import type { GitActionResult } from "../../../generated/GitActionResult";
import { useWorkspace } from "../../../product/state/workspace";
import { pullsApi } from "../api";
import { BranchNoPull } from "./BranchNoPull";

const none = (over: Partial<BranchDetail> = {}): BranchDetail => ({
  repo_id: "r",
  branch: "fix/login",
  remote_ref: null,
  pull_request: null,
  title: "Return to the page people came from",
  changes: { base: "origin/main", files: 2, additions: 4, deletions: 3 },
  ...over,
});
const done = (...phases: GitActionResult["phases"]): GitActionResult => ({ phases, notice: null });

beforeEach(() => {
  // No thread works on this branch: everything on the page comes from the branch itself.
  useWorkspace.setState({
    threads: {},
    projects: {
      loading: false,
      data: [{
        id: "p",
        name: "orbyn-engineering",
        path: "/p",
        trusted: true,
        is_git: true,
        created_at: "2026-01-01T00:00:00Z",
        managed: false,
        scratch: false,
      }],
      error: null,
    },
  });
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

describe("BranchNoPull", () => {
  it("pr-detail-none: with no thread it names the branch and project, drafts the title and counts what changed", async () => {
    vi.spyOn(pullsApi, "branchDetail").mockResolvedValue(none());
    render(<BranchNoPull projectId="p" branch="fix/login" />);
    expect(await screen.findByRole("textbox", { name: "Title" })).toHaveValue("Return to the page people came from");
    expect(screen.getByText("No pull request for fix/login")).toBeInTheDocument();
    expect(screen.getByText("orbyn-engineering")).toBeInTheDocument();
    expect(screen.getByText("2 files changed, +4 −3, not pushed.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Open a pull request" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Push" })).toBeInTheDocument();
    expect(screen.queryByText(/No thread works on this branch/)).not.toBeInTheDocument();
  });

  it("pr-detail-none: a pushed branch has no Push button", async () => {
    vi.spyOn(pullsApi, "branchDetail").mockResolvedValue(none({ remote_ref: "origin/fix/login" }));
    render(<BranchNoPull projectId="p" branch="fix/login" />);
    expect(await screen.findByText("2 files changed, +4 −3, pushed.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Push" })).not.toBeInTheDocument();
  });

  it("pr-detail-none: a branch with nothing ahead of its base says only whether it is pushed", async () => {
    vi.spyOn(pullsApi, "branchDetail").mockResolvedValue(none({ changes: { base: "origin/main", files: 0, additions: 0, deletions: 0 } }));
    render(<BranchNoPull projectId="p" branch="fix/login" />);
    expect(await screen.findByText("Not pushed.")).toBeInTheDocument();
  });

  it("pr-detail-none: Open a pull request sends the title as typed for this branch, pushing it first", async () => {
    vi.spyOn(pullsApi, "branchDetail").mockResolvedValue(none());
    const act = vi.spyOn(pullsApi, "branchAction").mockResolvedValue(done({ name: "push", ok: true, message: null, url: null }, { name: "pull_request", ok: true, message: null, url: "https://example.test/pull/7" }));
    render(<BranchNoPull projectId="p" branch="fix/login" />);
    fireEvent.change(await screen.findByRole("textbox", { name: "Title" }), { target: { value: "Go back" } });
    fireEvent.click(screen.getByRole("button", { name: "Open a pull request" }));
    await waitFor(() => expect(act).toHaveBeenCalledWith("p", { branch: "fix/login", push: true, pull_request: { title: "Go back", body: "" } }));
  });

  it("pr-detail-none: a pushed branch opens the pull request without pushing again", async () => {
    vi.spyOn(pullsApi, "branchDetail").mockResolvedValue(none({ remote_ref: "origin/fix/login" }));
    const act = vi.spyOn(pullsApi, "branchAction").mockResolvedValue(done({ name: "pull_request", ok: true, message: null, url: "https://example.test/pull/7" }));
    render(<BranchNoPull projectId="p" branch="fix/login" />);
    fireEvent.click(await screen.findByRole("button", { name: "Open a pull request" }));
    await waitFor(() => expect(act).toHaveBeenCalledWith("p", { branch: "fix/login", push: false, pull_request: { title: "Return to the page people came from", body: "" } }));
  });

  it("pr-detail-none: Push pushes the branch and reads it again", async () => {
    const read = vi.spyOn(pullsApi, "branchDetail").mockResolvedValue(none());
    const act = vi.spyOn(pullsApi, "branchAction").mockResolvedValue(done({ name: "push", ok: true, message: null, url: null }));
    render(<BranchNoPull projectId="p" branch="fix/login" />);
    read.mockResolvedValue(none({ remote_ref: "origin/fix/login" }));
    fireEvent.click(await screen.findByRole("button", { name: "Push" }));
    await waitFor(() => expect(act).toHaveBeenCalledWith("p", { branch: "fix/login", push: true }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Push" })).not.toBeInTheDocument());
    expect(screen.getByText("2 files changed, +4 −3, pushed.")).toBeInTheDocument();
  });

  it("pr-detail-none: a refused push shows why and keeps the buttons", async () => {
    vi.spyOn(pullsApi, "branchDetail").mockResolvedValue(none());
    vi.spyOn(pullsApi, "branchAction").mockResolvedValue(done({ name: "push", ok: false, message: "remote rejected", url: null }));
    render(<BranchNoPull projectId="p" branch="fix/login" />);
    fireEvent.click(await screen.findByRole("button", { name: "Push" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("remote rejected");
    expect(screen.getByRole("button", { name: "Push" })).toBeEnabled();
  });

  it("pr-detail-none: a request that fails shows its message", async () => {
    vi.spyOn(pullsApi, "branchDetail").mockResolvedValue(none());
    vi.spyOn(pullsApi, "branchAction").mockRejectedValue(new ApiFailure("internal", "boom", 500));
    render(<BranchNoPull projectId="p" branch="fix/login" />);
    fireEvent.click(await screen.findByRole("button", { name: "Open a pull request" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("boom");
  });

  it("pr-detail-none: a failed read offers a retry", async () => {
    const read = vi.spyOn(pullsApi, "branchDetail").mockRejectedValue(new ApiFailure("internal", "boom", 500));
    render(<BranchNoPull projectId="p" branch="fix/login" />);
    const retry = await screen.findByRole("button", { name: /retry/i });
    read.mockResolvedValue(none());
    fireEvent.click(retry);
    expect(await screen.findByRole("textbox", { name: "Title" })).toBeInTheDocument();
  });
});
