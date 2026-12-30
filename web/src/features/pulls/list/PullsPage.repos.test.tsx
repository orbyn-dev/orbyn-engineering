import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, cleanup, fireEvent, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { pullsApi } from "../../../api/pulls";
import type { PullList, PullRequest } from "../../../api/types";
import type { RepoRow } from "../../../generated/RepoRow";
import { QueueScope } from "../../../lib/useQueueReturn";
import { forgetKept } from "../../../lib/keptData";
import { useWorkspace } from "../../../product/state/workspace";
import { DetailsBanner, OfflineBanner, PullsBanner, RepoReadFailedBanner } from "./PullStates";
import { PullsPage } from "./PullsPage";
import { useProjectRepoPulls } from "./useProjectRepoPulls";

const pr = (number: number, over: Partial<PullRequest> = {}): PullRequest => ({
  number,
  title: `PR ${number}`,
  url: `https://github.com/o/r/pull/${number}`,
  state: "open",
  head: `feat/${number}`,
  base: "main",
  author: "sam",
  draft: false,
  updated_at: "2026-11-07T14:00:00Z",
  labels: [],
  review_state: null,
  checks_state: "pass",
  checks: { total: 2, passing: 2, failing: 0, running: 0, failing_names: [] },
  ...over,
});

const repo = (id: string, name: string, primary = false): RepoRow => ({
  id,
  name,
  path: `/workspace/${name}`,
  primary,
  trusted: true,
  is_git: true,
  has_remote: true,
  branch: "main",
  branches: ["main"],
  clone: null,
});

const REPOS: RepoRow[] = [
  repo("eng", "orbyn-engineering", true),
  repo("r-planner", "orbyn-planner"),
  repo("r-docs", "orbyn-docs"),
];

function setProjects() {
  useWorkspace.setState({
    projects: {
      data: [
        { id: "eng", name: "orbyn-engineering", path: "/workspace/orbyn-engineering", is_git: true, trusted: true, archived: false } as never,
        { id: "solo", name: "solo-project", path: "/workspace/solo", is_git: true, trusted: true, archived: false } as never,
      ],
      error: null,
      loading: false,
    },
  });
}

const deferred = <T,>() => {
  let resolve!: (v: T) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
};

beforeEach(() => {
  forgetKept();
  window.history.replaceState(null, "", "#/pulls");
  setProjects();
  vi.spyOn(pullsApi, "forges").mockResolvedValue([
    { id: "github", name: "GitHub", program: "gh", installed: true, version: null, signed_in: true, enabled: true, accounts: ["me"], viewer: "me", problem: null },
  ]);
  vi.spyOn(pullsApi, "details").mockResolvedValue({ details: [], paused: [] });
  vi.spyOn(pullsApi, "list").mockResolvedValue({ pulls: [], failed: [] } as PullList);
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useWorkspace.setState({ projects: { data: null, error: null, loading: false } });
});

async function chooseMultiRepoProject(repos: RepoRow[] = REPOS) {
  vi.spyOn(pullsApi, "projectRepos").mockImplementation(async (projectId) => (projectId === "eng" ? repos : [repo(projectId, "solo-project", true)]));
  render(<PullsPage initialView="table" />);
  await act(async () => void Promise.resolve());
  fireEvent.click(screen.getByRole("button", { name: "All projects" }));
  fireEvent.click(await screen.findByRole("menuitemradio", { name: /^orbyn-engineering/ }));
}

describe("per-repository pull requests (#2735)", () => {
  it("waits for the saved repository before returning focus to a PR with the same number in two repositories", async () => {
    const repos = deferred<RepoRow[]>();
    const planner = deferred<PullRequest[]>();
    const primaryPull = pr(3, { title: "Primary change" });
    const plannerPull = pr(3, { title: "Planner change" });
    vi.mocked(pullsApi.list).mockResolvedValue({ pulls: [{ project_id: "eng", pull: primaryPull }], failed: [] });
    vi.spyOn(pullsApi, "projectRepos").mockResolvedValueOnce(REPOS).mockReturnValue(repos.promise);
    const reads = vi.spyOn(pullsApi, "projectPulls").mockImplementation(async (_project, _q, _sig, id) =>
      !id ? [primaryPull] : id === "r-planner" ? [plannerPull] : [],
    );
    const view = render(<QueueScope><PullsPage initialView="table" /></QueueScope>);
    fireEvent.click(await screen.findByRole("button", { name: "All projects" }));
    fireEvent.click(await screen.findByRole("menuitemradio", { name: /^orbyn-engineering/ }));
    fireEvent.click(await screen.findByRole("button", { name: "All repositories" }));
    fireEvent.click(await screen.findByRole("menuitemradio", { name: /^orbyn-planner/ }));
    const target = (await screen.findByText("Planner change")).closest("button")!;
    expect(target).toHaveAttribute("data-queue-key", "eng@r-planner:3");
    fireEvent.click(target);
    view.rerender(<QueueScope>{null}</QueueScope>);

    // Recreate the address-keyed screen with a cold repository read. The general list wins the race.
    forgetKept();
    window.history.replaceState(null, "", "#/pulls");
    reads.mockImplementation(async (_project, _q, _sig, id) => id === "r-planner" ? planner.promise : []);
    view.rerender(<QueueScope><PullsPage initialView="table" /></QueueScope>);
    const wrong = (await screen.findByText("Primary change")).closest("button")!;
    await act(async () => new Promise<void>((resolve) => requestAnimationFrame(() => resolve())));
    expect(wrong).not.toHaveFocus();
    await act(async () => repos.resolve(REPOS));
    expect(screen.getByRole("button", { name: "orbyn-planner" })).toBeInTheDocument();
    await act(async () => planner.resolve([plannerPull]));
    await waitFor(() => expect(screen.getByText("Planner change").closest("button")).toHaveFocus());
  });

  it("pulls-repo-menu & pulls-repo-one: shows Repository button only for multi-repo projects, lists counts, and scopes rows/sublines", async () => {
    vi.spyOn(pullsApi, "projectPulls").mockImplementation(async (_project, _q, _sig, repoId) => {
      if (!repoId) return [pr(142, { title: "Return to the page people came from", head: "fix/login", author: "riley" }), pr(139, { title: "Project icon picker", author: "mika" })];
      if (repoId === "r-planner") return [pr(3, { title: "Calendar feed token", head: "feat/calendar", author: "sam" })];
      return [pr(57, { title: "Footer links", head: "fix/footer", author: "mika", draft: true })];
    });

    await chooseMultiRepoProject();
    // Repository button sits beside Project button and starts at All repositories with total count 4.
    const repoBtn = await screen.findByRole("button", { name: "All repositories" });
    expect(await screen.findByText("Return to the page people came from")).toBeInTheDocument();
    expect(screen.getByText("Calendar feed token")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Open · 4" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Drafts · 1" })).toBeInTheDocument();
    // Rows spanning repositories include the repository name in the second line.
    const plannerMeta = screen.getByText("Calendar feed token").closest("li")!.querySelector(".pull-row-meta")!.textContent;
    expect(plannerMeta).toBe("#3 · feat/calendar · orbyn-planner · sam");

    fireEvent.click(repoBtn);
    const menu = screen.getByRole("menu", { name: "Repository" });
    expect(within(menu).getByRole("menuitemradio", { name: /^All repositories/ })).toHaveTextContent("4");
    expect(within(menu).getByRole("menuitemradio", { name: /^orbyn-engineering/ })).toHaveTextContent("2");
    expect(within(menu).getByRole("menuitemradio", { name: /^orbyn-planner/ })).toHaveTextContent("1");
    expect(within(menu).getByRole("menuitemradio", { name: /^orbyn-docs/ })).toHaveTextContent("1");

    // Choosing one repository shows only its PRs, updates Open/Drafts counts, and drops the repo name from row sublines.
    fireEvent.click(within(menu).getByRole("menuitemradio", { name: /^orbyn-planner/ }));
    expect(screen.getByRole("button", { name: "orbyn-planner" })).toBeInTheDocument();
    expect(screen.getByText("Calendar feed token")).toBeInTheDocument();
    expect(screen.queryByText("Return to the page people came from")).toBeNull();
    expect(screen.getByRole("button", { name: "Open · 1" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Drafts · 0" })).toBeInTheDocument();
    const scopedMeta = screen.getByText("Calendar feed token").closest("li")!.querySelector(".pull-row-meta")!.textContent;
    expect(scopedMeta).toBe("#3 · feat/calendar · sam");

    // Switching to a single-repo project hides the Repository button.
    fireEvent.click(screen.getByRole("button", { name: "orbyn-engineering" }));
    fireEvent.click(await screen.findByRole("menuitemradio", { name: /^solo-project/ }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "orbyn-planner" })).toBeNull());
    expect(screen.queryByRole("button", { name: "All repositories" })).toBeNull();
  });

  it("pulls-repo-many: adds search above a scrollable list from 7 repositories on, keeps All repositories first, and mutes 0 counts", async () => {
    const nine = Array.from({ length: 9 }, (_, at) => repo(at === 0 ? "eng" : `r-${at}`, at === 0 ? "orbyn-engineering" : `orbyn-repo-${at}`, at === 0));
    vi.spyOn(pullsApi, "projectPulls").mockImplementation(async (_project, _q, _sig, repoId) => (!repoId ? [pr(1), pr(2)] : []));

    await chooseMultiRepoProject(nine);
    fireEvent.click(await screen.findByRole("button", { name: "All repositories" }));
    const menu = screen.getByRole("menu", { name: "Repository" });
    const search = within(menu).getByRole("textbox", { name: "Search repositories" });
    expect(menu.querySelector(".pulls-repo-scroll")).not.toBeNull();
    // 0 count renders with data-zero muted flag.
    const emptyItem = within(menu).getByRole("menuitemradio", { name: /^orbyn-repo-8/ });
    await waitFor(() => expect(emptyItem.querySelector(".pulls-k[data-zero]")).toHaveTextContent("0"));

    fireEvent.change(search, { target: { value: "repo-8" } });
    // All repositories stays pinned first even while filtering.
    expect(within(menu).getByRole("menuitemradio", { name: /^All repositories/ })).toBeInTheDocument();
    expect(within(menu).getByRole("menuitemradio", { name: /^orbyn-repo-8/ })).toBeInTheDocument();
    expect(within(menu).queryByRole("menuitemradio", { name: /^orbyn-repo-1/ })).toBeNull();
  });

  it("pulls-repo-loading: renders arrived repositories immediately beside skeletons for still-pending repositories", async () => {
    const p1 = deferred<PullRequest[]>();
    const p2 = deferred<PullRequest[]>();
    const p3 = deferred<PullRequest[]>();
    vi.spyOn(pullsApi, "projectPulls").mockImplementation((_project, _q, _sig, repoId) =>
      !repoId ? p1.promise : repoId === "r-planner" ? p2.promise : p3.promise,
    );

    await chooseMultiRepoProject();
    expect(await screen.findByRole("button", { name: "All repositories" })).toBeInTheDocument();

    await act(async () => {
      p1.resolve([pr(142, { title: "Arrived first" }), pr(143, { title: "Arrived second" })]);
    });
    expect(screen.getByText("Arrived first")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Open · 2" })).toBeInTheDocument();
    // Remaining repositories are still reading: skeleton rows appear beneath the arrived rows.
    expect(document.querySelectorAll(".pull-skel > li")).toHaveLength(6);

    await act(async () => {
      p2.resolve([pr(3, { title: "Arrived third" })]);
      p3.resolve([]);
    });
    expect(screen.getByText("Arrived third")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Open · 3" })).toBeInTheDocument();
    expect(document.querySelectorAll(".pull-skel > li")).toHaveLength(0);
  });

  it("pulls-repo-empty: renders the repository-named empty state and Git menu hint", async () => {
    vi.spyOn(pullsApi, "projectPulls").mockImplementation(async (_project, _q, _sig, repoId) =>
      !repoId ? [pr(142, { title: "Primary only" })] : [],
    );

    await chooseMultiRepoProject();
    fireEvent.click(await screen.findByRole("button", { name: "All repositories" }));
    fireEvent.click(screen.getByRole("menuitemradio", { name: /^orbyn-docs/ }));

    expect(await screen.findByText("No open pull requests in orbyn-docs.")).toBeInTheDocument();
    expect(screen.getByText(/Pull requests from this repository show up here/)).toBeInTheDocument();
    expect(screen.getByText(/Open one from the Git menu of orbyn-docs in a thread that includes it\./)).toBeInTheDocument();
  });

  it("pulls-repo-read-failed: isolates partial failure with banner, per-repo Retry, and Could not read in menu", async () => {
    let docsFail = true;
    vi.spyOn(pullsApi, "projectPulls").mockImplementation(async (_project, _q, _sig, repoId) => {
      if (!repoId) return [pr(142, { title: "Eng one" }), pr(139, { title: "Eng two" })];
      if (repoId === "r-planner") return [pr(3, { title: "Planner one" })];
      if (docsFail) throw new Error("502 Bad Gateway");
      return [pr(57, { title: "Docs recovered" })];
    });

    await chooseMultiRepoProject();
    expect(await screen.findByText("Eng one")).toBeInTheDocument();
    expect(screen.getByText("Planner one")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Open · 3" })).toBeInTheDocument();
    expect(screen.getByText("Couldn’t load orbyn-docs.")).toBeInTheDocument();
    expect(screen.getByText("The list and Open count exclude it.")).toBeInTheDocument();

    fireEvent.click(screen.getByRole("button", { name: "All repositories" }));
    expect(screen.getByRole("menuitemradio", { name: /^orbyn-docs/ })).toHaveTextContent("Could not read");
    fireEvent.keyDown(document, { key: "Escape" });

    docsFail = false;
    fireEvent.click(screen.getByRole("button", { name: "Retry orbyn-docs" }));
    expect(await screen.findByText("Docs recovered")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Open · 4" })).toBeInTheDocument();
  });

  it("never closes a hidden secondary PR after switching projects to another #7", async () => {
    vi.mocked(pullsApi.list).mockResolvedValue({ pulls: [{ project_id: "solo", pull: pr(7, { title: "Solo change" }) }], failed: [] });
    vi.spyOn(pullsApi, "projectPulls").mockImplementation(async (_project, _q, _sig, id) =>
      id === "r-planner" ? [pr(7, { title: "Planner change" })] : [],
    );
    const action = vi.spyOn(pullsApi, "action").mockResolvedValue(undefined);
    const closeMany = vi.spyOn(pullsApi, "closeMany").mockResolvedValue([{ number: 7, ok: true, message: null }]);
    await chooseMultiRepoProject();
    fireEvent.click(await screen.findByRole("checkbox", { name: "Select #7" }));
    fireEvent.click(await screen.findByRole("button", { name: "orbyn-engineering", expanded: false }));
    fireEvent.click(await screen.findByRole("menuitemradio", { name: /^solo-project/ }));
    await screen.findByText("Solo change");
    fireEvent.click(screen.getByRole("checkbox", { name: "Select #7" }));
    fireEvent.click(screen.getByRole("button", { name: "Close selected" }));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Close selected" })).toBeNull());
    expect(closeMany).toHaveBeenCalledWith("solo", [7]);
    expect(action).not.toHaveBeenCalled();
  });

  it("retains only visible picks and does not restore a filtered-out same-number row", async () => {
    vi.spyOn(pullsApi, "projectPulls").mockImplementation(async (_project, _q, _sig, id) =>
      !id ? [pr(7, { title: "Primary draft", draft: true })] : id === "r-planner" ? [pr(7, { title: "Planner ready" })] : [],
    );
    await chooseMultiRepoProject();
    const pick = (title: string) => within(screen.getByText(title).closest("li")!).getByRole("checkbox");
    await screen.findByText("Planner ready");
    fireEvent.click(pick("Primary draft"));
    fireEvent.click(pick("Planner ready"));
    expect(screen.getByText("2 selected")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Drafts · 1" }));
    expect(screen.queryByText("Planner ready")).toBeNull();
    expect(screen.getByText("1 selected")).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: "Open · 2" }));
    expect(pick("Primary draft")).toBeChecked();
    expect(pick("Planner ready")).not.toBeChecked();
  });

  it("waits for every close and retries only the failed repository even with matching numbers", async () => {
    vi.spyOn(pullsApi, "projectPulls").mockImplementation(async (_project, _q, _sig, id) =>
      !id ? [pr(7, { title: "Primary change" })] : id === "r-planner" ? [pr(7, { title: "Planner change" })] : [],
    );
    const pending = deferred<void>();
    const action = vi.spyOn(pullsApi, "action").mockReturnValue(pending.promise);
    const closeMany = vi.spyOn(pullsApi, "closeMany")
      .mockRejectedValueOnce(new Error("Offline"))
      .mockResolvedValueOnce([{ number: 7, ok: true, message: null }]);
    await chooseMultiRepoProject();
    await screen.findByText("Planner change");
    const pick = (title: string) => within(screen.getByText(title).closest("li")!).getByRole("checkbox");
    const close = () => screen.getByRole("button", { name: "Close selected" });
    fireEvent.click(pick("Primary change"));
    fireEvent.click(pick("Planner change"));
    await act(async () => { fireEvent.click(close()); });
    expect(close()).toBeDisabled();
    expect(action).toHaveBeenCalledWith("eng", 7, "close", "r-planner");
    await act(async () => pending.resolve());
    expect(pick("Primary change")).toBeChecked();
    expect(pick("Planner change")).not.toBeChecked();
    await act(async () => { fireEvent.click(close()); });
    expect(closeMany).toHaveBeenCalledTimes(2);
    expect(closeMany).toHaveBeenLastCalledWith("eng", [7]);
    expect(action).toHaveBeenCalledTimes(1);
    expect(screen.queryByRole("button", { name: "Close selected" })).toBeNull();
  });

  it("keeps same-numbered PRs in two repositories separate in details lookup and row actions", async () => {
    vi.spyOn(pullsApi, "projectPulls").mockImplementation(async (_project, _q, _sig, repoId) => {
      if (!repoId) return [pr(7, { title: "Primary #7" })];
      if (repoId === "r-planner") return [pr(7, { title: "Planner #7" })];
      return [];
    });
    vi.spyOn(pullsApi, "details").mockImplementation(async ({ pulls }) => ({
      details: pulls.map((one) => ({
        project_id: one.project_id,
        ...(one.repo_id ? { repo_id: one.repo_id } : {}),
        number: one.number,
        mergeable: one.repo_id === "r-planner" ? "conflicting" : "mergeable",
      })),
      paused: [],
    }));
    const action = vi.spyOn(pullsApi, "action").mockResolvedValue(undefined);

    await chooseMultiRepoProject();
    expect(await screen.findByText("Primary #7")).toBeInTheDocument();
    expect(screen.getByText("Planner #7")).toBeInTheDocument();
    // One row is conflicting (Planner #7), while Primary #7 uses its own non-conflicting details.
    await waitFor(() => expect(screen.getByText("Conflicts")).toBeInTheDocument());
    expect(screen.getAllByText("Conflicts")).toHaveLength(1);

    const plannerLi = screen.getByText("Planner #7").closest("li")!;
    fireEvent.click(within(plannerLi).getByRole("button", { name: "Close #7" }));
    fireEvent.click(screen.getByRole("button", { name: "Close pull request" }));
    await waitFor(() => expect(action).toHaveBeenCalledWith("eng", 7, "close", "r-planner"));
  });

  it("resets loadedAt across project changes when the new project fails to load", async () => {
    vi.spyOn(pullsApi, "projectPulls").mockImplementation(async (projectId) => {
      if (projectId === "p-ok") return [pr(1)];
      throw new Error("boom");
    });
    const repos: RepoRow[] = [
      { id: "r1", name: "primary", primary: true } as RepoRow,
      { id: "r2", name: "secondary", primary: false } as RepoRow,
    ];
    const states = ["open"] as const;
    const hook = renderHook(
      ({ projectId }: { projectId: string }) =>
        useProjectRepoPulls({ projectId, repos, selectedRepoId: null, states, query: "" }),
      { initialProps: { projectId: "p-ok" } },
    );
    await waitFor(() => expect(hook.result.current.loadedAt).not.toBeNull());

    hook.rerender({ projectId: "p-fail" });
    await waitFor(() => expect(hook.result.current.allFailed).toBe(true));
    expect(hook.result.current.loadedAt).toBeNull();
  });

  it("UX-593: scopes banner flex sizing to .pulls-banner-body so failed-repo dot stays fixed 7px without stretching across 320px/UI-20", () => {
    const pullsCss = readFileSync(join(__dirname, "../pulls.css"), "utf8");
    const toolbarCss = readFileSync(join(__dirname, "../pullsToolbar.css"), "utf8");

    expect(pullsCss).not.toMatch(/\.pulls-banner\s*>\s*span:not\(\.pulls-banner-end\)/);

    const bannerBodyRule = pullsCss.match(/\.pulls-banner\s*>\s*\.pulls-banner-body\s*\{[^}]*\}/)?.[0] ?? "";
    expect(bannerBodyRule).toMatch(/flex:\s*1 1 160px;/);
    expect(bannerBodyRule).toMatch(/min-width:\s*0;/);
    expect(bannerBodyRule).toMatch(/overflow-wrap:\s*anywhere;/);

    const iconRule = pullsCss.match(/\.pulls-banner\s*>\s*:is\(\.pulls-repo-dot-err,\s*\[aria-hidden\]\)\s*\{[^}]*\}/)?.[0] ?? "";
    expect(iconRule).toMatch(/flex:\s*none;/);

    const dotRule = toolbarCss.match(/\.pulls-repo-dot-err\s*\{[^}]*\}/)?.[0] ?? "";
    expect(dotRule).toMatch(/width:\s*7px;/);
    expect(dotRule).toMatch(/height:\s*7px;/);
    expect(dotRule).toMatch(/border-radius:\s*50%;/);
    expect(dotRule).toMatch(/display:\s*inline-block;/);
    expect(dotRule).toMatch(/flex:\s*none;/);
    expect(dotRule).toMatch(/background:\s*var\(--color-red,\s*var\(--color-danger\)\);/);

    const endBtnRule = pullsCss.match(/\.pulls-banner-end\s+\.btn\s*\{[^}]*\}/)?.[0] ?? "";
    expect(endBtnRule).toMatch(/max-width:\s*100%;/);
    expect(endBtnRule).toMatch(/white-space:\s*normal;/);
    expect(endBtnRule).toMatch(/overflow-wrap:\s*anywhere;/);
  });

  it("UX-593: renders failed-repo dot outside .pulls-banner-body and keeps long-name Retry control reachable alongside other banners", () => {
    const longRepo = "extremely-long-documentation-repository-name-for-narrow-viewports";
    const onRetryRepo = vi.fn();
    const onRetryOffline = vi.fn();
    const onRetryDetails = vi.fn();
    const onRemoveDetails = vi.fn();

    render(
      <>
        <RepoReadFailedBanner repoName={longRepo} onRetry={onRetryRepo} />
        <OfflineBanner ago="2m ago" onRetry={onRetryOffline} />
        <DetailsBanner onRetry={onRetryDetails} onRemove={onRemoveDetails} />
        <PullsBanner icon={<span className="pulls-dot" aria-hidden />} actions={null}>
          Custom dot banner message
        </PullsBanner>
      </>,
    );

    const banners = Array.from(document.querySelectorAll(".pulls-banner"));
    expect(banners).toHaveLength(4);

    const failedBanner = banners[0]!;
    expect(failedBanner).toHaveAttribute("data-tone", "err");
    const dot = failedBanner.querySelector(":scope > .pulls-repo-dot-err");
    expect(dot).not.toBeNull();
    expect(dot).toHaveAttribute("aria-hidden", "true");
    expect(dot).not.toHaveClass("pulls-banner-body");

    const body = failedBanner.querySelector(":scope > .pulls-banner-body");
    expect(body).not.toBeNull();
    expect(body).toHaveTextContent(`Couldn’t load ${longRepo}. The list and Open count exclude it.`);

    const end = failedBanner.querySelector(":scope > .pulls-banner-end");
    expect(end).not.toBeNull();
    const retryBtn = within(end as HTMLElement).getByRole("button", { name: `Retry ${longRepo}` });
    fireEvent.click(retryBtn);
    expect(onRetryRepo).toHaveBeenCalledTimes(1);

    for (const banner of banners.slice(1)) {
      expect(banner.querySelector(":scope > .pulls-banner-body")).not.toBeNull();
      expect(banner.querySelector(":scope > .pulls-banner-end")).not.toBeNull();
    }
    const customDot = banners[3]!.querySelector(":scope > .pulls-dot");
    expect(customDot).toHaveAttribute("aria-hidden", "true");
    expect(customDot).not.toHaveClass("pulls-banner-body");
  });
});
