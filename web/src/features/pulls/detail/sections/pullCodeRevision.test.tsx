import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../../api/client";
import { pullsApi } from "../../../../api/pulls";
import type { Project, PullFile } from "../../../../api/types";
import { useAsync } from "../../../../lib/useAsync";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { PullCode } from "../PullCode";

const file = (over: Partial<PullFile> = {}): PullFile => ({
  path: "auth/login.ts",
  previous_path: null,
  status: "modified",
  additions: 2,
  deletions: 1,
  patch: "@@ -1,3 +1,3 @@\n const next = query.next\n-old\n+new\n return next",
  viewed: false,
  viewed_synced: false,
  ...over,
});

const files = () => [
  file(),
  file({
    path: "auth/logout.ts",
    additions: 0,
    deletions: 1,
    patch: null,
    viewed: true,
    viewed_synced: true,
  }),
];

function Shared({ load }: { load: () => Promise<PullFile[]> }) {
  const read = useAsync("pull-code-revision-test-files", load);
  return <PullCode review={{ head: "abc", reject: () => false }} projectId="p" number={7} shared={read} onReviewed={vi.fn()} />;
}

const project = (over: Partial<Project> = {}): Project => ({
  id: "p",
  name: "proj",
  path: "/p",
  trusted: true,
  is_git: true,
  created_at: "2026-01-01T00:00:00Z",
  managed: false,
  scratch: false,
  ...over,
});

const commits = [
  { sha: "abc1234def", message: "Guard the redirect", author: "sam", committed_at: null },
  { sha: "fed5678abc", message: "Add the test", author: "sam", committed_at: null },
];

beforeEach(() => {
  window.location.hash = "";
  useUi.setState({ toasts: [], panelOpen: false, panelTab: null, panelTabOrder: ["diff"] });
  useWorkspace.setState({ projects: { loading: false, data: [project()], error: null } });
  vi.spyOn(pullsApi, "revisions").mockResolvedValue(commits);
  vi.spyOn(pullsApi, "files").mockResolvedValue([]);
  vi.spyOn(pullsApi, "projectRepos").mockResolvedValue([]);
});

afterEach(() => vi.restoreAllMocks());

describe("UX-611: PullCode Revision focus during loading and recovery", () => {
  it("keeps Revision mounted and focused through loading and settle across commits and All changes", async () => {
    const pending: Array<(rows: PullFile[]) => void> = [];
    vi.spyOn(pullsApi, "commitFiles").mockImplementation(
      () => new Promise<PullFile[]>((resolve) => { pending.push(resolve); }),
    );
    const allFilesPending: Array<(rows: PullFile[]) => void> = [];
    vi.mocked(pullsApi.files).mockImplementation(
      () => new Promise<PullFile[]>((resolve) => { allFilesPending.push(resolve); }),
    );
    const user = userEvent.setup();
    render(<PullCode projectId="p" number={7} onReviewed={vi.fn()} />);
    await act(async () => allFilesPending.shift()?.(files()));
    await screen.findByText("auth/login.ts");

    const select = await screen.findByRole("button", { name: "Revision" });
    select.focus();
    expect(select).toHaveFocus();

    // Select commit 1 via keyboard.
    await user.keyboard("{Enter}{ArrowDown}{Enter}");
    expect(screen.getByRole("status")).toHaveTextContent("Loading files");
    expect(screen.getByRole("button", { name: "Revision" })).toBe(select);
    expect(select).toHaveFocus();

    await act(async () => pending.shift()?.([file({ path: "commit-one.ts", viewed: false })]));
    expect(await screen.findByText("commit-one.ts")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Revision" })).toBe(select);
    expect(select).toHaveFocus();

    // Select commit 2 via keyboard.
    await user.keyboard("{Enter}{ArrowDown}{Enter}");
    expect(screen.getByRole("status")).toHaveTextContent("Loading files");
    expect(screen.getByRole("button", { name: "Revision" })).toBe(select);
    expect(select).toHaveFocus();

    await act(async () => pending.shift()?.([file({ path: "commit-two.ts", viewed: false })]));
    expect(await screen.findByText("commit-two.ts")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Revision" })).toBe(select);
    expect(select).toHaveFocus();

    // Switch back to All changes via keyboard (even when All changes reloads).
    await user.keyboard("{Enter}{Home}{Enter}");
    expect(screen.getByRole("status")).toHaveTextContent("Loading files");
    expect(screen.getByRole("button", { name: "Revision" })).toBe(select);
    expect(select).toHaveFocus();

    await act(async () => allFilesPending.shift()?.(files()));
    expect(await screen.findByText("auth/login.ts")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Revision" })).toBe(select);
    expect(select).toHaveFocus();
  });

  it("shows error recovery with Retry and All changes while keeping Revision reachable", async () => {
    vi.spyOn(pullsApi, "commitFiles")
      .mockRejectedValueOnce(new ApiFailure("http_error", "Commit files unavailable.", 502))
      .mockResolvedValueOnce([file({ path: "commit-one.ts", viewed: false })])
      .mockRejectedValueOnce(new ApiFailure("http_error", "Second commit unavailable.", 502));
    const user = userEvent.setup();
    render(<Shared load={async () => files()} />);
    await screen.findByText("auth/login.ts");

    const select = await screen.findByRole("button", { name: "Revision" });
    select.focus();
    await user.keyboard("{Enter}{ArrowDown}{Enter}");

    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't load the files");
    expect(screen.getByText("Commit files unavailable.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Revision" })).toBe(select);
    expect(select).toHaveFocus();

    // Retry is reachable via Tab, Shift+Tab returns to Revision, and Retry recovers.
    await user.tab();
    const retry = screen.getByRole("button", { name: "Retry" });
    expect(retry).toHaveFocus();
    await user.tab({ shift: true });
    expect(select).toHaveFocus();
    await user.tab();
    expect(retry).toHaveFocus();
    await user.click(retry);

    expect(await screen.findByText("commit-one.ts")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Revision" })).toBe(select);

    // On a second commit failure, Revision stays reachable to switch back to All changes.
    select.focus();
    await user.keyboard("{Enter}{ArrowDown}{Enter}");
    expect(await screen.findByText("Second commit unavailable.")).toBeInTheDocument();
    expect(select).toHaveFocus();
    await user.keyboard("{Enter}{Home}{Enter}");
    expect(await screen.findByText("auth/login.ts")).toBeInTheDocument();
    expect(select).toHaveFocus();
  });

  it("preserves a deliberate focus move made while commit files are loading", async () => {
    let finishCommit: (rows: PullFile[]) => void = () => undefined;
    vi.spyOn(pullsApi, "commitFiles").mockImplementation(
      () => new Promise<PullFile[]>((resolve) => { finishCommit = resolve; }),
    );
    const user = userEvent.setup();
    render(
      <>
        <Shared load={async () => files()} />
        <button type="button">Outside control</button>
      </>,
    );
    await screen.findByText("auth/login.ts");

    const select = await screen.findByRole("button", { name: "Revision" });
    select.focus();
    await user.keyboard("{Enter}{ArrowDown}{Enter}");
    expect(screen.getByRole("status")).toHaveTextContent("Loading files");
    expect(select).toHaveFocus();

    await user.tab();
    const outside = screen.getByRole("button", { name: "Outside control" });
    expect(outside).toHaveFocus();

    await act(async () => finishCommit([file({ path: "commit-one.ts", viewed: false })]));
    expect(await screen.findByText("commit-one.ts")).toBeInTheDocument();
    expect(outside).toHaveFocus();
  });
});
