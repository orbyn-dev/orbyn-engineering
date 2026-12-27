import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { FlowRunProof } from "../../../generated/FlowRunProof";
import type { FlowRunPull } from "../../../generated/FlowRunPull";
import { useConnection } from "../../../product/state/connection";
import { useUi } from "../../../product/state/ui";
import { useWrites } from "../writes/store";
import { runPage, taskDetail } from "./fixture";
import { RunPage } from "./RunPage";
import { provedOf, staleOf } from "./stale";

/** Frame `runpage-stale`: the run published a41c9e2 and the pull request is now at e7d03bb. */
const PROOF = `a41c9e2${"0".repeat(33)}`;
const NOW = `e7d03bb${"1".repeat(33)}`;

const answer = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status });
const publishedPull: FlowRunPull = {
  number: 142,
  branch: "crew/task-redirect",
  commit: "a41c9e2",
  url: "https://forge.example/acme/app/pull/142",
  head: PROOF,
};

/** A proof as the run read carries it once a person ran the checks on `head`: two checks, the second failing when `passed` is false. */
const proofOn = (head: string, passed = true): FlowRunProof => ({
  head,
  outcome: passed ? "passed" : "failed",
  at: "2026-11-07T15:10:00Z",
  checks: [
    { label: "pnpm lint", outcome: "pass", exit_code: 0, duration_ms: 3000, proves: "The changed files follow the style rules.", commit: head.slice(0, 7) },
    { label: "pnpm test auth", outcome: passed ? "pass" : "fail", exit_code: passed ? 0 : 1, duration_ms: 20000, proves: "next=//evil.com is rejected.", commit: head.slice(0, 7) },
  ],
});
const done = (gate: "pass" | "fail" | "none" = "pass", head = NOW) => ({
  task: "task-redirect",
  pull: 142,
  head,
  total: 2,
  ran: gate === "none" ? 0 : 2,
  passed: gate === "pass" ? 2 : gate === "fail" ? 1 : 0,
  refused: 0,
  skipped: 0,
  gate,
});

/**
 * The service as the page meets it: the run read answers `pull` until a person's proof is stored, and from then on carries it. The
 * proof route answers what `prove` says (held, for a test that looks at the busy state) and stores `stored` when it answers.
 */
function serve(
  options: {
    pull?: FlowRunPull;
    stored?: FlowRunProof;
    prove?: () => Response | Promise<Response>;
  } = {},
) {
  const base: FlowRunPull = options.pull ?? publishedPull;
  let proof: FlowRunProof | null = null;
  const fetchStub = vi.fn(async (url: string, init?: RequestInit) => {
    if (init?.method === "POST") {
      if (String(url).endsWith("/prove-head")) {
        const response = options.prove ? await options.prove() : answer(done());
        if (response.ok && options.stored) proof = options.stored;
        return response;
      }
      return answer({ ran: 2, total: 2, passed: 2, refused: 0, skipped: 0, gate: "pass" });
    }
    return answer(runPage({ pull: proof ? { ...base, proof } : base }));
  });
  vi.stubGlobal("fetch", fetchStub);
  return fetchStub;
}
const posts = () => vi.mocked(fetch).mock.calls.filter(([, init]) => init?.method === "POST");

const open = async (currentHead: string | null) => {
  const view = render(
    <RunPage detail={taskDetail()} pull={142} currentHead={currentHead} />,
  );
  await waitFor(() =>
    expect(view.container.querySelector(".rp-head")).not.toBeNull(),
  );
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

  it.each(["task", "head", "access", "eligibility", "offline"] as const)("drops an open proof confirmation when %s changes", async (change) => {
    serve();
    const user = userEvent.setup();
    const view = await open(NOW);
    await user.click(screen.getByRole("button", { name: "Run the checks again" }));
    const confirm = { name: "Run the checks" };
    expect(await screen.findByRole("button", confirm)).toBeVisible();
    const detail = taskDetail();
    if (change === "task") detail.row.id = "another-task";
    if (change === "eligibility") detail.row.state = "running";
    try {
      if (change === "access" || change === "offline") {
        act(() => useConnection.setState({ remote: change === "access", offline: change === "offline" }));
      } else {
        view.rerender(<RunPage detail={detail} pull={142} currentHead={change === "head" ? NOW.slice(0, -1) + "2" : NOW} />);
      }
      expect(screen.queryByRole("button", confirm)).toBeNull();
    } finally {
      act(() => useConnection.setState({ remote: false, offline: false }));
    }
    view.rerender(<RunPage detail={taskDetail()} pull={142} currentHead={NOW} />);
    expect(screen.queryByRole("button", confirm)).toBeNull();
    expect(posts()).toHaveLength(0);
  });

  it("runpage-stale: offers Run the checks again, which asks first and then runs the checks on the pull request's current head", async () => {
    serve();
    const user = userEvent.setup();
    await open(NOW);
    await user.click(screen.getByRole("button", { name: "Run the checks again" }));
    expect(
      await screen.findByRole("heading", { name: "Run the checks on the pull request’s latest commit?" }),
    ).toBeVisible();
    expect(posts()).toHaveLength(0);
    await user.click(screen.getByRole("button", { name: "Run the checks" }));
    await screen.findByText(/^Passed on e7d03bb · 2 of 2 ran/);
    expect(posts()).toHaveLength(1);
    expect(String(posts()[0]![0])).toBe("/api/crew/tasks/task-redirect/prove-head");
    expect(posts()[0]![1]?.body).toBeUndefined();
    expect(posts().some(([url]) => String(url).endsWith("/rerun-checks"))).toBe(false);
  });

  it("runpage-stale: while the checks run the status says so and nothing else can be started", async () => {
    let release: (response: Response) => void = () => {};
    serve({ prove: () => new Promise<Response>((resolve) => (release = resolve)) });
    const user = userEvent.setup();
    await open(NOW);
    await user.click(screen.getByRole("button", { name: "Run the checks again" }));
    await user.click(await screen.findByRole("button", { name: "Run the checks" }));
    expect(
      await screen.findByText(/^Running the checks on the pull request’s latest commit\. This can take up to 30 minutes\./),
    ).toBeVisible();
    expect(screen.getByRole("button", { name: "Run the checks again" })).toBeDisabled();
    await user.click(screen.getByRole("button", { name: "Run the checks again" }));
    expect(posts()).toHaveLength(1);
    release(answer(done()));
    await screen.findByText(/^Passed on e7d03bb/);
  });

  it("runpage-stale: a passing proof clears the banner, and the checks read Passed on the new head without a Stale label", async () => {
    serve({ stored: proofOn(NOW) });
    const user = userEvent.setup();
    const { container } = await open(NOW);
    expect(screen.getByText(/new commits since this run/)).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Run the checks again" }));
    await user.click(await screen.findByRole("button", { name: "Run the checks" }));
    await waitFor(() => expect(screen.queryByText(/new commits since this run/)).toBeNull());
    expect(screen.queryByRole("button", { name: "Run the checks again" })).toBeNull();
    expect(screen.queryByText("Stale")).toBeNull();
    expect(screen.getByText("The checks passed on e7d03bb, the pull request’s latest commit.")).toBeVisible();
    expect(screen.getByText("Passed on e7d03bb", { selector: ".rp-sec p" })).toBeVisible();
    // The checks listed are the proof's, run on the new head.
    const items = [...container.querySelectorAll(".rp-sec ul > li")].filter((item) =>
      item.querySelector("code")?.textContent?.startsWith("pnpm"),
    );
    expect(items).toHaveLength(2);
    for (const item of items) expect(item.textContent).toContain("commit e7d03bb");
  });

  it("runpage-stale: a proof that does not pass says so on the new head and keeps the button", async () => {
    serve({ stored: proofOn(NOW, false), prove: () => answer(done("fail")) });
    const user = userEvent.setup();
    await open(NOW);
    await user.click(screen.getByRole("button", { name: "Run the checks again" }));
    await user.click(await screen.findByRole("button", { name: "Run the checks" }));
    expect(await screen.findByText(/^Did not pass on e7d03bb · 2 of 2 ran · 1 passed/)).toBeVisible();
    expect(
      await screen.findByText("The checks did not pass on e7d03bb, the pull request’s latest commit."),
    ).toBeVisible();
    expect(screen.queryByText(/new commits since this run/)).toBeNull();
    expect(screen.getByRole("button", { name: "Run the checks again" })).toBeEnabled();
    expect(screen.getByText("Did not pass on e7d03bb", { selector: ".rp-sec p" })).toBeVisible();
  });

  it("runpage-stale: a run that decided nothing says no check could be run on the head and the banner stays", async () => {
    serve({ prove: () => answer(done("none")) });
    const user = userEvent.setup();
    await open(NOW);
    await user.click(screen.getByRole("button", { name: "Run the checks again" }));
    await user.click(await screen.findByRole("button", { name: "Run the checks" }));
    expect(await screen.findByText(/^No check could be run on e7d03bb/)).toBeVisible();
    expect(screen.getByText(/new commits since this run/)).toBeVisible();
  });

  it("runpage-stale: a refusal shows the service's own words and leaves the banner", async () => {
    serve({
      prove: () =>
        answer({ code: "task_busy", message: "The pull request is closed. There is no current head to prove." }, 409),
    });
    const user = userEvent.setup();
    await open(NOW);
    await user.click(screen.getByRole("button", { name: "Run the checks again" }));
    await user.click(await screen.findByRole("button", { name: "Run the checks" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "The pull request is closed. There is no current head to prove.",
    );
    expect(screen.getByText(/new commits since this run/)).toBeVisible();
    expect(screen.getByRole("button", { name: "Run the checks again" })).toBeEnabled();
  });

  it("runpage-stale: a proof on an earlier head does not clear the banner for a newer one", async () => {
    serve({ pull: { ...publishedPull, proof: proofOn(`b19d00c${"2".repeat(33)}`) } });
    await open(NOW);
    expect(screen.getByText(/new commits since this run/)).toBeVisible();
    expect(screen.getAllByText("Stale")).toHaveLength(3);
    expect(screen.queryByText(/the pull request’s latest commit\.$/)).toBeNull();
  });

  it("runpage-stale: Run the checks again is off for a task that did not pass and from another computer", async () => {
    serve();
    const failed = taskDetail({
      row: {
        ...taskDetail().row,
        state: "failed",
        cells: [{ stage: "checks", state: "failed", passed: 2, of: 3 }],
      },
    });
    const first = render(<RunPage detail={failed} pull={142} currentHead={NOW} />);
    await waitFor(() => expect(first.container.querySelector(".rp-head")).not.toBeNull());
    expect(screen.getByRole("button", { name: "Run the checks again" })).toBeDisabled();
    first.unmount();
    useConnection.setState({ remote: true });
    await open(NOW);
    const button = screen.getByRole("button", { name: "Run the checks again" });
    expect(button).toBeDisabled();
    expect(button).toHaveAttribute("title", "Not available from another computer");
    expect(posts()).toHaveLength(0);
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
    const checks = [...items].filter((item) =>
      item.querySelector("code")?.textContent?.startsWith("pnpm"),
    );
    expect(checks).toHaveLength(2);
    for (const item of checks)
      expect(within(item as HTMLElement).getByText("Stale")).toBeVisible();
  });

  it("runpage-stale: shows the pull request's address and published head from the run read", async () => {
    serve();
    await open(NOW);
    expect(
      screen.getByText("https://forge.example/acme/app/pull/142"),
    ).toBeVisible();
    expect(screen.getByText(PROOF)).toBeVisible();
    expect(
      screen.queryByText(/Pull request URL and head \(the stale proof\)/),
    ).toBeNull();
  });

  it("runpage-stale: shows nothing stale when the heads match, full or short", async () => {
    serve();
    const { unmount } = await open(PROOF);
    expect(screen.queryByText(/new commits since this run/)).toBeNull();
    expect(
      screen.queryByRole("button", { name: "Run the checks again" }),
    ).toBeNull();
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

  it("runpage-stale: omits the placeholder row and invents nothing when the publish recorded neither the address nor the head", async () => {
    serve({ pull: { number: 142, branch: "crew/task-redirect", commit: "a41c9e2" } });
    await open(NOW);
    expect(screen.queryByText(/new commits since this run/)).toBeNull();
    expect(screen.queryByText(/Pull request URL and head/)).toBeNull();
    expect(screen.queryByText("Planned")).toBeNull();
    expect(screen.queryByText("Address")).toBeNull();
    expect(screen.queryByText("Published head")).toBeNull();
  });

  it("runpage-stale: a failed run says Did not pass on the head", async () => {
    serve();
    const failed = taskDetail({
      row: {
        ...taskDetail().row,
        state: "failed",
        cells: [{ stage: "checks", state: "failed", passed: 2, of: 3 }],
      },
    });
    const view = render(
      <RunPage detail={failed} pull={142} currentHead={NOW} />,
    );
    await waitFor(() =>
      expect(view.container.querySelector(".rp-head")).not.toBeNull(),
    );
    expect(screen.getByText("Did not pass on a41c9e2")).toBeVisible();
  });

  it("runpage-stale: compares a short head with a full one by prefix and rejects anything that is not a hash", () => {
    const pull = {
      number: 1,
      branch: null,
      commit: null,
      url: null,
      head: "a41c9e2",
      proof: null,
    };
    expect(staleOf(pull, NOW)).toEqual({ proof: "a41c9e2", now: "e7d03bb" });
    expect(staleOf(pull, PROOF)).toBeNull();
    expect(staleOf({ ...pull, head: null }, NOW)).toBeNull();
    expect(staleOf({ ...pull, head: "zzzzzzz" }, NOW)).toBeNull();
    expect(staleOf(null, NOW)).toBeNull();
    expect(staleOf(pull, undefined)).toBeNull();
  });

  it("runpage-stale: a stored proof covers the pull request's head only when it ran on that commit, full or short", () => {
    const proof = { head: NOW, passed: true, checks: [] };
    const pull = { number: 1, branch: null, commit: null, url: null, head: PROOF, proof };
    expect(provedOf(pull, NOW)).toBe(proof);
    expect(provedOf(pull, "e7d03bb")).toBe(proof);
    expect(provedOf(pull, PROOF)).toBeNull();
    expect(provedOf(pull, null)).toBeNull();
    expect(provedOf(pull, "not a hash")).toBeNull();
    expect(provedOf({ ...pull, proof: null }, NOW)).toBeNull();
    expect(provedOf(null, NOW)).toBeNull();
  });

  it("UX-469: qualifies the header status chip for failed latest checks, stale proof, and passing latest checks", async () => {
    serve({ pull: { ...publishedPull, proof: proofOn(NOW, false) } });
    const failed = await open(NOW);
    const failedChip = failed.container.querySelector(".rp-head .rp-chip")!;
    expect(failedChip).toHaveTextContent("Run passed · latest checks failed");
    expect(failedChip).toHaveClass("rp-fail");
    failed.unmount();

    serve();
    const stale = await open(NOW);
    const staleChip = stale.container.querySelector(".rp-head .rp-chip")!;
    expect(staleChip).toHaveTextContent("Run passed · stale");
    expect(staleChip).not.toHaveClass("rp-fail");
    stale.unmount();

    serve({ pull: { ...publishedPull, proof: proofOn(NOW, true) } });
    const passing = await open(NOW);
    const passingChip = passing.container.querySelector(".rp-head .rp-chip")!;
    expect(passingChip).toHaveTextContent("Run passed · latest checks passed");
    expect(passingChip).not.toHaveClass("rp-fail");
    passing.unmount();

    serve();
    const current = await open(PROOF);
    expect(current.container.querySelector(".rp-head .rp-chip")).toHaveTextContent("Passed");

    const css = readFileSync(join(process.cwd(), "src/features/crew/runpage/runpage.css"), "utf8");
    expect(css).toMatch(/\.rp-head\s+\.rp-chip\s*\{[^}]*white-space:\s*normal;/);
  });
});
