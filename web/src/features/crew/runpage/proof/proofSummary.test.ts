import { describe, expect, it } from "vitest";
import { proofSummary, SIGN_FINAL_ONLY } from "./proofSummary";
import { runPage, runningRunPage, taskDetail } from "../fixture";

const HEAD = `a41c9e2${"0".repeat(33)}`;
const NOW = `e7d03bb${"1".repeat(33)}`;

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

const verify = (status: "verified" | "mismatch" | "unsigned", signedAt: string | null = null) => ({ status, signedAt });

describe("proofSummary (Pass 643 run-proof detail, client-only)", () => {
  it("fresh + verified on this device is the only green state; signed at comes from verify", () => {
    const s = proofSummary({
      detail: taskDetail(),
      run: withProof(HEAD),
      currentHead: HEAD,
      verify: verify("verified", "2026-11-07T14:58:00Z"),
      briefDigest: "2a9c1b2c3d4e5f60",
      goalAcceptance: "Keyboard check passes for the current revision",
    });
    expect(s.state).toBe("fresh");
    expect(s.final).toBe(true);
    expect(s.green).toBe(true);
    expect(s.verifyState).toBe("verified");
    expect(s.signedText).toBe("Run proof: Verified on this device (signed at 2026-11-07 14:58 UTC)");
    expect(s.verifyClass).toBe("rp-verify-ok");
    expect(s.claimHeadSmall).toContain("Claim: Passed for the current head a41c9e2 · 3 checks · 1 reviewer lane");
    expect(s.claimTitle).toBe("Verified on current head a41c9e2");
    expect(s.claimDetail).toContain("3 checks passed");
    expect(s.claimDetail).toContain("1 lane (codex)");
    expect(s.claimDetail).toContain("acceptance met: Keyboard check passes for the current revision");
    expect(s.claimDetail).toContain("0 open findings");
    expect(s.openFindingsText).toBe("0 open findings");
    expect(s.receiptText).toBe("Checks: 3 passed (unit, keyboard, docs) · Review gate: 1 lane (codex) Pass · 2 findings (1 confirmed, 0 open)");
    expect(s.commitNote).not.toMatch(/not joined in this slice|RunnerTree|tree_digest|binary_digest|ui_digest/);
    expect(s.verifiedPill).toBe("Run proof");
    expect(s.inputs.briefDigest).toBe("2a9c1b2c…");
    expect(s.inputs.goalAcceptance).toBe("Keyboard check passes for the current revision");
    expect(s.inputs.scenario).toBe("Not evaluated");
    expect(s.treeText).toBe("Not recorded for this task");
    expect(s.cleanText).toBe("Not recorded");
    expect(s.environmentText).toBe("Not recorded for this check");
    expect(s.commitNote).toContain("Not recorded is never inferred");
    // Comparison fields are not shown unless a separate comparison record supplies them.
    expect(s.commitNote).toContain("If a separate comparison record exists, those fields come only from that record");
    expect(s.commitNote).not.toMatch(/they are shown only when/);
    expect(s.recordedText).toContain("Run proof recorded 2026-11-07 15:10 UTC");
    expect(s.recordedText).toContain("local only");
    expect(s.pullUrl).toBe("https://forge.example/acme/app/pull/142");
    expect(s.sourcesText).toContain("Stored locally only; nothing is uploaded.");
    expect(s.sourcesText).not.toMatch(/brief_digest|signed_at|no new ledger|Interrupted|Not run|Incomplete local report/);
    expect(s.bindText).not.toContain("brief_digest");
  });

  it("a fresh proof is not green before the person verifies on this device; signed at is never present", () => {
    const s = proofSummary({ detail: taskDetail(), run: withProof(HEAD), currentHead: HEAD, verify: null });
    expect(s.state).toBe("fresh");
    expect(s.green).toBe(false);
    expect(s.verifyState).toBe("idle");
    expect(s.signedAt).toBeNull();
    expect(s.signedText).toBe("Not verified on this device yet");
    expect(s.canSign).toBe(true);
    expect(s.verifyDisabledReason).toBeNull();
    expect(s.bannerTone).toBe("muted");
    expect(s.verifiedPill).toBe("Not verified");
    expect(s.claimTitle).toBe("Passed on current head a41c9e2 (not yet verified on this device)");
    expect(s.inputs.briefDigest).toBe("Not recorded");
    expect(s.inputs.goalAcceptance).toBe("Not recorded");
  });

  it("stale/historical is never green, even when the old receipt was verified", () => {
    const s = proofSummary({
      detail: taskDetail(),
      run: withProof(HEAD),
      currentHead: NOW,
      verify: verify("verified", "2026-11-07T14:58:00Z"),
    });
    expect(s.state).toBe("stale");
    expect(s.green).toBe(false);
    expect(s.claimTitle).toBe("Passed on a41c9e2 (historical)");
    expect(s.bannerTitle).toBe("Stale · this pull request is now at e7d03bb; the run-proof receipt covers a41c9e2.");
    expect(s.bannerBody).toContain("The checks below are historical and are not relabelled current.");
    expect(s.bannerBody).toContain("The run proof does not cover e7d03bb.");
    expect(s.signedText).toContain("historical only, not verified for the current head");
    expect(s.verifyClass).toBe("rp-muted");
    expect(s.freshnessTitle).toBe("Stale · head moved");
    expect(s.freshnessNote).toContain("Scenario, input, and grant freshness are not evaluated here.");
    expect(s.freshnessNote).not.toMatch(/design-ahead|in this slice/);
  });

  it("missing or malformed current head is Unknown — never Fresh, never stale, never green", () => {
    for (const current of [null, undefined, "not-a-head"]) {
      const s = proofSummary({ detail: taskDetail(), run: withProof(HEAD), currentHead: current, verify: verify("verified", "2026-11-07T14:58:00Z") });
      expect(s.state).toBe("unknown");
      expect(s.green).toBe(false);
      expect(s.bannerTitle).toBe("Unknown · the current head cannot be read.");
      expect(s.bannerBody).toContain("Never shown as Fresh");
      expect(s.claimTitle).toBe("Claim incomplete · current head Unknown");
      expect(s.signedText).toContain("historical only, not verified for the current head");
      expect(s.verifyClass).toBe("rp-muted");
    }
  });

  it("signs only the final work task: a running task cannot sign and is never green", () => {
    const running = runningRunPage({ commit: HEAD });
    // Older services may send final-only text while verification is still running.
    running.checks[0]!.label = "internal acceptance command";
    running.checks[0]!.proves = "internal acceptance criterion";
    const s = proofSummary({
      detail: taskDetail({ row: { ...taskDetail().row, state: "verifying" } }),
      run: running,
      currentHead: HEAD,
      verify: verify("verified", "2026-11-07T14:58:00Z"),
    });
    expect(s.final).toBe(false);
    expect(s.canSign).toBe(false);
    expect(s.verifyDisabledReason).toBe(SIGN_FINAL_ONLY);
    expect(s.green).toBe(false);
    expect(s.claimStatus).toBe("not-final");
    expect(s.claimTitle).toContain("Not final");
    expect(s.bannerBody).toContain("This task is not final");
    expect(s.claimFailed).toBe(false);
    expect(s.verifyClass).toBe("rp-muted");
    expect(s.signedText).toContain("the task is not final");
    expect(s.receiptNote).toContain("before it is final");
    expect(s.verifiedPill).toBe("Verified · not final");
    expect(JSON.stringify(s)).not.toContain("internal acceptance");
    expect(s.checks.map((one) => one.label)).toEqual(["Check 1", "Check 2"]);
    expect(s.checks[0]?.proves).toBe("Withheld until the task is final");
  });

  it("no checks recorded and no proof time are stated honestly, never invented", () => {
    const s = proofSummary({ detail: taskDetail(), run: runPage({ checks: [], pull: null }), currentHead: HEAD });
    expect(s.checksText).toBe("No checks recorded");
    expect(s.claimHeadSmall).toContain("0 checks");
    expect(s.inputs.checks).toBe("Not recorded");
    expect(s.recordedAt).toBeNull();
    expect(s.recordedText).toBe("Run proof recording: Not recorded");
    expect(s.notVerifiedText).toBe("The mobile app’s redirect: no check covers it.");
  });

  it("mismatch, unsigned and verify error are not green and map to the right tone", () => {
    const mismatch = proofSummary({ detail: taskDetail(), run: withProof(HEAD), currentHead: HEAD, verify: verify("mismatch") });
    expect(mismatch.state).toBe("fresh");
    expect(mismatch.green).toBe(false);
    expect(mismatch.signedText).toBe("Proof does not match");
    expect(mismatch.verifyClass).toBe("rp-verify-bad");
    const unsigned = proofSummary({ detail: taskDetail(), run: withProof(HEAD), currentHead: HEAD, verify: verify("unsigned") });
    expect(unsigned.signedText).toBe("Not signed on this device");
    expect(unsigned.verifyClass).toBe("rp-muted");
    const error = proofSummary({ detail: taskDetail(), run: withProof(HEAD), currentHead: HEAD, verifyError: "Verify check failed." });
    expect(error.signedText).toBe("Verify check failed.");
    expect(error.verifyClass).toBe("rp-verify-bad");
    expect(error.green).toBe(false);
  });

  it("brief digest, goal acceptance and existing FlowTaskGates can be joined when a caller has them", () => {
    const s = proofSummary({
      detail: taskDetail(),
      run: withProof(HEAD),
      currentHead: HEAD,
      briefDigest: "2a9c…",
      goalAcceptance: "Keyboard check passes for the current revision",
      gates: {
        crew: "crew-redirect",
        task: "task-redirect",
        finished: true,
        gates: [
          { stage: "checks", rule: "all checks pass", decider: "code", outcome: "pass", at: "2026-11-07T14:50:00Z" },
          { stage: "review", rule: "one lane passes", decider: "code", outcome: "pass", lane: "security", at: "2026-11-07T14:51:00Z" },
        ],
        truncated: false,
      },
    });
    expect(s.gateCount).toBe(2);
    expect(s.gatesText).toBe("2 gate provenance rows recorded");
    expect(s.mergeGateText).toBe("Merge: merged");
    expect(s.inputs.briefDigest).toBe("2a9c…");
  });

  it("a proof on an earlier head is the historical receipt, and short/full heads compare by prefix", () => {
    const s = proofSummary({ detail: taskDetail(), run: withProof(HEAD), currentHead: "a41c9e2" });
    expect(s.state).toBe("fresh");
    expect(s.green).toBe(false);
    const shortWrong = proofSummary({ detail: taskDetail(), run: withProof(HEAD), currentHead: "b19d00c" });
    expect(shortWrong.state).toBe("stale");
  });

  it("a failed proof / failing check is never green, even when fresh + verified + final", () => {
    const failed = proofSummary({
      detail: taskDetail(),
      run: withProof(HEAD, false),
      currentHead: HEAD,
      verify: verify("verified", "2026-11-07T14:58:00Z"),
      goalAcceptance: "Keyboard check passes for the current revision",
    });
    expect(failed.state).toBe("fresh");
    expect(failed.claimPassed).toBe(false);
    expect(failed.claimFailed).toBe(true);
    expect(failed.claimStatus).toBe("failed");
    expect(failed.green).toBe(false);
    expect(failed.claimHeadSmall).toBe("Claim: Failed for the current head a41c9e2 · 3 checks · 1 reviewer lane");
    expect(failed.claimTitle).toBe("Failed on current head a41c9e2");
    expect(failed.claimDetail).toContain("2 of 3 checks passed");
    expect(failed.claimDetail).toContain("acceptance not met: Keyboard check passes for the current revision");
    expect(failed.receiptText).toContain("Checks: 2 of 3 passed (unit, keyboard)");
    expect(failed.bannerTone).toBe("warn");
    expect(failed.bannerBody).toContain("the recorded checks did not pass");
    expect(failed.signedText).toContain("the recorded checks did not pass");
    expect(failed.verifyClass).toBe("rp-muted");
    expect(failed.verifiedPill).toBe("Verified · failed");

    const contradictory = proofSummary({
      detail: taskDetail(),
      run: runPage({
        pull: {
          number: 142,
          branch: "crew/task-redirect",
          commit: HEAD,
          url: null,
          head: HEAD,
          proof: { ...proofOn(HEAD, true), checks: proofOn(HEAD, true).checks.map((c, i) => (i === 2 ? { ...c, outcome: "fail", exit_code: 1 } : c)) },
        },
      }),
      currentHead: HEAD,
      verify: verify("verified", "2026-11-07T14:58:00Z"),
    });
    expect(contradictory.claimPassed).toBe(false);
    expect(contradictory.claimFailed).toBe(true);
    expect(contradictory.green).toBe(false);
  });

  it("zero checks are 'No checks recorded' — never Passed or green even when verified", () => {
    const s = proofSummary({
      detail: taskDetail(),
      run: runPage({ checks: [], pull: null }),
      currentHead: HEAD,
      verify: verify("verified", "2026-11-07T14:58:00Z"),
      goalAcceptance: "Keyboard check passes for the current revision",
    });
    expect(s.state).toBe("fresh");
    expect(s.claimStatus).toBe("no-checks");
    expect(s.claimPassed).toBe(false);
    expect(s.claimFailed).toBe(false);
    expect(s.green).toBe(false);
    expect(s.claimHeadSmall).toBe("Claim: No checks recorded for the current head a41c9e2 · 0 checks · 1 reviewer lane");
    expect(s.claimTitle).toBe("No checks recorded on current head a41c9e2");
    expect(s.claimDetail).toContain("No checks recorded");
    expect(s.claimDetail).toContain("acceptance not recorded");
    expect(s.bannerTone).toBe("muted");
    expect(s.bannerBody).toContain("no checks were recorded. A verified receipt is not a pass claim.");
    expect(s.signedText).toContain("no checks were recorded");
    expect(s.verifyClass).toBe("rp-muted");
    expect(s.verifiedPill).toBe("Verified · no checks");
  });

  it("a final non-work task is never green: verify returns unsigned/404 and the UI claims nothing", () => {
    const review = taskDetail({ row: { ...taskDetail().row, kind: "review" } });
    const s = proofSummary({ detail: review, run: withProof(HEAD), currentHead: HEAD, verify: verify("unsigned") });
    expect(s.state).toBe("fresh");
    expect(s.green).toBe(false);
    expect(s.signedText).toBe("Not signed on this device");
    expect(s.verifyClass).toBe("rp-muted");
    expect(s.bannerTone).toBe("muted");
    expect(s.verifiedPill).toBe("Not verified");
    expect(s.receiptNote).toContain("Run proof signs only the final work task");
  });

  it("does not turn a non-https pull URL into a link and never outputs design-gallery example links", () => {
    const s = proofSummary({
      detail: taskDetail(),
      run: runPage({ pull: { number: 142, branch: "b", commit: HEAD, head: HEAD, url: "javascript:alert(1)", proof: proofOn(HEAD) } }),
      currentHead: HEAD,
    });
    expect(s.pullUrl).toBeNull();
    expect(s.activityHref).toBe("#/crew/activity?task=task-redirect");
    expect(s.checksHref).toBe("#rp-checks");
  });
});
