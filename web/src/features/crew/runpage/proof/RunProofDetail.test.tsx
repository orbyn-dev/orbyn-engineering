import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setViewportWidth } from "../../../../test-support";
import { runPage, runningRunPage, taskDetail } from "../fixture";
import { RunProofDetail } from "./RunProofDetail";

const HEAD = `a41c9e2${"0".repeat(33)}`;
const NOW = `e7d03bb${"1".repeat(33)}`;
const answer = (body: unknown, status = 200) => new Response(JSON.stringify(body), { status });

const proofOn = (head: string, passed = true) => ({
  head,
  outcome: passed ? "passed" : "failed",
  at: "2026-11-07T15:10:00Z",
  checks: [
    { label: "unit", outcome: "pass", exit_code: 0, duration_ms: 1200, proves: "Unit tests pass.", commit: head.slice(0, 7) },
    { label: "keyboard", outcome: "pass", exit_code: 0, duration_ms: 900, proves: "Keyboard access passes.", commit: head.slice(0, 7) },
    { label: "docs", outcome: passed ? "pass" : "fail", exit_code: passed ? 0 : 1, duration_ms: 600, proves: "Docs match.", commit: head.slice(0, 7) },
  ],
});

const withProof = (head: string, passed = true, over = {}) =>
  runPage({
    pull: {
      number: 142,
      branch: "crew/task-redirect",
      commit: HEAD,
      url: "https://forge.example/acme/app/pull/142",
      head,
      proof: proofOn(head, passed),
    },
    ...over,
  });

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
    expect(screen.getByText("Brief digest (brief_digest): 2a9c1b2c… (worker context brief; not a check or review receipt) · Scenario/fixture and input/grant freshness: design-ahead read-only projection (not evaluated in this slice)")).toBeVisible();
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
    const status = await screen.findByText("Run proof: Verified on this device (signed_at 2026-11-07 14:58 UTC)");
    expect(status).toHaveClass("rp-verify-ok");
    expect(container.querySelector(".rp-proof-green")).not.toBeNull();
    expect(container.querySelector(".rp-proof-banner-good")).not.toBeNull();
    expect(screen.getByText("Run proof", { selector: ".rp-proof-pill-good" })).toBeVisible();
    expect(screen.getByText("Verified on current head a41c9e2")).toBeVisible();
    expect(screen.getByText("Fresh on the current head a41c9e2.")).toBeVisible();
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
    expect(await screen.findByText("Run proof: Verified on this device (signed_at 2026-11-07 14:58 UTC); the recorded checks did not pass")).toBeVisible();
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
    expect(await screen.findByText("Run proof: Verified on this device (signed_at 2026-11-07 14:58 UTC); no checks were recorded")).toBeVisible();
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
