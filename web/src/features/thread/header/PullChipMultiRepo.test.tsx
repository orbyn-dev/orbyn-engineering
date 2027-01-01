import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createReposMock } from "../../../../mock/repos";
import { pullsApi } from "../../../api/pulls";
import type { PullRequest, PullWatch, Thread } from "../../../api/types";
import { installMockFetch, setViewportWidth } from "../../../test-support";
import { setReposApi } from "../../repos";
import { useThreadPulls } from "../../pulls";
import { PullChip } from "./PullChip";

const thread = { id: "t", project_id: "p1" } as Thread;

const pull = (number: number, over: Partial<PullRequest> = {}): PullRequest => ({
  number,
  title: `Pull ${number}`,
  url: `https://github.com/acme/orbyn/pull/${number}`,
  state: "open",
  head: `feat/${number}`,
  base: "main",
  author: "ada",
  draft: false,
  updated_at: null,
  labels: [],
  review_state: null,
  checks_state: "pass",
  checks: { total: 4, passing: 4, failing: 0, running: 0, failing_names: [] },
  ...over,
});

const repo = (repo_id: string, name: string) => ({ repo_id, name, branch: "fix/login", added: 0, deleted: 0, trusted: true });
const two = () => [repo("p1", "orbyn-engineering"), repo("r2", "orbyn-planner")];

const key = (repoId?: string) => repoId ?? "primary";

function serve(lists: Record<string, PullRequest[]>, watched: Record<string, number[]> = {}) {
  vi.spyOn(pullsApi, "linked").mockImplementation(async (_threadId, _signal, repoId) => lists[key(repoId)] ?? []);
  vi.spyOn(pullsApi, "refreshLinked").mockImplementation(async (_threadId, repoId) => lists[key(repoId)] ?? []);
  vi.spyOn(pullsApi, "watches").mockImplementation(async (_threadId, _signal, repoId) =>
    (watched[key(repoId)] ?? []).map((number): PullWatch => ({ thread_id: "t", repo_id: key(repoId), number, created_at: "" })),
  );
  vi.spyOn(pullsApi, "detail").mockResolvedValue({ mergeable: "mergeable" } as never);
}

const open = async () => {
  const user = userEvent.setup();
  render(<PullChip thread={thread} />);
  await user.click(await screen.findByRole("button", { name: /Pull requests$/ }));
  return user;
};

beforeEach(() => {
  useThreadPulls.getState().forget("t");
  useThreadPulls.setState({ byThread: {} });
  installMockFetch();
});
afterEach(() => {
  setReposApi(null);
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("pull request chip across a thread's repositories", () => {
  it("counts the sum of every repository's pull requests, one read each", async () => {
    setReposApi(createReposMock({ threads: { t: two() } }));
    serve({ primary: [pull(12)], r2: [pull(12), pull(31)] });
    render(<PullChip thread={thread} />);
    await waitFor(() => expect(screen.getByRole("button", { name: "PRs 3, Pull requests" })).toHaveTextContent("PRs 3"));
    expect(pullsApi.linked).toHaveBeenCalledWith("t");
    expect(pullsApi.linked).toHaveBeenCalledWith("t", undefined, "r2");
  });

  it("routes A,B,P linked/detail/mergeable/navigation/step-watches cleanly without colliding P onto A", async () => {
    const abpThread = { id: "t", project_id: "P" } as Thread;
    const abp = [repo("A", "Repo A"), repo("B", "Repo B"), repo("P", "Repo P")];
    setReposApi(createReposMock({ threads: { t: abp } }));
    serve({ primary: [pull(11)], B: [pull(22)], P: [pull(33)] });
    const detailSpy = vi.mocked(pullsApi.detail);
    const unlink = vi.spyOn(pullsApi, "unlink").mockResolvedValue(undefined);
    const user = userEvent.setup();
    render(<PullChip thread={abpThread} />);
    await waitFor(() => expect(screen.getByRole("button", { name: "PRs 3, Pull requests" })).toBeVisible());
    expect(pullsApi.linked).toHaveBeenCalledWith("t");
    expect(pullsApi.linked).toHaveBeenCalledWith("t", undefined, "B");
    expect(pullsApi.linked).toHaveBeenCalledWith("t", undefined, "P");
    await waitFor(() => expect(detailSpy).toHaveBeenCalledWith("P", 11, undefined, undefined, false, "A"));
    await user.click(screen.getByRole("button", { name: "PRs 3, Pull requests" }));
    const dialog = await screen.findByRole("dialog", { name: "Pull requests" });
    await waitFor(() => expect(vi.mocked(fetch).mock.calls.some(([u]) => String(u).includes("/api/threads/t/step-watches?repo_id=P"))).toBe(true));
    await user.click(within(dialog).getByRole("button", { name: "Unlink #33 (Repo P)" }));
    await waitFor(() => expect(unlink).toHaveBeenCalledWith("t", 33, "P"));
    await user.click(await within(dialog).findByRole("button", { name: "Repo A #11 Pull 11" }));
    expect(window.location.hash).toBe("#/pulls/P/11?repo=A");
  });

  it("lists both repositories in one list, each row named by its repository", async () => {
    setReposApi(createReposMock({ threads: { t: two() } }));
    serve({ primary: [pull(12)], r2: [pull(31)] });
    await open();
    const dialog = await screen.findByRole("dialog", { name: "Pull requests" });
    expect(await within(dialog).findByRole("button", { name: "orbyn-engineering #12 Pull 12" })).toBeVisible();
    expect(within(dialog).getByRole("button", { name: "orbyn-planner #31 Pull 31" })).toBeVisible();
    expect(within(dialog).getByText("2 linked pull requests")).toBeInTheDocument();
  });

  it("watches the exact repository and number, leaving the other repository's #same alone", async () => {
    setReposApi(createReposMock({ threads: { t: two() } }));
    serve({ primary: [pull(12)], r2: [pull(12)] }, { primary: [12], r2: [] });
    const watch = vi.spyOn(pullsApi, "watch").mockResolvedValue(undefined);
    const unwatch = vi.spyOn(pullsApi, "unwatch").mockResolvedValue(undefined);
    const user = await open();
    const switches = await screen.findAllByRole("switch", { name: /^Watch / });
    expect(switches).toHaveLength(2);
    expect(switches[0]).toBeChecked();
    expect(switches[1]).not.toBeChecked();
    await user.click(switches[1]!);
    await waitFor(() => expect(watch).toHaveBeenCalledWith("t", 12, "r2"));
    expect(switches[0]).toBeChecked();
    expect(switches[1]).toBeChecked();
    await user.click(switches[1]!);
    await waitFor(() => expect(unwatch).toHaveBeenCalledWith("t", 12, "r2"));
    expect(switches[0]).toBeChecked();
    expect(switches[1]).not.toBeChecked();
  });

  it("unlinks a non-primary row in its own repository", async () => {
    setReposApi(createReposMock({ threads: { t: two() } }));
    serve({ primary: [pull(12)], r2: [pull(31)] });
    const unlink = vi.spyOn(pullsApi, "unlink").mockResolvedValue(undefined);
    const user = await open();
    await user.click(await screen.findByRole("button", { name: "Unlink #31 (orbyn-planner)" }));
    await waitFor(() => expect(unlink).toHaveBeenCalledWith("t", 31, "r2"));
  });

  it("keeps the surviving row focused when the chip shrinks, then dismisses on a real resize", async () => {
    setReposApi(createReposMock({ threads: { t: two() } }));
    const lists = { primary: [pull(7)], r2: [pull(7)] };
    serve(lists);
    vi.spyOn(pullsApi, "unlink").mockImplementation(async () => { lists.primary = []; });
    render(<PullChip thread={thread} />);
    const chip = await screen.findByRole("button", { name: "PRs 2, Pull requests" });
    let notify!: () => void;
    vi.stubGlobal("ResizeObserver", class {
      callback: () => void;
      constructor(callback: () => void) { this.callback = callback; }
      observe(node: Element) { if (node === chip) notify = this.callback; }
      disconnect() {}
    });
    vi.spyOn(chip, "getBoundingClientRect").mockImplementation(() =>
      new DOMRect(500, 0, chip.textContent === "PRs 2" ? 80 : 60, 26));
    const user = userEvent.setup();
    await user.click(chip);
    const dialog = await screen.findByRole("dialog", { name: "Pull requests" });
    const survivor = await within(dialog).findByRole("button", { name: "orbyn-planner #7 Pull 7" });
    await user.click(within(dialog).getByRole("button", { name: "Unlink #7 (orbyn-engineering)" }));
    await waitFor(() => expect(chip).toHaveTextContent("#7"));
    act(notify);
    expect(survivor).toHaveFocus();
    expect(dialog.style.right).toBe(`${window.innerWidth - 560}px`);
    act(() => { window.dispatchEvent(new Event("resize")); });
    expect(chip).toHaveFocus();
    expect(screen.queryByRole("dialog", { name: "Pull requests" })).toBeNull();
  });

  it("opens the second repository's pull request with its repository named in the address", async () => {
    setReposApi(createReposMock({ threads: { t: two() } }));
    serve({ primary: [pull(7, { title: "Primary seven" })], r2: [pull(7, { title: "Second seven" })] });
    const user = await open();
    await user.click(await screen.findByRole("button", { name: "orbyn-planner #7 Second seven" }));
    expect(window.location.hash).toBe("#/pulls/p1/7?repo=r2");
  });

  it("opens the primary's pull request with no repository in the address", async () => {
    setReposApi(createReposMock({ threads: { t: two() } }));
    serve({ primary: [pull(7, { title: "Primary seven" })], r2: [pull(7, { title: "Second seven" })] });
    const user = await open();
    await user.click(await screen.findByRole("button", { name: "orbyn-engineering #7 Primary seven" }));
    expect(window.location.hash).toBe("#/pulls/p1/7");
  });

  it("keeps the other repository's rows and names the failed one, and Retry reads only it", async () => {
    setReposApi(createReposMock({ threads: { t: two() } }));
    let failing = true;
    vi.spyOn(pullsApi, "linked").mockImplementation(async (_threadId, _signal, repoId) => {
      if (repoId === "r2" && failing) throw new Error("no");
      return repoId === "r2" ? [pull(31)] : [pull(12)];
    });
    vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
    vi.spyOn(pullsApi, "detail").mockResolvedValue({ mergeable: "mergeable" } as never);
    const user = await open();
    const dialog = await screen.findByRole("dialog", { name: "Pull requests" });
    expect(await within(dialog).findByText("Couldn’t read orbyn-planner’s pull requests.")).toBeInTheDocument();
    expect(within(dialog).getByRole("button", { name: "orbyn-engineering #12 Pull 12" })).toBeVisible();
    expect(within(dialog).queryByRole("button", { name: /orbyn-planner/ })).toBeNull();
    failing = false;
    vi.mocked(pullsApi.linked).mockClear();
    await user.click(within(dialog).getByRole("button", { name: "Retry" }));
    expect(await within(dialog).findByRole("button", { name: "orbyn-planner #31 Pull 31" })).toBeVisible();
    expect(within(dialog).queryByText(/Couldn’t read/)).not.toBeInTheDocument();
    const calls = vi.mocked(pullsApi.linked).mock.calls;
    expect(calls).toHaveLength(1);
    expect(calls[0]![2]).toBe("r2");
  });

  it("adds no row for a repository with no pull request", async () => {
    setReposApi(createReposMock({ threads: { t: two() } }));
    serve({ primary: [pull(12)], r2: [] });
    await open();
    const dialog = await screen.findByRole("dialog", { name: "Pull requests" });
    await within(dialog).findByRole("button", { name: "orbyn-engineering #12 Pull 12" });
    expect(within(dialog).queryByRole("button", { name: /orbyn-planner/ })).toBeNull();
    expect(within(dialog).queryByText(/Couldn’t read/)).not.toBeInTheDocument();
  });

  it("keeps a thread in one repository exactly as it was: no repository name and no repo_id", async () => {
    setReposApi(createReposMock({ threads: { t: [repo("p1", "orbyn-engineering")] } }));
    serve({ primary: [pull(3), pull(57)] });
    vi.spyOn(pullsApi, "watch").mockResolvedValue(undefined);
    const user = await open();
    const dialog = await screen.findByRole("dialog", { name: "Pull requests" });
    expect(await within(dialog).findByRole("button", { name: "#3 Pull 3" })).toBeVisible();
    expect(within(dialog).queryByRole("button", { name: /orbyn-engineering/ })).toBeNull();
    await user.click(within(dialog).getAllByRole("switch", { name: /^Watch / })[0]!);
    await waitFor(() => expect(pullsApi.watch).toHaveBeenCalledWith("t", 3));
    await user.click(within(dialog).getByRole("button", { name: "Refresh" }));
    expect(pullsApi.refreshLinked).toHaveBeenCalledWith("t");
    for (const call of vi.mocked(pullsApi.linked).mock.calls) expect(call[2]).toBeUndefined();
    for (const call of vi.mocked(pullsApi.watches).mock.calls) expect(call[2]).toBeUndefined();
    for (const call of vi.mocked(pullsApi.refreshLinked).mock.calls) expect(call[1]).toBeUndefined();
  });

  it("still opens as a phone sheet with the combined list", async () => {
    setViewportWidth(390);
    setReposApi(createReposMock({ threads: { t: two() } }));
    serve({ primary: [pull(12)], r2: [pull(31)] });
    const user = userEvent.setup();
    render(<PullChip thread={thread} />);
    await user.click(await screen.findByRole("button", { name: /Pull requests$/ }));
    const sheet = await screen.findByRole("dialog", { name: "Pull requests" });
    expect(within(sheet).getByRole("button", { name: "Close" })).toBeVisible();
    expect(await within(sheet).findByRole("button", { name: "orbyn-planner #31 Pull 31" })).toBeVisible();
  });

  it("focuses Retry when opening a multi-repo thread whose repositories all failed with zero rows", async () => {
    setReposApi(createReposMock({ threads: { t: two() } }));
    vi.spyOn(pullsApi, "linked").mockRejectedValue(new Error("no"));
    vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
    await open();
    const dialog = await screen.findByRole("dialog", { name: "Pull requests" });
    const retry = within(dialog).getByRole("button", { name: "Retry" });
    await waitFor(() => expect(retry).toBeEnabled());
    await waitFor(() => expect(retry).toHaveFocus());
    expect(document.activeElement).not.toBe(document.body);
  });
});

describe("pull request chip error focus", () => {
  it("focuses Retry when opening into a single-repo zero-row error state, and Escape restores focus to the chip", async () => {
    setReposApi(createReposMock({ threads: { t: [repo("p1", "orbyn-engineering")] } }));
    vi.spyOn(pullsApi, "linked").mockRejectedValue(new Error("no"));
    vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
    const user = userEvent.setup();
    render(<PullChip thread={thread} />);
    const chip = await screen.findByRole("button", { name: "PRs, Pull requests" });
    await user.click(chip);
    const dialog = await screen.findByRole("dialog", { name: "Pull requests" });
    const retry = within(dialog).getByRole("button", { name: "Retry" });
    await waitFor(() => expect(retry).toBeEnabled());
    await waitFor(() => expect(retry).toHaveFocus());
    expect(document.activeElement).not.toBe(document.body);
    await user.keyboard("{Escape}");
    await waitFor(() => expect(chip).toHaveAttribute("aria-expanded", "false"));
    await waitFor(() => expect(chip).toHaveFocus());
  });

  it("restores focus to Retry when an async retry fails into zero-row error after focus drops to document.body, but never steals focus moved outside the popover", async () => {
    setReposApi(createReposMock({ threads: { t: [repo("p1", "orbyn-engineering")] } }));
    const deferred = () => {
      let reject!: (reason: Error) => void;
      const promise = new Promise<PullRequest[]>((_res, rej) => { reject = rej; });
      return { promise, reject };
    };
    const firstReopen = deferred();
    const secondRetry = deferred();
    vi.spyOn(pullsApi, "linked")
      .mockRejectedValueOnce(new Error("no"))
      .mockImplementationOnce(() => firstReopen.promise)
      .mockImplementationOnce(() => secondRetry.promise);
    vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
    const user = userEvent.setup();
    render(
      <>
        <button type="button">Outside control</button>
        <PullChip thread={thread} />
      </>,
    );
    const chip = await screen.findByRole("button", { name: "PRs, Pull requests" });
    await user.click(chip);
    const dialog = await screen.findByRole("dialog", { name: "Pull requests" });
    const retry = within(dialog).getByRole("button", { name: "Retry" });
    await waitFor(() => expect(retry).toBeDisabled());
    act(() => {
      (document.activeElement as HTMLElement | null)?.blur?.();
    });
    expect(document.activeElement).toBe(document.body);
    await act(async () => firstReopen.reject(new Error("no")));
    await waitFor(() => expect(retry).toBeEnabled());
    await waitFor(() => expect(retry).toHaveFocus());

    await user.click(retry);
    await waitFor(() => expect(retry).toBeDisabled());
    const outside = screen.getByRole("button", { name: "Outside control" });
    act(() => outside.focus());
    expect(outside).toHaveFocus();
    await act(async () => secondRetry.reject(new Error("no")));
    await waitFor(() => expect(retry).toBeEnabled());
    expect(outside).toHaveFocus();
  });

  it("still focuses the first pull request row when healthy rows exist and restores focus on Escape", async () => {
    setReposApi(createReposMock({ threads: { t: [repo("p1", "orbyn-engineering")] } }));
    serve({ primary: [pull(142), pull(3)] });
    const user = userEvent.setup();
    render(<PullChip thread={thread} />);
    const chip = await screen.findByRole("button", { name: "PRs 2, Pull requests" });
    await user.click(chip);
    const dialog = await screen.findByRole("dialog", { name: "Pull requests" });
    const firstRow = await within(dialog).findByRole("button", { name: "#3 Pull 3" });
    await waitFor(() => expect(firstRow).toHaveFocus());
    await user.keyboard("{Escape}");
    await waitFor(() => expect(chip).toHaveAttribute("aria-expanded", "false"));
    await waitFor(() => expect(chip).toHaveFocus());
  });
});
