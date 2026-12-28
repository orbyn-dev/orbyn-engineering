import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setViewportWidth } from "../../../../test-support";
import { PROOF_HEAD as HEAD, PROOF_NOW as NOW, runPage, runningRunPage, taskDetail, withProof } from "../fixture";
import { RunProofDetail } from "./RunProofDetail";

const openFollowUp = vi.hoisted(() => vi.fn(() => true));
vi.mock("./followUp", () => ({
  useOpenFollowUp: () => openFollowUp,
  useFollowUpAvailable: () => true,
  returningFinding: () => undefined,
  restoreFollowUp: () => undefined,
}));

const answer = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });

const renderDetail = (props: Partial<Parameters<typeof RunProofDetail>[0]> = {}) =>
  render(
    <RunProofDetail
      detail={taskDetail()}
      run={withProof(HEAD)}
      taskId="task-redirect"
      currentHead={HEAD}
      {...props}
    />,
  );

beforeEach(() => {
  openFollowUp.mockClear();
  vi.stubGlobal("fetch", vi.fn((url: string, init?: RequestInit) => {
    if (init?.method === "POST" && String(url).endsWith("/verify")) {
      return Promise.resolve(answer({ status: "verified", signed_at: "2026-11-07T14:58:00Z" }));
    }
    return Promise.resolve(answer({ code: "not_found", message: "not found" }, 404));
  }));
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("RunProofDetail (Pass 643 crew-proof-detail / -stale / -narrow)", () => {
  it("renders RUN PROOF detail with exact copy, Not recorded honesty and Verify only on click", async () => {
    const user = userEvent.setup();
    const { container } = renderDetail({ briefDigest: "2a9c1b2c3d4e", goalAcceptance: "Keyboard check passes for the current revision" });
    expect(screen.getByRole("region", { name: "Run proof" })).toBeVisible();
    expect(screen.getByRole("heading", { name: "Run proof · Use next in the auth redirect" })).toBeVisible();
    expect(screen.getByText("Claim: Passed for the current head a41c9e2 · 3 checks · 1 reviewer lane")).toBeVisible();
    expect(screen.getByText("Fresh on the current head a41c9e2.")).toBeVisible();
    expect(screen.getByText("Passed on current head a41c9e2 (not yet verified on this device)")).toBeVisible();
    expect(screen.getByText(/0 open findings · acceptance met: Keyboard check passes for the current revision/)).toBeVisible();
    expect(screen.getByText("Checks: 3 passed (unit, keyboard, docs) · Review gate: 1 lane (codex) Pass · 2 findings (1 confirmed, 0 open)")).toBeVisible();
    // Fresh but unverified is not green-styled: banner neutral, no green pill/section.
    expect(container.querySelector(".rp-proof-banner-good")).toBeNull();
    expect(container.querySelector(".rp-proof-banner-muted")).not.toBeNull();
    expect(screen.getByText("Brief digest: 2a9c1b2c… (worker context brief; not a check or review receipt) · Scenario/fixture and input/grant freshness: Not evaluated")).toBeVisible();
    expect(screen.getByText(/Commit a41c9e2 · Tree: Not recorded for this task · Clean checkout: Not recorded · Environment: Not recorded for this check/)).toBeVisible();
    expect(screen.getByText("This page is a snapshot of this device’s records.")).toBeVisible();
    expect(screen.getByText("Open Activity")).toHaveAttribute("href", "#/crew/activity?task=task-redirect");
    expect(screen.getByText("Run checks")).toHaveAttribute("href", "#rp-checks");
    expect(screen.queryByText("While you were away")).toBeNull();
    expect(screen.getByText("Open pull request")).toHaveAttribute("href", "https://forge.example/acme/app/pull/142");
    // Never verified before the explicit click, and no deferred/incomplete claims.
    expect(screen.getByRole("button", { name: "Verify" })).toBeEnabled();
    expect(screen.getByText("Not verified on this device yet")).toBeVisible();
    expect(container.querySelector(".rp-proof-green")).toBeNull();
    expect(container.querySelector(".rp-proof-pill-good")).toBeNull();
    expect(container.textContent).not.toMatch(/Signed proof|Brief sha256|Incomplete local report|Interrupted|Not run/);

    await user.click(screen.getByRole("button", { name: "Verify" }));
    const status = await screen.findByText("Run proof: Verified on this device (signed at 2026-11-07 14:58 UTC)");
    expect(status).toHaveClass("rp-verify-ok");
    expect(container.querySelector(".rp-proof-green")).not.toBeNull();
    expect(container.querySelector(".rp-proof-banner-good")).not.toBeNull();
    expect(screen.getByText("Run proof", { selector: ".rp-proof-pill-good" })).toBeVisible();
    expect(screen.getByText("Verified on current head a41c9e2")).toBeVisible();
    expect(screen.getByText("Fresh on the current head a41c9e2.")).toBeVisible();
  });

  it("keeps verification across a reread but never transfers it to a replacement receipt", async () => {
    const { container, rerender } = renderDetail();
    await userEvent.click(screen.getByRole("button", { name: "Verify" }));
    expect(await screen.findByText("Verified on current head a41c9e2")).toBeVisible();
    const show = (head: string) => (
      <RunProofDetail taskId="task-redirect" detail={taskDetail()} run={withProof(head)} currentHead={head} />
    );
    rerender(show(HEAD));
    expect(container.querySelector(".rp-proof-green")).not.toBeNull();
    rerender(show(NOW));
    expect(container.querySelector(".rp-proof-green")).toBeNull();
    expect(screen.getByText("Not verified on this device yet")).toBeVisible();
    expect(fetch).toHaveBeenCalledTimes(1);
  });

  it.each(["checks", "state"])("retires verification when run %s change under the same pull proof", async (field) => {
    const { container, rerender } = renderDetail();
    await userEvent.click(screen.getByRole("button", { name: "Verify" }));
    expect(container.querySelector(".rp-proof-green")).not.toBeNull();
    const next = withProof(HEAD);
    if (field === "checks") next.checks = next.checks.slice(0, 1);
    else next.state = "failed";
    rerender(<RunProofDetail taskId="task-redirect" detail={taskDetail()} run={next} currentHead={HEAD} />);
    expect(screen.getByText("Not verified on this device yet")).toBeVisible();
    expect(fetch).toHaveBeenCalledTimes(1);
  });

  it("discards a late verification after the same task gets a new proof on the same head", async () => {
    let resolve!: (response: Response) => void;
    vi.mocked(fetch).mockReturnValueOnce(new Promise((done) => { resolve = done; }));
    const { container, rerender } = renderDetail();
    await userEvent.click(screen.getByRole("button", { name: "Verify" }));
    const next = withProof(HEAD);
    next.pull!.proof!.at = "2026-11-07T16:10:00Z";
    rerender(<RunProofDetail taskId="task-redirect" detail={taskDetail()} run={next} currentHead={HEAD} />);
    await act(async () => resolve(answer({ status: "verified", signed_at: "2026-11-07T14:58:00Z" })));
    expect(container.querySelector(".rp-proof-green")).toBeNull();
    expect(screen.getByText("Not verified on this device yet")).toBeVisible();
    expect(screen.getByRole("button", { name: "Verify" })).toBeEnabled();
    expect(fetch).toHaveBeenCalledTimes(1);
  });

  it("retires verification when the live task disappears", async () => {
    const { container, rerender } = renderDetail();
    await userEvent.click(screen.getByRole("button", { name: "Verify" }));
    expect(await screen.findByText("Verified on current head a41c9e2")).toBeVisible();
    rerender(<RunProofDetail taskId="task-redirect" detail={taskDetail()} run={withProof(HEAD)} currentHead={HEAD} liveTaskAbsent />);
    expect(container.querySelector(".rp-proof-green")).toBeNull();
    expect(screen.getByRole("button", { name: "Verify" })).toBeDisabled();
  });

  it("renders stale/historical with no green, no Fresh, and a verified historical receipt stays muted", async () => {
    const user = userEvent.setup();
    const { container } = renderDetail({ currentHead: NOW, run: withProof(HEAD) });
    expect(container.querySelector(".rp-proof")).toHaveAttribute("data-proof-state", "stale");
    expect(screen.getByText("Stale · this pull request is now at e7d03bb; the run-proof receipt covers a41c9e2.")).toBeVisible();
    expect(screen.getByText("Passed on a41c9e2 (historical)")).toBeVisible();
    expect(screen.getByText("Historical", { selector: ".rp-proof-pill" })).toBeVisible();
    expect(container.querySelector(".rp-proof-green")).toBeNull();
    expect(container.querySelector(".rp-proof-pill-good")).toBeNull();
    expect(screen.queryByText("Fresh", { selector: ".rp-proof-pill" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Verify" }));
    const status = await screen.findByText(/historical only, not verified for the current head/);
    expect(status).toHaveClass("rp-muted");
    expect(container.querySelector(".rp-proof-green")).toBeNull();
    expect(container.querySelector(".rp-proof-pill-good")).toBeNull();
  });

  it("renders unknown when the current head is unread; never Fresh or green", () => {
    const { container } = renderDetail({ currentHead: null });
    expect(screen.getByText("Unknown · the current head cannot be read.")).toBeVisible();
    expect(screen.getByText("Never shown as Fresh; missing current head stays Unknown/Unverified, never a pass.")).toBeVisible();
    expect(screen.getByText("Claim incomplete · current head Unknown")).toBeVisible();
    expect(container.querySelector(".rp-proof-green")).toBeNull();
    expect(screen.queryByText("Fresh", { selector: ".rp-proof-pill" })).toBeNull();
  });

  it("shows mismatch, unsigned and verify-error states without green", async () => {
    const user = userEvent.setup();
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer({ status: "mismatch", signed_at: null }))));
    const first = renderDetail();
    await user.click(screen.getByRole("button", { name: "Verify" }));
    expect(await screen.findByText("Proof does not match")).toHaveClass("rp-verify-bad");
    expect(first.container.querySelector(".rp-proof-green")).toBeNull();
    first.unmount();

    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer({ status: "unsigned", signed_at: null }))));
    const second = renderDetail();
    await user.click(screen.getByRole("button", { name: "Verify" }));
    expect(await screen.findByText("Not signed on this device")).toHaveClass("rp-muted");
    expect(second.container.querySelector(".rp-proof-green")).toBeNull();
    second.unmount();

    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer({ code: "internal", message: "Verify check failed." }, 500))));
    const third = renderDetail();
    await user.click(screen.getByRole("button", { name: "Verify" }));
    expect(await screen.findByText("Verify check failed.")).toHaveClass("rp-verify-bad");
    expect(third.container.querySelector(".rp-proof-green")).toBeNull();
  });

  it("disables Verify and explains when the task is not final (the server signs only the final work task)", () => {
    renderDetail({ detail: taskDetail({ row: { ...taskDetail().row, state: "verifying" } }), run: runningRunPage({ commit: HEAD }) });
    const button = screen.getByRole("button", { name: "Verify" });
    expect(button).toBeDisabled();
    expect(button).toHaveAttribute("title", "Run proof is signed only for the final task (the server signs only the final work task)");
    expect(screen.getByText("Run proof is signed only for the final task (the server signs only the final work task)")).toBeVisible();
    expect(screen.queryByText("Run proof: Verified on this device", { exact: false })).toBeNull();
  });

  it("renders a failed verified receipt as Failed / not green, and a zero-check receipt as No checks recorded", async () => {
    const user = userEvent.setup();
    const failed = renderDetail({ run: withProof(HEAD, false), goalAcceptance: "Keyboard check passes for the current revision" });
    expect(screen.getByText("Failed on current head a41c9e2")).toBeVisible();
    expect(screen.getByText(/2 of 3 checks passed · 1 lane \(codex\) · 0 open findings · acceptance not met/)).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Verify" }));
    expect(await screen.findByText("Run proof: Verified on this device (signed at 2026-11-07 14:58 UTC); the recorded checks did not pass")).toBeVisible();
    expect(screen.getByText("Verified · failed", { selector: ".rp-proof-pill" })).toBeVisible();
    expect(failed.container.querySelector(".rp-proof-green")).toBeNull();
    expect(failed.container.querySelector(".rp-proof-pill-good")).toBeNull();
    expect(failed.container.querySelector(".rp-proof-banner-good")).toBeNull();
    expect(failed.container.querySelector(".rp-proof-banner-warn")).not.toBeNull();
    failed.unmount();

    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer({ status: "verified", signed_at: "2026-11-07T14:58:00Z" }))));
    const zero = renderDetail({ run: runPage({ checks: [], pull: null }) });
    expect(screen.getByText("No checks recorded on current head a41c9e2")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Verify" }));
    expect(await screen.findByText("Run proof: Verified on this device (signed at 2026-11-07 14:58 UTC); no checks were recorded")).toBeVisible();
    expect(screen.getByText("Verified · no checks", { selector: ".rp-proof-pill" })).toBeVisible();
    expect(zero.container.querySelector(".rp-proof-green")).toBeNull();
  });

  it("declares narrow stacking and green-only-when-good banner styling in proof.css", () => {
    const css = readFileSync(join(process.cwd(), "src/features/crew/runpage/proof/proof.css"), "utf8");
    expect(css).toMatch(/\.rp-proof-banner-good\s*\{[^}]*background:\s*var\(--color-greenSoft\)/s);
    expect(css).toMatch(/\.rp-proof-banner-muted\s*\{[^}]*background:\s*var\(--color-sunken\)/s);
    const narrow = [...css.matchAll(/@media\s*\(max-width:\s*520px\)\s*\{(?:[^{}]|\{[^}]*\})*\}/g)].map((m) => m[0]).join("\n");
    expect(narrow).toMatch(/\.rp-proof-head\s*\{\s*flex-direction:\s*column;/s);
    expect(narrow).toMatch(/\.rp-proof-title\s*\{[^}]*flex:\s*none;/s);
    expect(narrow).toMatch(/\.rp-sec\.rp-proof\s+\.rp-proof-row\s*\{\s*grid-template-columns:\s*1fr;/s);
  });

  it("renders a narrow 420 px detail with reachable links and stacked rows (no fresh claims from layout)", () => {
    setViewportWidth(420);
    const { container } = renderDetail();
    expect(screen.getByRole("heading", { name: "Run proof · Use next in the auth redirect" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Verify" })).toBeVisible();
    expect(screen.getByText("Open Activity")).toBeVisible();
    expect(screen.getByText("Run checks")).toBeVisible();
    expect(container.querySelector(".rp-proof")).toHaveAttribute("data-proof-state", "fresh");
    // Detail rows remain grouped for a reader even when CSS stacks them at 420 px.
    expect(within(screen.getByRole("region", { name: "Run proof" })).getByText("Freshness")).toBeVisible();
  });
});

describe("recorded review evidence", () => {
  function recorded() {
    const detail = taskDetail();
    detail.findings[0]!.commit = HEAD;
    detail.findings[0]!.evidence = "Missing redirect guard token=example /Users/test/private";
    detail.findings[1]!.commit = "1234567";
    return detail;
  }

  it("visits recorded items without reading files, requesting verification or linking missing previews", async () => {
    const user = userEvent.setup();
    renderDetail({ detail: recorded() });
    const evidence = within(screen.getByRole("region", { name: "Review evidence" }));
    expect(evidence.getByText("Missing redirect guard token=[hidden] [path hidden]")).toBeVisible();
    expect(evidence.getByText("Saved preview · auth/redirect.ts · line 18")).toBeVisible();
    expect(evidence.getByRole("button", { name: "Previous" })).toBeDisabled();
    await user.click(evidence.getByText("Open check"));
    expect(evidence.getByText(/security · Round 1 · a41c9e2/)).toBeVisible();
    await user.click(evidence.getByRole("button", { name: "Next" }));
    expect(evidence.getByText("2 of 2")).toBeVisible();
    expect(evidence.getByText("Preview unavailable.")).toBeVisible();
    expect(evidence.queryByRole("link")).toBeNull();
    expect(evidence.getByRole("button", { name: "Next" })).toBeDisabled();
    await user.click(evidence.getByRole("button", { name: "Previous" }));
    expect(evidence.getByText("1 of 2")).toBeVisible();
    expect(fetch).not.toHaveBeenCalled();
  });

  it("UX-527: moves focus to the opposite enabled direction button at either evidence endpoint without dropping to body", async () => {
    const user = userEvent.setup();
    const detail = recorded();
    detail.findings.push({ ...detail.findings[0]!, id: "f3", claim: "Third finding", evidence: "Third preview" });
    const showFinding = vi.fn();
    renderDetail({ detail, showFinding });
    const evidence = within(screen.getByRole("region", { name: "Review evidence" }));
    const prev = evidence.getByRole("button", { name: "Previous" });
    const next = evidence.getByRole("button", { name: "Next" });
    next.focus();
    expect(next).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(evidence.getByRole("status")).toHaveTextContent("2 of 3");
    expect(next).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(evidence.getByRole("status")).toHaveTextContent("3 of 3");
    expect(next).toBeDisabled();
    expect(prev).toBeEnabled();
    expect(prev).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(evidence.getByRole("status")).toHaveTextContent("2 of 3");
    expect(prev).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(evidence.getByRole("status")).toHaveTextContent("1 of 3");
    expect(prev).toBeDisabled();
    expect(next).toBeEnabled();
    expect(next).toHaveFocus();
    await user.click(evidence.getByRole("button", { name: "Show finding · f1" }));
    expect(showFinding).toHaveBeenCalledWith(0);
  });

  it("tracks the finding through reorder and retires replaced or mismatched records", () => {
    const detail = recorded();
    const show = () => <RunProofDetail taskId={detail.row.id} detail={detail} run={withProof(HEAD)} />;
    const view = render(show());
    detail.findings.reverse();
    view.rerender(show());
    expect(screen.getByText("2 of 2")).toBeVisible();
    detail.findings[1]!.commit = "1111111";
    view.rerender(show());
    expect(screen.queryByText(/Missing redirect guard/)).toBeNull();
    expect(screen.getByText("This finding is no longer available.")).toBeVisible();
    detail.crew = "another-crew";
    view.rerender(show());
    expect(screen.queryByRole("region", { name: "Review evidence" })).toBeNull();
  });
});

it("skips blank and ambiguous finding IDs without trapping the reader", () => {
  const detail = taskDetail();
  const first = detail.findings[0]!;
  detail.findings = [{ ...first, id: " " }, first, first, { ...detail.findings[1]!, evidence: "Only valid preview" }];
  renderDetail({ detail });
  expect(screen.getByText("Only valid preview")).toBeVisible();
  expect(screen.queryByRole("navigation", { name: "Check evidence" })).toBeNull();
});

describe("follow-up revalidation", () => {
  const run = withProof(HEAD, true, { follow_up: { project_id: "project", thread_id: "source" } });
  const detail = taskDetail();
  detail.findings[0]!.commit = HEAD;
  const button = () => screen.getByRole("button", { name: "Draft follow-up" });

  it.each(["target", "receipt", "finding", "duplicate", "access"])("rejects changed %s before opening a draft", async (change) => {
    const fresh = structuredClone(run);
    const task = structuredClone(detail);
    if (change === "target") fresh.follow_up!.thread_id = "other";
    if (change === "receipt") fresh.pull!.proof!.at = "2026-11-07T16:10:00Z";
    if (change === "finding") task.findings[0]!.status = "regressed";
    if (change === "duplicate") task.findings.push(task.findings[0]!);
    vi.mocked(fetch).mockResolvedValueOnce(answer(task, change === "access" ? 403 : 200)).mockResolvedValueOnce(answer(fresh));
    renderDetail({ run, detail });
    await userEvent.click(button());
    expect(await screen.findByText(/Follow-up unavailable/)).toBeVisible();
    expect(openFollowUp).not.toHaveBeenCalled();
  });

  it("reports a refused handoff after both records match", async () => {
    vi.mocked(fetch).mockResolvedValueOnce(answer(detail)).mockResolvedValueOnce(answer(run));
    openFollowUp.mockReturnValueOnce(false);
    renderDetail({ run, detail });
    await userEvent.click(button());
    expect(await screen.findByText(/Follow-up unavailable/)).toBeVisible();
    expect(openFollowUp).toHaveBeenCalledTimes(1);
    expect(button()).toBeEnabled();
  });

  it("ignores a late read after selecting another finding", async () => {
    let finish!: (response: Response) => void;
    vi.mocked(fetch).mockReturnValueOnce(new Promise((done) => { finish = done; })).mockResolvedValueOnce(answer(run));
    renderDetail({ run, detail });
    await userEvent.click(button());
    expect(button()).toBeDisabled();
    await userEvent.click(screen.getByRole("button", { name: "Next" }));
    await act(async () => finish(answer(detail)));
    expect(openFollowUp).not.toHaveBeenCalled();
    expect(button()).toBeEnabled();
  });

  it("UX-544: restores focus to Draft follow-up after changed-chat rejection unless focus moved elsewhere", async () => {
    const user = userEvent.setup();
    const changed = structuredClone(run);
    changed.follow_up!.thread_id = "t-tools";
    vi.mocked(fetch).mockResolvedValueOnce(answer(detail)).mockResolvedValueOnce(answer(changed));
    renderDetail({ run, detail });
    const action = button();
    action.focus();
    await user.keyboard("{Enter}");
    expect(await screen.findByText(/Follow-up unavailable/)).toBeVisible();
    expect(action).toBeEnabled();
    expect(action).toHaveFocus();

    // Moving focus deliberately while checking must not be stolen when the read rejects.
    let finish!: (response: Response) => void;
    vi.mocked(fetch).mockReturnValueOnce(new Promise((done) => { finish = done; })).mockResolvedValueOnce(answer(changed));
    await user.keyboard("{Enter}");
    expect(action).toBeDisabled();
    const openCheck = screen.getByText("Open check");
    openCheck.focus();
    expect(openCheck).toHaveFocus();
    await act(async () => finish(answer(detail)));
    expect(action).toBeEnabled();
    expect(openCheck).toHaveFocus();
  });

  it("keeps archives read-only even when their original chat still exists", () => {
    renderDetail({ run, detail, readOnly: true });
    expect(screen.queryByRole("button", { name: "Draft follow-up" })).toBeNull();
    expect(fetch).not.toHaveBeenCalled();
  });
});
