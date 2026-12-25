import { useContext } from "react";
import { PullHost } from "./pullHost";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../../api/client";
import { pullsApi } from "../../../api/pulls";
import type { Project, PullFile, PullRequestDetail } from "../../../api/types";
import { useAsync } from "../../../lib/useAsync";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import * as codeNavigation from "../../../product/state/navigation/codeNavigation";
import { numberedPatch, PullCode } from "./PullCode";
import { useReviewRevision } from "./reviewRevision";
import { PullRepoScope } from "./pullRepo";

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

function Shared({ load, onReviewed = vi.fn(), reviewHead }: {
  load: () => Promise<PullFile[]>;
  onReviewed?: () => void;
  reviewHead?: string;
}) {
  const host = useContext(PullHost);
  const head = reviewHead ?? host?.head_sha ?? "abc";
  const read = useAsync("pull-code-test-files", load);
  return <PullCode review={{ head, reject: () => false }} projectId="p" number={7} shared={read} onReviewed={onReviewed} />;
}

const flush = () => act(async () => void (await Promise.resolve()));
const project = (over: Partial<Project> = {}): Project => ({ id: "p", name: "proj", path: "/p", trusted: true, is_git: true, created_at: "2026-01-01T00:00:00Z", managed: false, scratch: false, ...over });

beforeEach(() => {
  window.location.hash = "";
  useUi.setState({ toasts: [], panelOpen: false, panelTab: null, panelTabOrder: ["diff"] });
  useWorkspace.setState({ projects: { loading: false, data: [project()], error: null } });
  vi.spyOn(pullsApi, "revisions").mockResolvedValue([]);
  vi.spyOn(pullsApi, "files").mockResolvedValue([]);
  vi.spyOn(pullsApi, "review").mockResolvedValue(undefined);
  vi.spyOn(pullsApi, "setViewed").mockResolvedValue(undefined);
  vi.spyOn(pullsApi, "projectRepos").mockResolvedValue([]);
  vi.spyOn(pullsApi, "projectWorktrees").mockResolvedValue({ project_id: "p", git: true, worktrees: [{ id: "wt-main", name: "p", path: "/p", branch: "main", detached: false, head: "abc", is_main: true, is_subfolder: false, read_only: false, read_only_reason: null, threads: [], dirty: null }] });
});
afterEach(() => vi.restoreAllMocks());

describe("numbering a patch", () => {
  it("numbers the new file's lines and leaves the hunk headers and removed lines unnumbered", () => {
    expect(numberedPatch("@@ -1,3 +10,3 @@\n context\n-old\n+new\n tail")).toEqual([
      { text: "@@ -1,3 +10,3 @@", line: null },
      { text: " context", line: 10 },
      { text: "-old", line: null },
      { text: "+new", line: 11 },
      { text: " tail", line: 12 },
    ]);
  });

  it("starts at zero when a patch opens without a hunk header", () => {
    expect(numberedPatch("+first\n+second")).toEqual([
      { text: "+first", line: 0 },
      { text: "+second", line: 1 },
    ]);
  });
});

describe("the changed files", () => {
  it("pr-detail-files: shows each file's diff and counts, the viewed marks and the files with no diff", async () => {
    render(<Shared load={async () => files()} />);
    expect(await screen.findByText("auth/login.ts")).toBeInTheDocument();
    expect(screen.getByRole("status")).toHaveTextContent("1 of 2 files viewed");
    const table = screen.getByRole("table", { name: "Changes in auth/login.ts" });
    expect(within(table).getByText("+new")).toBeInTheDocument();
    expect(within(table).getByText("-old")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Comment on line 1 of auth/login.ts" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Comment on line 2 of auth/login.ts" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Comment on line 3 of auth/login.ts" })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /Comment on line .* auth\/logout\.ts/ })).toBeNull();
    expect(screen.getByText("No diff available")).toBeInTheDocument();
    expect(screen.getByRole("checkbox", { name: "Viewed auth/logout.ts" })).toBeChecked();
    expect(screen.getByRole("checkbox", { name: "Viewed auth/login.ts" })).not.toBeChecked();
  });

  it("marks a file viewed and reads the files back", async () => {
    const load = vi.fn(async () => files());
    const user = userEvent.setup();
    render(<Shared load={load} />);
    await screen.findByText("auth/login.ts");
    await user.click(screen.getByRole("checkbox", { name: "Viewed auth/login.ts" }));
    expect(pullsApi.setViewed).toHaveBeenCalledWith("p", 7, ["auth/login.ts"], true);
    await waitFor(() => expect(load).toHaveBeenCalledTimes(2));
  });

  it("says it could not mark the file, and reads the kept mark back", async () => {
    vi.mocked(pullsApi.setViewed).mockRejectedValue(
      new ApiFailure("viewed_unsynced", "GitHub did not save the viewed mark.", 502),
    );
    const load = vi.fn(async () => files());
    const user = userEvent.setup();
    render(<Shared load={load} />);
    await screen.findByText("auth/login.ts");
    await user.click(screen.getByRole("checkbox", { name: "Viewed auth/login.ts" }));
    await waitFor(() =>
      expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual([
        "Couldn't mark that. GitHub did not save the viewed mark.",
      ]),
    );
    await waitFor(() => expect(load).toHaveBeenCalledTimes(2));
  });

  it("pr-detail-filtered: filters the files, says what the pull request changes when none match, and clears the filter", async () => {
    const user = userEvent.setup();
    render(<Shared load={async () => files()} />);
    await screen.findByText("auth/login.ts");
    const filter = screen.getByRole("textbox", { name: "Filter files" });
    await user.type(filter, "login");
    expect(screen.getByRole("status")).toHaveTextContent("1 of 2 files");
    expect(screen.queryByText("auth/logout.ts")).toBeNull();
    await user.clear(filter);
    await user.type(filter, "migrations");
    expect(screen.getByRole("status")).toHaveTextContent("0 of 2 files");
    expect(screen.getByRole("heading", { name: "No files match “migrations”" })).toBeInTheDocument();
    expect(screen.getByText("This pull request changes auth/login.ts and auth/logout.ts.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Clear filter" }));
    expect(screen.getByRole("status")).toHaveTextContent("1 of 2 files viewed");
    expect(screen.getByText("auth/logout.ts")).toBeInTheDocument();
  });

  it("holds line comments for one review, discards one, and submits the rest with the summary", async () => {
    const onReviewed = vi.fn();
    const user = userEvent.setup();
    render(<Shared load={async () => [file()]} onReviewed={onReviewed} />);
    await screen.findByText("auth/login.ts");

    await user.click(screen.getByRole("button", { name: "Comment on line 1 of auth/login.ts" }));
    const first = screen.getByRole("textbox", { name: "Comment for line 1" });
    expect(screen.getByRole("button", { name: "Add to review" })).toBeDisabled();
    await user.type(first, "Guard this.");
    await user.click(screen.getByRole("button", { name: "Add to review" }));
    expect(screen.getByRole("heading", { name: "Review, 1 comment" })).toBeInTheDocument();
    expect(screen.getByText("Guard this.")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Comment on line 2 of auth/login.ts" }));
    await user.type(screen.getByRole("textbox", { name: "Comment for line 2" }), "And this.");
    await user.click(screen.getByRole("button", { name: "Add to review" }));
    expect(screen.getByRole("heading", { name: "Review, 2 comments" })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Discard comment on line 1" }));
    expect(screen.getByRole("heading", { name: "Review, 1 comment" })).toBeInTheDocument();
    expect(screen.queryByText("Guard this.")).toBeNull();

    await user.type(screen.getByRole("textbox", { name: "Review summary" }), "One place to fix.");
    await user.click(screen.getByRole("button", { name: "Submit comments" }));
    expect(pullsApi.review).toHaveBeenCalledWith("p", 7, "comment", "One place to fix.", [
      { path: "auth/login.ts", line: 2, body: "And this." },
    ], undefined, "abc");
    expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["Review submitted"]);
    expect(onReviewed).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("heading", { name: /Review,/ })).toBeNull();
  });

  it("cancels a line comment without adding it", async () => {
    const user = userEvent.setup();
    render(<Shared load={async () => [file()]} />);
    await screen.findByText("auth/login.ts");
    await user.click(screen.getByRole("button", { name: "Comment on line 2 of auth/login.ts" }));
    await user.type(screen.getByRole("textbox", { name: "Comment for line 2" }), "Never mind.");
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("textbox", { name: "Comment for line 2" })).toBeNull();
    expect(screen.queryByRole("heading", { name: /Review,/ })).toBeNull();
  });

  it("approves and requests changes with the held line comments", async () => {
    const user = userEvent.setup();
    render(<Shared load={async () => [file()]} />);
    await screen.findByText("auth/login.ts");
    await user.click(screen.getByRole("button", { name: "Comment on line 1 of auth/login.ts" }));
    await user.type(screen.getByRole("textbox", { name: "Comment for line 1" }), "Needs a guard.");
    await user.click(screen.getByRole("button", { name: "Add to review" }));
    await user.click(screen.getByRole("button", { name: "Approve" }));
    expect(pullsApi.review).toHaveBeenCalledWith("p", 7, "approve", "", [
      { path: "auth/login.ts", line: 1, body: "Needs a guard." },
    ], undefined, "abc");
    await waitFor(() => expect(screen.queryByRole("heading", { name: /Review,/ })).toBeNull());

    await user.click(screen.getByRole("button", { name: "Comment on line 1 of auth/login.ts" }));
    await user.type(screen.getByRole("textbox", { name: "Comment for line 1" }), "Still needs a guard.");
    await user.click(screen.getByRole("button", { name: "Add to review" }));
    await user.type(screen.getByRole("textbox", { name: "Review summary" }), "Please fix this.");
    await user.click(screen.getByRole("button", { name: "Request changes" }));
    expect(pullsApi.review).toHaveBeenLastCalledWith("p", 7, "request_changes", "Please fix this.", [
      { path: "auth/login.ts", line: 1, body: "Still needs a guard." },
    ], undefined, "abc");
  });

  it("keeps a draft through a head change and a visit to Checks without sending it to a different line", async () => {
    const user = userEvent.setup();
    function Review({ sha, checks = false }: { sha: string; checks?: boolean }) {
      const { review, changed, accept } = useReviewRevision(sha, vi.fn());
      const read = useAsync("review-" + sha, async () => [file(sha === "first" ? {} : { patch: "@@ -7 +7 @@\n-old\n+new" })]);
      return <>
        {changed ? <button onClick={accept}>Confirm review</button> : null}
        {checks ? <p>Checks</p> : <PullCode review={review} projectId="p" number={7} shared={read} onReviewed={vi.fn()} />}
      </>;
    }
    const view = render(<Review sha="first" />);
    await user.click(await screen.findByRole("button", { name: "Comment on line 1 of auth/login.ts" }));
    await user.type(screen.getByRole("textbox", { name: "Comment for line 1" }), "Keep this.");
    await user.click(screen.getByRole("button", { name: "Add to review" }));
    await user.type(screen.getByRole("textbox", { name: "Review summary" }), "Check again.");
    view.rerender(<Review sha="second" checks />);
    view.rerender(<Review sha="second" />);
    expect(await screen.findByText("Keep this.")).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Review summary" })).toHaveValue("Check again.");
    await user.click(screen.getByRole("button", { name: "Confirm review" }));
    expect(screen.getByRole("button", { name: "Submit comments" })).toBeDisabled();
    expect(pullsApi.review).not.toHaveBeenCalled();
  });

  it("says it could not submit the review, and keeps the comments", async () => {
    vi.mocked(pullsApi.review).mockRejectedValue(new ApiFailure("forbidden", "GitHub refused.", 403));
    const onReviewed = vi.fn();
    const user = userEvent.setup();
    render(<Shared load={async () => [file()]} onReviewed={onReviewed} />);
    await screen.findByText("auth/login.ts");
    await user.click(screen.getByRole("button", { name: "Comment on line 1 of auth/login.ts" }));
    await user.type(screen.getByRole("textbox", { name: "Comment for line 1" }), "Keep me.");
    await user.click(screen.getByRole("button", { name: "Add to review" }));
    await user.click(screen.getByRole("button", { name: "Request changes" }));
    expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual([
      "Couldn't submit the review. GitHub refused.",
    ]);
    expect(screen.getByRole("heading", { name: "Review, 1 comment" })).toBeInTheDocument();
    expect(onReviewed).not.toHaveBeenCalled();
  });
});

describe("the commits of a pull request", () => {
  const commits = [
    { sha: "abc1234def", message: "Guard the redirect", author: "sam", committed_at: null },
    { sha: "fed5678abc", message: "Add the test", author: "sam", committed_at: null },
  ];

  it("offers each commit, shows its files read-only and counts them", async () => {
    vi.mocked(pullsApi.revisions).mockResolvedValue(commits);
    const commitFiles = vi.spyOn(pullsApi, "commitFiles").mockResolvedValue([file({ viewed: false })]);
    const user = userEvent.setup();
    render(<Shared load={async () => files()} />);
    const select = await screen.findByRole("button", { name: "Revision" });
    await user.click(select);
    expect(screen.getAllByRole("option").map((option) => option.textContent)).toEqual([
      "All changes", "1. Guard the redirect (abc1234)", "2. Add the test (fed5678)",
    ]);
    await user.click(screen.getByRole("option", { name: "1. Guard the redirect (abc1234)" }));
    expect(commitFiles).toHaveBeenCalledWith("p", "abc1234def", expect.anything());
    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("1 file in this commit"));
    expect(screen.queryByRole("checkbox", { name: /Viewed/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /Comment on line/ })).toBeNull();
  });

  it("draws no revision select when there is only one commit", async () => {
    vi.mocked(pullsApi.revisions).mockResolvedValue([commits[0]!]);
    render(<Shared load={async () => files()} />);
    await screen.findByText("auth/login.ts");
    expect(screen.queryByRole("button", { name: "Revision" })).toBeNull();
  });
});

describe("reading the files", () => {
  it("shows a loading row while the files are read, then the files", async () => {
    let finish: (value: PullFile[]) => void = () => undefined;
    vi.mocked(pullsApi.files).mockReturnValue(new Promise((resolve) => { finish = resolve; }));
    render(<PullCode projectId="p" number={7} onReviewed={vi.fn()} />);
    expect(screen.getByRole("status")).toHaveTextContent("Loading files");
    await act(async () => finish([file()]));
    expect(await screen.findByText("auth/login.ts")).toBeInTheDocument();
    expect(pullsApi.files).toHaveBeenCalledWith("p", 7, expect.anything());
  });

  it("says the files could not load, and Retry asks again", async () => {
    const read = vi
      .mocked(pullsApi.files)
      .mockRejectedValueOnce(new ApiFailure("bad_gateway", "GitHub did not send the file list.", 502))
      .mockResolvedValue([file()]);
    const user = userEvent.setup();
    render(
      <PullRepoScope repoId="r2">
        <PullCode projectId="p" number={7} onReviewed={vi.fn()} />
      </PullRepoScope>,
    );
    expect(await screen.findByText("Couldn't load the files")).toBeInTheDocument();
    expect(screen.getByText("GitHub did not send the file list.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("auth/login.ts")).toBeInTheDocument();
    expect(read).toHaveBeenCalledTimes(2);
    expect(read).toHaveBeenNthCalledWith(1, "p", 7, expect.anything(), "r2", undefined);
    expect(read).toHaveBeenLastCalledWith("p", 7, expect.anything(), "r2", true);
  });

  it("treats a whitespace filter as no filter at all", async () => {
    render(<Shared load={async () => [file()]} />);
    await screen.findByText("auth/login.ts");
    fireEvent.change(screen.getByRole("textbox", { name: "Filter files" }), { target: { value: "   " } });
    expect(screen.getByRole("status")).toHaveTextContent("0 of 1 files viewed");
    expect(screen.getByText("auth/login.ts")).toBeInTheDocument();
    await flush();
  });

  it("scopes file reads and viewed marks to the repository in PullRepoScope", async () => {
    const read = vi
      .mocked(pullsApi.files)
      .mockResolvedValueOnce([file({ viewed: false })])
      .mockResolvedValueOnce([file({ viewed: true })]);
    const user = userEvent.setup();
    render(
      <PullRepoScope repoId="r2">
        <PullCode projectId="p" number={7} head="first" onReviewed={vi.fn()} />
      </PullRepoScope>,
    );
    await screen.findByText("auth/login.ts");
    expect(read).toHaveBeenNthCalledWith(1, "p", 7, expect.anything(), "r2", true);
    await user.click(screen.getByRole("checkbox", { name: "Viewed auth/login.ts" }));
    expect(pullsApi.setViewed).toHaveBeenCalledWith("p", 7, ["auth/login.ts"], true, "r2");
    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent("1 of 1 files viewed"));
    expect(read).toHaveBeenNthCalledWith(2, "p", 7, expect.anything(), "r2", undefined);
  });
});

describe("opening a file from the pull request", () => {
  it("opens the file in Code from the pulls page with worktreePath and line without toggling diff details", async () => {
    const open = vi.spyOn(codeNavigation, "openCodeLocation").mockResolvedValue(undefined);
    const user = userEvent.setup();
    render(<Shared load={async () => [file()]} />);
    await screen.findByText("auth/login.ts");
    const disclosure = screen.getByText("auth/login.ts").closest(".native-disclosure")!;
    expect(disclosure).toHaveAttribute("data-open", "true");
    await user.click(screen.getByRole("button", { name: "Open in Code: auth/login.ts" }));
    expect(pullsApi.projectWorktrees).toHaveBeenCalledWith("p", undefined);
    await waitFor(() => {
      expect(open).toHaveBeenCalledWith({ project_id: "p", worktreeId: "wt-main", worktreePath: "/p", path: "auth/login.ts", line: null, column: null, switch_to_ide: true });
    });
    await user.click(screen.getByRole("button", { name: "Open auth/login.ts at line 2 in Code" }));
    await waitFor(() => {
      expect(open).toHaveBeenLastCalledWith({ project_id: "p", worktreeId: "wt-main", worktreePath: "/p", path: "auth/login.ts", line: 2, column: null, switch_to_ide: true });
    });
    await user.click(screen.getByRole("radio", { name: "Split" }));
    await user.click(screen.getByRole("button", { name: "Open auth/login.ts at line 3 in Code" }));
    await waitFor(() => {
      expect(open).toHaveBeenLastCalledWith({ project_id: "p", worktreeId: "wt-main", worktreePath: "/p", path: "auth/login.ts", line: 3, column: null, switch_to_ide: true });
    });
    expect(disclosure).toHaveAttribute("data-open", "true");
  });

  it("opens the file in Code when viewed inside a thread, preserving worktreePath and repo_id", async () => {
    window.location.hash = "#/threads/t1";
    const open = vi.spyOn(codeNavigation, "openCodeLocation").mockResolvedValue(undefined);
    const user = userEvent.setup();
    const { rerender } = render(<Shared load={async () => [file()]} />);
    await screen.findByText("auth/login.ts");
    await user.click(screen.getByRole("button", { name: "Open in Code: auth/login.ts" }));
    await waitFor(() => expect(open).toHaveBeenCalledWith({ project_id: "p", worktreeId: "wt-main", worktreePath: "/p", path: "auth/login.ts", line: null, column: null, switch_to_ide: true }));

    rerender(<PullRepoScope repoId="r2"><Shared load={async () => [file()]} /></PullRepoScope>);
    await user.click(await screen.findByRole("button", { name: "Open in Code: auth/login.ts" }));
    await waitFor(() => expect(open).toHaveBeenLastCalledWith({ project_id: "p", worktreeId: "wt-main", worktreePath: "/p", path: "auth/login.ts", repoId: "r2", line: null, column: null, switch_to_ide: true }));
  });

  it("passes repo_id to worktrees and Code for a multi-repo pull request page", async () => {
    const open = vi.spyOn(codeNavigation, "openCodeLocation").mockResolvedValue(undefined);
    const user = userEvent.setup();
    render(<PullRepoScope repoId="r2"><Shared load={async () => [file()]} /></PullRepoScope>);
    await screen.findByText("auth/login.ts");
    await user.click(screen.getByRole("button", { name: "Open in Code: auth/login.ts" }));
    expect(pullsApi.projectWorktrees).toHaveBeenCalledWith("p", "r2");
    await waitFor(() => expect(open).toHaveBeenCalledWith({ project_id: "p", worktreeId: "wt-main", worktreePath: "/p", path: "auth/login.ts", repoId: "r2", line: null, column: null, switch_to_ide: true }));
  });

  it("reports a failure when worktrees cannot be read", async () => {
    vi.mocked(pullsApi.projectWorktrees).mockRejectedValueOnce(new ApiFailure("not_found", "Untrusted folder.", 403));
    const user = userEvent.setup();
    render(<Shared load={async () => [file()]} />);
    await screen.findByText("auth/login.ts");
    await user.click(screen.getByRole("button", { name: "Open in Code: auth/login.ts" }));
    await waitFor(() =>
      expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["Couldn't open the file. Untrusted folder."]),
    );
  });

  it("disables Open in Code with a tooltip when the file is deleted or the repository is untrusted", async () => {
    const { rerender } = render(<Shared load={async () => [file({ status: "removed" })]} />);
    const removedButton = await screen.findByRole("button", { name: "Open in Code: auth/login.ts" });
    expect(removedButton).toBeDisabled();
    expect(removedButton).toHaveAttribute("title", "File was deleted");

    useWorkspace.setState({ projects: { loading: false, data: [project({ trusted: false })], error: null } });
    rerender(<Shared load={async () => [file()]} />);
    const untrustedButton = await screen.findByRole("button", { name: "Open in Code: auth/login.ts" });
    expect(untrustedButton).toBeDisabled();
    expect(untrustedButton).toHaveAttribute("title", "Repository is untrusted");
  });
});

describe("the unified and split diff layout switch", () => {
  it("pr-detail-files: switches between Unified and Split while preserving hunk headers, line numbers, Viewed and line comments", async () => {
    const onReviewed = vi.fn();
    const user = userEvent.setup();
    render(
      <Shared
        load={async () => [
          file({
            patch: "@@ -10,4 +10,5 @@\n const a = 1\n-const b = 2\n+const b = 3\n+const c = 4\n return a",
          }),
        ]}
        onReviewed={onReviewed}
      />,
    );
    await screen.findByText("auth/login.ts");

    const layoutGroup = screen.getByRole("radiogroup", { name: "Diff layout" });
    const unified = within(layoutGroup).getByRole("radio", { name: "Unified" });
    const split = within(layoutGroup).getByRole("radio", { name: "Split" });
    expect(unified).toHaveAttribute("aria-checked", "true");
    expect(split).toHaveAttribute("aria-checked", "false");
    expect(document.querySelector(".pull-patch-split")).toBeNull();

    await user.click(split);
    expect(split).toHaveAttribute("aria-checked", "true");
    expect(unified).toHaveAttribute("aria-checked", "false");

    const splitTable = screen.getByRole("table", { name: "Changes in auth/login.ts" });
    expect(splitTable).toHaveClass("pull-patch-split");
    expect(splitTable.querySelector(".pull-split-hunk")).toHaveTextContent("@@ -10,4 +10,5 @@");
    const splitRows = splitTable.querySelectorAll(".pull-split-row");
    expect(splitRows).toHaveLength(4);
    expect(splitRows[1]).toHaveTextContent("-const b = 2");
    expect(splitRows[1]).toHaveTextContent("+const b = 3");
    // The second added line pairs with an empty left placeholder cell.
    expect(splitRows[2]?.querySelector('[data-empty="true"]')).not.toBeNull();
    expect(splitRows[2]).toHaveTextContent("+const c = 4");
    expect(screen.getByRole("checkbox", { name: "Viewed auth/login.ts" })).toBeInTheDocument();

    // Inline line comments work on new-file lines in split mode.
    await user.click(screen.getByRole("button", { name: "Comment on line 12 of auth/login.ts" }));
    await user.type(screen.getByRole("textbox", { name: "Comment for line 12" }), "Explain c.");
    await user.click(screen.getByRole("button", { name: "Add to review" }));
    expect(within(splitTable).getByText("Explain c.")).toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: "Submit comments" }));
    expect(pullsApi.review).toHaveBeenCalledWith("p", 7, "comment", "", [
      { path: "auth/login.ts", line: 12, body: "Explain c." },
    ], undefined, "abc");
    expect(onReviewed).toHaveBeenCalledTimes(1);

    await user.click(unified);
    expect(unified).toHaveAttribute("aria-checked", "true");
    expect(document.querySelector(".pull-patch-split")).toBeNull();
    expect(within(screen.getByRole("table", { name: "Changes in auth/login.ts" })).getByText("+const c = 4")).toBeInTheDocument();
  });
});

describe("eng2-pr-detail", () => {
  it("continues in filtered order, expands the destination and never marks a file on focus", async () => {
    const user = userEvent.setup();
    const list = [...files(), ...Array.from({ length: 5 }, (_, index) => file({ path: `other/${index}.ts` }))];
    render(<Shared load={async () => list} />);
    await user.type(await screen.findByLabelText("Filter files"), "other");
    await user.click(screen.getByRole("button", { name: "Continue review" }));
    const trigger = screen.getByText("other/0.ts").closest(".native-disclosure-trigger");
    expect(trigger).toHaveFocus();
    expect(trigger?.closest(".native-disclosure")).toHaveAttribute("data-open", "true");
    expect(pullsApi.setViewed).not.toHaveBeenCalled();
    await user.clear(screen.getByLabelText("Filter files"));
    await user.type(screen.getByLabelText("Filter files"), "logout");
    expect(screen.getByText(/filter “logout” hides/)).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Show remaining files" }));
    expect(screen.getByLabelText("Filter files")).toHaveValue("");
    expect(screen.getByRole("button", { name: "Continue review" })).toBeVisible();
  });

  it("never reports completion from a partial file list and reads the marks again on retry", async () => {
    vi.mocked(pullsApi.files).mockResolvedValueOnce([file({ viewed: true })]).mockResolvedValue(files().map((one) => ({ ...one, viewed: true })));
    render(<PullCode projectId="p" number={7} expected={2} onReviewed={vi.fn()} />);
    expect(await screen.findByRole("alert")).toHaveTextContent("File list incomplete");
    expect(screen.queryByText("All files viewed")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("All files viewed")).toBeVisible();
    expect(pullsApi.files).toHaveBeenLastCalledWith("p", 7, expect.anything(), undefined, true);
    expect(pullsApi.review).not.toHaveBeenCalled();
  });

  it("drops old progress while fetching a new head", async () => {
    vi.mocked(pullsApi.files).mockResolvedValueOnce([file({ viewed: true })]).mockResolvedValue([file()]);
    const page = (head: string) => <PullCode projectId="p" number={7} head={head} expected={1} onReviewed={vi.fn()} />;
    const { rerender } = render(page("first"));
    expect(await screen.findByText("All files viewed")).toBeVisible();
    rerender(page("second"));
    expect(pullsApi.files).toHaveBeenLastCalledWith("p", 7, expect.anything(), undefined, true);
    expect(screen.queryByText("All files viewed")).toBeNull();
    expect(await screen.findByRole("button", { name: "Start review" })).toBeVisible();
  });
});

const inlineReview = (head: string, reviewHead?: string) => (
  <PullHost.Provider value={{ forge: "azure", capabilities: ["review"], head_sha: head,
    pull: { number: 7, url: "https://dev.azure.com/acme/tools/_git/app/pullrequest/7" } } as PullRequestDetail}>
    <Shared load={async () => files()} reviewHead={reviewHead} />
  </PullHost.Provider>
);

async function draftComment() {
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Comment on line 1 of auth/login.ts" }));
  await user.type(screen.getByRole("textbox", { name: "Comment for line 1" }), "Needs a guard.");
  await user.click(screen.getByRole("button", { name: "Add to review" }));
}

it("blocks all inline review actions when the reviewed revision differs from the displayed host commit", async () => {
  render(inlineReview("displayed", "earlier"));
  await draftComment();
  for (const name of ["Submit comments", "Approve", "Request changes"]) {
    const action = screen.getByRole("button", { name });
    expect(action).toBeDisabled();
    fireEvent.click(action);
  }
  expect(pullsApi.review).not.toHaveBeenCalled();
});

it("does not submit inline drafts against a newer commit after refresh", async () => {
  const view = render(inlineReview("old"));
  await draftComment();
  view.rerender(inlineReview("new"));
  expect(screen.getByText(/Review the latest changes/)).toBeVisible();
  expect(screen.queryByRole("button", { name: "Submit comments" })).toBeNull();
  expect(pullsApi.review).not.toHaveBeenCalled();
});

it("pins the displayed commit and blocks replay after a partially delivered review", async () => {
  vi.mocked(pullsApi.review).mockRejectedValue(new ApiFailure("review_incomplete", "Check the discussion.", 409));
  render(inlineReview("original"));
  await draftComment();
  fireEvent.click(screen.getByRole("button", { name: "Submit comments" }));
  expect(await screen.findByText(/Some comments may already be on the host/)).toBeVisible();
  expect(pullsApi.review).toHaveBeenCalledWith("p", 7, "comment", "", [expect.objectContaining({ line: 1 })], undefined, "original");
  expect(screen.getByRole("link", { name: "Open in Azure DevOps" })).toHaveAttribute("href", "https://dev.azure.com/acme/tools/_git/app/pullrequest/7");
  expect(screen.queryByRole("button", { name: "Submit comments" })).toBeNull();
  expect(screen.getByText(/Needs a guard/)).toBeVisible();
});

function gitLabCode(capabilities = ["review"], forge = "gitlab", reviewHead = "seen") {
  const host = {
    ...(forge ? { forge } : {}), capabilities, head_sha: "seen",
    pull: { number: 7, url: "https://code.example.org/team/repo/-/merge_requests/7" },
  } as PullRequestDetail;
  return <PullHost.Provider value={host}>
    <Shared load={async () => files()} reviewHead={reviewHead} />
  </PullHost.Provider>;
}

it("pins a GitLab inline approval to the matching head and omits Request changes", async () => {
  render(gitLabCode());
  await draftComment();
  expect(screen.queryByRole("button", { name: "Request changes" })).toBeNull();
  await userEvent.setup().click(screen.getByRole("button", { name: "Approve" }));
  expect(pullsApi.review).toHaveBeenCalledTimes(1);
  expect(pullsApi.review).toHaveBeenCalledWith("p", 7, "approve", "", [
    { path: "auth/login.ts", line: 1, body: "Needs a guard." },
  ], undefined, "seen");
  expect(screen.queryByRole("region", { name: "Review" })).toBeNull();
});

it("blocks GitLab inline approval and comments against a different displayed head", async () => {
  render(gitLabCode(["review"], "gitlab", "older"));
  await draftComment();
  for (const name of ["Approve", "Submit comments"]) {
    const action = screen.getByRole("button", { name });
    expect(action).toBeDisabled();
    fireEvent.click(action);
  }
  expect(pullsApi.review).not.toHaveBeenCalled();
});

it("keeps GitLab files readable without allowing inline reviews when only comments are allowed", async () => {
  render(gitLabCode(["comment"]));
  expect(await screen.findByRole("table", { name: "Changes in auth/login.ts" })).toBeVisible();
  expect(screen.queryByRole("button", { name: /Comment on line/ })).toBeNull();
  expect(pullsApi.review).not.toHaveBeenCalled();
});

it.each(["gitlab", ""])("locks a partial GitLab inline review against replay with forge '%s'", async (forge) => {
  vi.mocked(pullsApi.review).mockRejectedValueOnce(new ApiFailure("review_incomplete", "Check the discussion.", 409));
  const view = render(gitLabCode(["review"], forge));
  const user = userEvent.setup();
  await draftComment();
  expect(screen.queryByRole("button", { name: "Request changes" })).toBeNull();
  await user.type(screen.getByRole("textbox", { name: "Review summary" }), "One change.");
  await user.click(screen.getByRole("button", { name: "Submit comments" }));
  expect(await screen.findByText(/Some comments may already be on the host/)).toBeVisible();
  view.rerender(gitLabCode(["review"], forge));
  expect(screen.getByText(/Needs a guard/)).toBeVisible();
  expect(screen.getByText("One change.")).toBeVisible();
  expect(screen.queryByRole("button", { name: /^(Submit comments|Approve|Request changes)$/ })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Discard local review" }));
  expect(screen.queryByRole("region", { name: "Review" })).toBeNull();
  expect(pullsApi.review).toHaveBeenCalledTimes(1);
  expect(pullsApi.review).toHaveBeenCalledWith("p", 7, "comment", "One change.", [
    { path: "auth/login.ts", line: 1, body: "Needs a guard." },
  ], undefined, "seen");
});

describe.each(["azure", "forgejo"] as const)("%s file marks", (forge) => {
  const page = (head: string, onStale = vi.fn()) => (
    <PullHost.Provider value={{ forge, capabilities: ["review"], head_sha: head } as PullRequestDetail}>
      <PullCode projectId="p" number={7} onReviewed={vi.fn()} onStale={onStale} />
    </PullHost.Provider>
  );

  it("uses the displayed commit and opaque viewer scope and clears progress on a push", async () => {
    vi.mocked(pullsApi.files)
      .mockResolvedValueOnce([file({ viewed_scope: "opaque" })])
      .mockResolvedValueOnce([file({ viewed_scope: "opaque", viewed: true })])
      .mockResolvedValue([file({ viewed_scope: "new" })]);
    const view = render(page("first"));
    fireEvent.click(await screen.findByRole("checkbox", { name: "Viewed auth/login.ts" }));
    expect(pullsApi.files).toHaveBeenCalledWith("p", 7, expect.anything(), undefined, true, "first");
    expect(pullsApi.setViewed).toHaveBeenCalledWith("p", 7, ["auth/login.ts"], true, undefined,
      { expected_head: "first", viewed_scope: "opaque" });
    expect(await screen.findByText("All files viewed")).toBeVisible();
    expect(pullsApi.files).toHaveBeenLastCalledWith("p", 7, expect.anything(), undefined, false, "first");
    view.rerender(page("second"));
    expect(screen.queryByText("All files viewed")).toBeNull();
    expect(await screen.findByRole("checkbox", { name: "Viewed auth/login.ts" })).not.toBeChecked();
    expect(pullsApi.files).toHaveBeenLastCalledWith("p", 7, expect.anything(), undefined, true, "second");
  });

  it("keeps inline review available without offering unverified progress", async () => {
    vi.mocked(pullsApi.files).mockResolvedValue([file()]);
    render(page("first"));
    expect(await screen.findByRole("button", { name: "Comment on line 1 of auth/login.ts" })).toBeEnabled();
    expect(screen.queryByRole("checkbox")).toBeNull();
    expect(screen.queryByRole("progressbar")).toBeNull();
    expect(screen.queryByText("Start review")).toBeNull();
  });

  it("refreshes detail and reads marks again without replaying a stale write", async () => {
    vi.mocked(pullsApi.files).mockResolvedValueOnce([file({ viewed_scope: "old" })]).mockResolvedValue([file()]);
    vi.mocked(pullsApi.setViewed).mockRejectedValueOnce(new ApiFailure("pull_head_changed", "Refresh.", 409));
    const onStale = vi.fn();
    render(page("first", onStale));
    fireEvent.click(await screen.findByRole("checkbox", { name: "Viewed auth/login.ts" }));
    await waitFor(() => expect(onStale).toHaveBeenCalledOnce());
    expect(pullsApi.files).toHaveBeenCalledTimes(2);
    expect(pullsApi.setViewed).toHaveBeenCalledOnce();
    expect(screen.queryByRole("checkbox")).toBeNull();
  });
});
