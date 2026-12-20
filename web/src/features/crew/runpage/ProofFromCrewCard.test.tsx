import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useConnection } from "../../../product/state/connection";
import { useUi } from "../../../product/state/ui";
import { setViewportWidth } from "../../../test-support";
import { useWrites } from "../writes/store";
import { HOSTILE, runPage, taskDetail } from "./fixture";
import { ProofFromCrewCard } from "./ProofFromCrewCard";

const answer = (body: unknown, status = 200) =>
  new Response(JSON.stringify(body), { status });

const PROOF_HEAD = `a41c9e2${"0".repeat(33)}`;
const NOW_HEAD = `e7d03bb${"1".repeat(33)}`;

function mockRoutes(options: {
  detail?: unknown;
  detailStatus?: number;
  run?: unknown;
  runStatus?: number;
  verify?: (url: string, init?: RequestInit) => Response | Promise<Response>;
  proveHead?: (url: string, init?: RequestInit) => Response | Promise<Response>;
} = {}) {
  const fetchMock = vi.fn(async (input: unknown, init?: RequestInit) => {
    const url = String(input);
    if (init?.method === "POST" && url.includes("/verify")) {
      return options.verify
        ? options.verify(url, init)
        : answer({ status: "verified", signed_at: "2026-11-07T14:58:00Z" });
    }
    if (init?.method === "POST" && url.endsWith("/prove-head")) {
      return options.proveHead
        ? options.proveHead(url, init)
        : answer({ task: "task-redirect", pull: 142, head: NOW_HEAD, total: 2, ran: 2, passed: 2, refused: 0, skipped: 0, gate: "pass" });
    }
    if (url.endsWith("/run")) {
      return answer(options.run ?? runPage({
        checks: [
          { label: "pnpm lint", outcome: "pass", exit_code: 0, duration_ms: 4000, proves: "Style.", commit: PROOF_HEAD },
          { label: "pnpm test auth", outcome: "pass", exit_code: 0, duration_ms: 22000, proves: "Auth.", commit: PROOF_HEAD },
        ],
        not_verified: [
          "The mobile app’s redirect: no check covers it.",
          "Manual staging deploy.",
        ],
        commit: PROOF_HEAD,
        pull: { number: 142, branch: "crew/task-redirect", commit: PROOF_HEAD, head: PROOF_HEAD },
      }), options.runStatus ?? 200);
    }
    return answer(options.detail ?? taskDetail({
      lanes: [
        { lane: "Correctness", group: "code", task: "l1", round: 2, state: "passed", engine: "codex", model: "GPT-5.5", findings: 0, confirmed: 0, unconfirmed: 0, same_engine: false },
        { lane: "security", group: "security", task: "l2", round: 2, state: "passed", engine: "opencode", model: "DeepSeek V4", findings: 1, confirmed: 1, unconfirmed: 0, same_engine: false },
      ],
    }), options.detailStatus ?? 200);
  });
  vi.stubGlobal("fetch", fetchMock);
  return fetchMock;
}

beforeEach(() => {
  useConnection.setState({ crewPreview: true, remote: false });
  useUi.setState({ toasts: [] });
  useWrites.setState({ ops: {} });
});

afterEach(() => {
  useConnection.setState({ crewPreview: false });
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("ProofFromCrewCard (orbyn-designs#892)", () => {
  it("renders nothing and makes zero requests when Crew Preview is off", () => {
    useConnection.setState({ crewPreview: false });
    const fetchMock = mockRoutes();
    const { container } = render(
      <ProofFromCrewCard taskId="task-redirect" runResolved currentHead={PROOF_HEAD} onOpenRun={vi.fn()} />,
    );
    expect(container).toBeEmptyDOMElement();
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("proof-none: renders quiet No proof from Crew card once run-link resolves with no task", () => {
    const fetchMock = mockRoutes();
    const { rerender } = render(
      <ProofFromCrewCard taskId={null} runResolved={false} currentHead={PROOF_HEAD} onOpenRun={vi.fn()} />,
    );
    expect(screen.queryByText("No proof from Crew")).toBeNull();

    rerender(<ProofFromCrewCard taskId={null} runResolved currentHead={PROOF_HEAD} onOpenRun={vi.fn()} />);
    expect(screen.getByRole("heading", { name: "No proof from Crew" })).toBeVisible();
    expect(
      screen.getByText("This pull request wasn't made by a crew, so there is nothing to verify here. You can still run Crew's checks on it."),
    ).toBeVisible();
    expect(fetchMock).not.toHaveBeenCalled();
  });

  it("proof-pr: summarizes checks, commit SHA, reviewer lanes + vendors, findings, expandable not-verified list, and footer", async () => {
    mockRoutes();
    const user = userEvent.setup();
    const onOpenRun = vi.fn();
    render(
      <ProofFromCrewCard taskId="task-redirect" runResolved currentHead={PROOF_HEAD} onOpenRun={onOpenRun} />,
    );

    expect(await screen.findByText("2 of 2 passed on a41c9e2")).toBeVisible();
    expect(await screen.findByText("2 lanes · 2 vendors (codex, opencode)")).toBeVisible();
    expect(screen.getByRole("heading", { name: "Proof from Crew" })).toBeVisible();
    expect(screen.getByText("Preview")).toBeVisible();
    expect(screen.getByText(/Run by Orbyn's code/)).toBeVisible();
    expect(screen.getByText("1 confirmed · 1 fixed · 0 open")).toBeVisible();
    expect(screen.getByText("2 things were not verified")).toBeVisible();
    expect(screen.queryByText("Manual staging deploy.")).toBeNull();

    await user.click(screen.getByRole("button", { name: "Show" }));
    expect(screen.getByText("The mobile app’s redirect: no check covers it.")).toBeVisible();
    expect(screen.getByText("Manual staging deploy.")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Hide" }));
    expect(screen.queryByText("Manual staging deploy.")).toBeNull();

    await user.click(screen.getByRole("button", { name: "Open the full report" }));
    expect(onOpenRun).toHaveBeenCalledTimes(1);

    expect(screen.getByText("This is a summary of what Crew checked, not a review.")).toBeVisible();
    expect(screen.getByText("Workers run as you, with your machine's permissions.")).toBeVisible();
  });

  it("proof-verify: verifies signature on click (verified, unsigned, and 404)", async () => {
    const user = userEvent.setup();
    let mode: "verified" | "unsigned" | "404" = "verified";
    mockRoutes({
      verify: () =>
        mode === "404"
          ? answer({ code: "not_found", message: "No signature." }, 404)
          : mode === "unsigned"
            ? answer({ status: "unsigned", signed_at: null })
            : answer({ status: "verified", signed_at: "2026-11-07T14:58:00Z" }),
    });
    render(
      <ProofFromCrewCard taskId="task-redirect" runResolved currentHead={PROOF_HEAD} onOpenRun={vi.fn()} />,
    );
    await screen.findByText("2 of 2 passed on a41c9e2");
    await screen.findByText("2 lanes · 2 vendors (codex, opencode)");

    await user.click(screen.getByRole("button", { name: "Verify" }));
    const ok = await screen.findByText("Verified · signed at 2026-11-07 14:58 UTC");
    expect(ok).toHaveClass("rp-verify-ok");
    expect(screen.getByText("Verified", { selector: ".rp-pr-pill-ok" })).toBeVisible();

    mode = "unsigned";
    await user.click(screen.getByRole("button", { name: "Verify" }));
    expect(await screen.findByText("Not signed on this device")).toHaveClass("rp-muted");

    mode = "404";
    await user.click(screen.getByRole("button", { name: "Verify" }));
    expect(await screen.findByText("Not signed on this device")).toHaveClass("rp-muted");
  });

  it("proof-failed-verify: hides claims on mismatch, shows red error surface and Check again, and recovers when retry succeeds", async () => {
    const user = userEvent.setup();
    let mismatch = true;
    mockRoutes({
      verify: () =>
        mismatch
          ? answer({ status: "mismatch", signed_at: null })
          : answer({ status: "verified", signed_at: "2026-11-07T14:58:00Z" }),
    });
    const { container } = render(
      <ProofFromCrewCard taskId="task-redirect" runResolved currentHead={PROOF_HEAD} onOpenRun={vi.fn()} />,
    );
    await screen.findByText("2 of 2 passed on a41c9e2");
    await screen.findByText("2 lanes · 2 vendors (codex, opencode)");

    await user.click(screen.getByRole("button", { name: "Verify" }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Proof does not match");
    expect(alert).toHaveTextContent(
      "The signature doesn't match the statement. The attestation may have been changed after it was made, or it was signed by a key this device doesn't know.",
    );
    expect(container.querySelector(".rp-pr-card")).toHaveClass("rp-pr-card-bad");
    // Claims must be hidden on mismatch.
    expect(screen.queryByText("2 of 2 passed on a41c9e2")).toBeNull();
    expect(screen.queryByText("2 lanes · 2 vendors (codex, opencode)")).toBeNull();
    expect(screen.queryByText("1 confirmed · 1 fixed · 0 open")).toBeNull();
    expect(screen.queryByText("2 things were not verified")).toBeNull();

    mismatch = false;
    await user.click(screen.getByRole("button", { name: "Check again" }));
    expect(await screen.findByText("Verified · signed at 2026-11-07 14:58 UTC")).toBeVisible();
    expect(screen.getByText("2 of 2 passed on a41c9e2")).toBeVisible();
  });

  it("proof-failed-verify: shows Couldn't verify and hides claims when verify returns an HTTP error", async () => {
    const user = userEvent.setup();
    mockRoutes({
      verify: () => answer({ code: "internal", message: "Keyring locked." }, 500),
    });
    render(
      <ProofFromCrewCard taskId="task-redirect" runResolved currentHead={PROOF_HEAD} onOpenRun={vi.fn()} />,
    );
    await screen.findByText("2 of 2 passed on a41c9e2");
    await screen.findByText("2 lanes · 2 vendors (codex, opencode)");

    await user.click(screen.getByRole("button", { name: "Verify" }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Couldn't verify");
    expect(alert).toHaveTextContent("Keyring locked.");
    expect(screen.queryByText("2 of 2 passed on a41c9e2")).toBeNull();
    expect(screen.getByRole("button", { name: "Check again" })).toBeEnabled();
  });

  it("proof-same-engine: notes Same engine as author and high-risk security warning", async () => {
    mockRoutes({
      detail: taskDetail({
        same_engine_security_high: true,
        lanes: [
          { lane: "security", group: "security", task: "l1", round: 1, state: "passed", engine: "claude", model: "Opus 5.5", findings: 0, confirmed: 0, unconfirmed: 0, same_engine: true },
        ],
      }),
    });
    render(
      <ProofFromCrewCard taskId="task-redirect" runResolved currentHead={PROOF_HEAD} onOpenRun={vi.fn()} />,
    );

    await screen.findByText("1 lane · 1 vendor (claude)");
    await screen.findByText(/a41c9e2|No check results recorded/);
    expect(screen.getByText("Same engine as author", { selector: ".rp-pr-pill-warn" })).toBeVisible();
    expect(screen.getByText(/Same-engine Security review raises this task to High risk\./)).toBeVisible();
  });

  it("proof-stale: shows amber Stale badge and Check <nowShort> action that refreshes run on proof", async () => {
    const user = userEvent.setup();
    let proved = false;
    mockRoutes({
      run: () =>
        runPage({
          commit: PROOF_HEAD,
          pull: {
            number: 142,
            branch: "crew/task-redirect",
            commit: PROOF_HEAD,
            head: PROOF_HEAD,
            proof: proved
              ? {
                  head: NOW_HEAD,
                  outcome: "passed",
                  at: "2026-11-07T15:10:00Z",
                  checks: [
                    { label: "pnpm lint", outcome: "pass", exit_code: 0, duration_ms: 3000, proves: "Style.", commit: NOW_HEAD.slice(0, 7) },
                  ],
                }
              : null,
          },
        }),
      proveHead: () => {
        proved = true;
        return answer({ task: "task-redirect", pull: 142, head: NOW_HEAD, total: 1, ran: 1, passed: 1, refused: 0, skipped: 0, gate: "pass" });
      },
    });
    // Override run handler to evaluate dynamic `proved`
    const baseFetch = vi.mocked(globalThis.fetch);
    baseFetch.mockImplementation(async (input: unknown, init?: RequestInit) => {
      const url = String(input);
      if (init?.method === "POST" && url.endsWith("/prove-head")) {
        proved = true;
        return answer({ task: "task-redirect", pull: 142, head: NOW_HEAD, total: 1, ran: 1, passed: 1, refused: 0, skipped: 0, gate: "pass" });
      }
      if (url.endsWith("/run")) {
        return answer(
          runPage({
            commit: PROOF_HEAD,
            pull: {
              number: 142,
              branch: "crew/task-redirect",
              commit: PROOF_HEAD,
              head: PROOF_HEAD,
              proof: proved
                ? {
                    head: NOW_HEAD,
                    outcome: "passed",
                    at: "2026-11-07T15:10:00Z",
                    checks: [
                      { label: "pnpm lint", outcome: "pass", exit_code: 0, duration_ms: 3000, proves: "Style.", commit: NOW_HEAD.slice(0, 7) },
                    ],
                  }
                : null,
            },
          }),
        );
      }
      return answer(taskDetail());
    });

    render(
      <ProofFromCrewCard taskId="task-redirect" runResolved currentHead={NOW_HEAD} onOpenRun={vi.fn()} />,
    );

    expect(await screen.findByText("Stale", { selector: ".rp-pr-pill-warn" })).toBeVisible();
    expect(
      screen.getByText("New commits since this run: proof covers a41c9e2; pull request is now at e7d03bb."),
    ).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Check e7d03bb" }));
    expect(
      await screen.findByRole("heading", { name: "Run the checks on the pull request’s latest commit?" }),
    ).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Run the checks" }));

    await waitFor(() => expect(screen.queryByText("Stale")).toBeNull());
    expect(screen.getByText("1 of 1 passed on e7d03bb")).toBeVisible();
  });

  it("retires a confirmation when the pull request head moves on", async () => {
    const user = userEvent.setup();
    const fetchMock = mockRoutes();
    const card = (head: string) => <ProofFromCrewCard taskId="task-redirect" runResolved currentHead={head} onOpenRun={vi.fn()} />;
    const view = render(card(NOW_HEAD));
    await user.click(await screen.findByRole("button", { name: "Check e7d03bb" }));
    expect(await screen.findByRole("button", { name: "Run the checks" })).toBeVisible();
    view.rerender(card(PROOF_HEAD));
    expect(screen.queryByRole("button", { name: "Run the checks" })).toBeNull();
    view.rerender(card(NOW_HEAD));
    expect(screen.queryByRole("button", { name: "Run the checks" })).toBeNull();
    expect(fetchMock.mock.calls.filter(([url]) => String(url).endsWith("/prove-head"))).toHaveLength(0);
  });

  it("sanitizes hostile text and degrades gracefully on minimal/partial responses", async () => {
    const user = userEvent.setup();
    mockRoutes({
      detail: {
        ...taskDetail({
          lanes: [
            { lane: "code", group: "code", task: "l1", round: 1, state: "passed", engine: `${HOSTILE} /Users/alice/secret`, model: "m", findings: 0, confirmed: 0, unconfirmed: 0 },
          ],
        }),
      },
      run: runPage({
        not_verified: [`${HOSTILE} token=ghp_12345678901234567890123456 /Users/alice/repo/file.ts`],
      }),
    });
    const { container, rerender } = render(
      <ProofFromCrewCard taskId="task-redirect" runResolved currentHead={PROOF_HEAD} onOpenRun={vi.fn()} />,
    );
    await screen.findByRole("button", { name: "Show" });
    await user.click(screen.getByRole("button", { name: "Show" }));

    expect(container.querySelector("script")).toBeNull();
    expect(container.querySelector("img")).toBeNull();
    expect(container.textContent).not.toContain("ghp_12345678901234567890123456");
    expect(container.textContent).not.toContain("/Users/alice");
    expect(container.textContent).toContain("[hidden]");
    expect(container.textContent).toContain("[path hidden]");

    // Partial stub like `{ task: "task-redirect" }` must never throw.
    vi.stubGlobal("fetch", vi.fn(() => Promise.resolve(answer({ task: "task-partial" }))));
    rerender(
      <ProofFromCrewCard taskId="task-partial" runResolved currentHead={PROOF_HEAD} onOpenRun={vi.fn()} />,
    );
    expect(await screen.findByText("No check results recorded")).toBeVisible();
    expect(screen.getByText("No reviewer lanes recorded")).toBeVisible();
    expect(screen.getByText("No findings")).toBeVisible();
  });

  it("aborts and ignores in-flight verify when switching tasks or unmounting", async () => {
    const user = userEvent.setup();
    let resolveVerify: (res: Response) => void = () => {};
    let verifySignal: AbortSignal | undefined;
    mockRoutes({
      verify: (_url, init) => {
        verifySignal = init?.signal ?? undefined;
        return new Promise<Response>((resolve) => {
          resolveVerify = resolve;
        });
      },
    });
    const { rerender, unmount } = render(
      <ProofFromCrewCard taskId="task-a" runResolved currentHead={PROOF_HEAD} onOpenRun={vi.fn()} />,
    );
    await screen.findByText("2 of 2 passed on a41c9e2");
    await screen.findByText("2 lanes · 2 vendors (codex, opencode)");

    await user.click(screen.getByRole("button", { name: "Verify" }));
    expect(verifySignal?.aborted).toBe(false);

    rerender(
      <ProofFromCrewCard taskId="task-b" runResolved currentHead={PROOF_HEAD} onOpenRun={vi.fn()} />,
    );
    expect(verifySignal?.aborted).toBe(true);
    await act(async () => {
      resolveVerify(answer({ status: "verified", signed_at: "2026-11-07T14:58:00Z" }));
      await Promise.resolve();
    });
    expect(screen.queryByText(/Verified · signed at/)).toBeNull();

    // Also aborts on unmount.
    await user.click(await screen.findByRole("button", { name: "Verify" }));
    const secondSignal = verifySignal;
    expect(secondSignal?.aborted).toBe(false);
    unmount();
    expect(secondSignal?.aborted).toBe(true);
  });

  it("stacks cleanly at 640 px and declares narrow stacking rules in runpage.css", async () => {
    const priorWidth = window.innerWidth;
    setViewportWidth(640);
    try {
      mockRoutes();
      const { container } = render(
        <ProofFromCrewCard taskId="task-redirect" runResolved currentHead={PROOF_HEAD} onOpenRun={vi.fn()} />,
      );
      await screen.findByText("2 of 2 passed on a41c9e2");
    await screen.findByText("2 lanes · 2 vendors (codex, opencode)");
      const card = container.querySelector(".rp-pr-card") as HTMLElement;
      expect(within(card).getByRole("heading", { name: "Proof from Crew" })).toBeVisible();
      const css = readFileSync(join(process.cwd(), "src/features/crew/runpage/runpage.css"), "utf8");
      expect(css).toMatch(/@media\s*\(max-width:\s*640px\)\s*\{[^}]*\.rp-pr-row\s*\{\s*grid-template-columns:\s*1fr/);
    } finally {
      setViewportWidth(priorWidth);
    }
  });
});
