import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useConnection } from "../../../product/state/connection";
import { useUi } from "../../../product/state/ui";
import { useWrites } from "../writes/store";
import { runPage, taskDetail } from "./fixture";
import { RunPage } from "./RunPage";
import { staleOf } from "./stale";

/** Frame `runpage-stale`: the run published a41c9e2 and the pull request is now at e7d03bb. */
const PROOF = `a41c9e2${"0".repeat(33)}`;
const NOW = `e7d03bb${"1".repeat(33)}`;

const answer = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });
const publishedPull = { number: 142, branch: "crew/task-redirect", commit: "a41c9e2", url: "https://forge.example/acme/app/pull/142", head: PROOF };

const serve = (pull: unknown = publishedPull) =>
  vi.stubGlobal(
    "fetch",
    vi.fn((_url: string, init?: RequestInit) =>
      Promise.resolve(
        init?.method === "POST"
          ? answer({ ran: 2, total: 2, passed: 2, refused: 0, skipped: 0, gate: "pass" })
          : answer(runPage({ pull: pull as never })),
      ),
    ),
  );

const open = async (currentHead: string | null) => {
  const view = render(<RunPage detail={taskDetail()} pull={142} currentHead={currentHead} />);
  await waitFor(() => expect(view.container.querySelector(".rp-head")).not.toBeNull());
  return view;
};

beforeEach(() => {
  useUi.setState({ toasts: [] });
  useConnection.setState({ remote: false });
  useWrites.setState({ ops: {} });
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("runpage-stale", () => {
  it("runpage-stale: names both short heads in the banner when the pull request moved on", async () => {
    serve();
    await open(NOW);
    expect(
      screen.getByText(
        "This pull request has new commits since this run. The proof covers a41c9e2; the pull request is now at e7d03bb. The checks below are from the earlier commit.",
      ),
    ).toBeVisible();
  });

  it("runpage-stale: offers Run the checks again, which asks first and then re-runs this task's checks", async () => {
    serve();
    const user = userEvent.setup();
    await open(NOW);
    const button = screen.getByRole("button", { name: "Run the checks again" });
    expect(button).toBeEnabled();
    await user.click(button);
    expect(await screen.findByRole("heading", { name: "Re-run this task’s checks?" })).toBeVisible();
    const posts = () => vi.mocked(fetch).mock.calls.filter(([, init]) => init?.method === "POST");
    expect(posts()).toHaveLength(0);
    await user.click(screen.getByRole("button", { name: "Re-run checks" }));
    await screen.findByText(/^Checks: 2 of 2 ran/);
    expect(posts()).toHaveLength(1);
    expect(String(posts()[0]![0])).toBe("/api/crew/tasks/task-redirect/rerun-checks");
  });

  it("runpage-stale: the checks' summary reads Passed on the proof's head instead of a count", async () => {
    serve();
    await open(NOW);
    expect(screen.getByText("Passed on a41c9e2")).toBeVisible();
    expect(screen.queryByText("3 of 3 passed")).toBeNull();
  });

  it("runpage-stale: every check carries its own Stale label", async () => {
    serve();
    const { container } = await open(NOW);
    const items = container.querySelectorAll(".rp-sec ul > li");
    const checks = [...items].filter((item) => item.querySelector("code")?.textContent?.startsWith("pnpm"));
    expect(checks).toHaveLength(2);
    for (const item of checks) expect(within(item as HTMLElement).getByText("Stale")).toBeVisible();
  });

  it("runpage-stale: shows the pull request's address and published head from the run read", async () => {
    serve();
    await open(NOW);
    expect(screen.getByText("https://forge.example/acme/app/pull/142")).toBeVisible();
    expect(screen.getByText(PROOF)).toBeVisible();
    expect(screen.queryByText(/Pull request URL and head \(the stale proof\)/)).toBeNull();
  });

  it("runpage-stale: shows nothing stale when the heads match, full or short", async () => {
    serve();
    const { unmount } = await open(PROOF);
    expect(screen.queryByText(/new commits since this run/)).toBeNull();
    expect(screen.queryByRole("button", { name: "Run the checks again" })).toBeNull();
    expect(screen.queryByText("Stale")).toBeNull();
    expect(screen.getByText("3 of 3 passed")).toBeVisible();
    unmount();
    await open("a41c9e2");
    expect(screen.queryByText(/new commits since this run/)).toBeNull();
  });

  it("runpage-stale: shows nothing stale when the pull request's current head is unknown", async () => {
    serve();
    const { unmount } = await open(null);
    expect(screen.queryByText(/new commits since this run/)).toBeNull();
    expect(screen.queryByText("Stale")).toBeNull();
    expect(screen.getByText("3 of 3 passed")).toBeVisible();
    unmount();
    await open("not a hash");
    expect(screen.queryByText(/new commits since this run/)).toBeNull();
  });

  it("runpage-stale: keeps the Planned line and invents nothing when the publish recorded neither the address nor the head", async () => {
    serve({ number: 142, branch: "crew/task-redirect", commit: "a41c9e2" });
    await open(NOW);
    expect(screen.queryByText(/new commits since this run/)).toBeNull();
    expect(screen.getByText(/Pull request URL and head \(the stale proof\)/)).toBeVisible();
  });

  it("runpage-stale: a failed run says Did not pass on the head, and Run the checks again is off when the task did not pass", async () => {
    serve();
    const failed = taskDetail({ row: { ...taskDetail().row, state: "failed", cells: [{ stage: "checks", state: "failed", passed: 2, of: 3 }] } });
    const view = render(<RunPage detail={failed} pull={142} currentHead={NOW} />);
    await waitFor(() => expect(view.container.querySelector(".rp-head")).not.toBeNull());
    expect(screen.getByText("Did not pass on a41c9e2")).toBeVisible();
    expect(screen.getByRole("button", { name: "Run the checks again" })).toBeDisabled();
  });

  it("runpage-stale: compares a short head with a full one by prefix and rejects anything that is not a hash", () => {
    const pull = { number: 1, branch: null, commit: null, url: null, head: "a41c9e2" };
    expect(staleOf(pull, NOW)).toEqual({ proof: "a41c9e2", now: "e7d03bb" });
    expect(staleOf(pull, PROOF)).toBeNull();
    expect(staleOf({ ...pull, head: null }, NOW)).toBeNull();
    expect(staleOf({ ...pull, head: "zzzzzzz" }, NOW)).toBeNull();
    expect(staleOf(null, NOW)).toBeNull();
    expect(staleOf(pull, undefined)).toBeNull();
  });
});
