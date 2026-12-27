import { Profiler } from "react";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api, ApiFailure } from "../../../api/client";
import { pullsApi } from "../../../api/pulls";
import type { Approval, PullRequestDetail, Thread } from "../../../api/types";
import type { ResolvedForgeIdentity } from "../../../generated/ResolvedForgeIdentity";
import { GitActionDialog } from "../../../features/panels/diff/GitActionDialog";
import { MergeDialog } from "../../../features/pulls/detail/MergeDialog";
import { ApprovalCard } from "../../../features/thread/prompts/ApprovalCard";
import { PLANS } from "../../git/plans";
import { ForgeIdentityBanner } from "./ForgeIdentityBanner";

const READY_IDENTITY: ResolvedForgeIdentity = {
  provider: "github",
  host: "github.com",
  repository: "team/a",
  account: "red",
  rule_scope: "repository",
  rule_target: "team/a",
  rule_label: "repository rule",
  status: "ready",
  available_accounts: ["blue", "red"],
  problem: null,
  origin_id: "origin-1",
};

const BLOCKED_UNAVAILABLE: ResolvedForgeIdentity = {
  ...READY_IDENTITY,
  account: null,
  status: "account_unavailable",
  available_accounts: ["blue"],
  problem: "Pinned account @red is unavailable (logged out or revoked).",
};

const BLOCKED_MISSING: ResolvedForgeIdentity = {
  ...READY_IDENTITY,
  account: null,
  rule_scope: null,
  rule_target: null,
  rule_label: "no rule matched",
  status: "missing_mapping",
  problem: "No GitHub account rule matches github.com/team/a.",
};

const BLOCKED_REMOTE_CHANGED: ResolvedForgeIdentity = {
  ...READY_IDENTITY,
  account: null,
  status: "remote_changed",
  problem: "The repository remote changed since it was last verified.",
};

const THREAD = { id: "t-1", project_id: "p-1", title: "Demo", engine: "codex" } as Thread;

const PULL_DETAIL = {
  pull: { number: 42, base: "main", head: "feat/x", title: "Add identity check" },
  body: "PR body",
  head_sha: "abc123",
  capabilities: ["merge"],
} as unknown as PullRequestDetail;

beforeEach(() => {
  window.location.hash = "";
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("ForgeIdentityBanner", () => {
  it("renders the ready preview line with Verified badge", () => {
    const onBlockedChange = vi.fn();
    render(<ForgeIdentityBanner identity={READY_IDENTITY} onBlockedChange={onBlockedChange} />);

    const banner = screen.getByRole("region", { name: "Pre-write identity preview" });
    expect(banner).toHaveAttribute("data-identity-status", "ready");
    expect(banner).toHaveTextContent("github.com/team/a · @red · repository rule");
    expect(screen.getByText("Verified")).toBeVisible();
    expect(onBlockedChange).toHaveBeenCalledWith(false);
  });

  it.each([
    ["account_unavailable", BLOCKED_UNAVAILABLE, "github.com/team/a · account unavailable"],
    ["missing_mapping", BLOCKED_MISSING, "github.com/team/a · no account mapped"],
    ["remote_changed", BLOCKED_REMOTE_CHANGED, "github.com/team/a · remote changed"],
  ] as const)("renders status-specific blocked alert for %s and navigates on Manage accounts", async (_kind, identity, headline) => {
    const user = userEvent.setup();
    const onBlockedChange = vi.fn();
    const onManageAccounts = vi.fn();
    render(
      <ForgeIdentityBanner
        identity={identity}
        onBlockedChange={onBlockedChange}
        onManageAccounts={onManageAccounts}
      />,
    );

    const alert = screen.getByRole("alert");
    expect(alert).toHaveAttribute("data-identity-status", "blocked");
    expect(alert).toHaveTextContent(headline);
    expect(alert).toHaveTextContent(identity.problem!);
    expect(onBlockedChange).toHaveBeenCalledWith(true);

    await user.click(screen.getByRole("button", { name: "Manage accounts" }));
    expect(onManageAccounts).toHaveBeenCalledOnce();
    expect(window.location.hash).toBe("#/settings/source-control?tab=forges");
  });

  it("fails closed while loading and on fetch error, with Retry recovery", async () => {
    const user = userEvent.setup();
    const onBlockedChange = vi.fn();
    const spy = vi
      .spyOn(api, "projectForgeIdentity")
      .mockRejectedValueOnce(new ApiFailure("bad_gateway", "Service unavailable.", 502))
      .mockResolvedValueOnce(READY_IDENTITY);

    render(<ForgeIdentityBanner projectId="p-1" onBlockedChange={onBlockedChange} />);

    expect(onBlockedChange).toHaveBeenCalledWith(true);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Service unavailable.");
    expect(onBlockedChange).toHaveBeenLastCalledWith(true);

    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("github.com/team/a · @red · repository rule")).toBeVisible();
    expect(onBlockedChange).toHaveBeenLastCalledWith(false);
    expect(spy).toHaveBeenCalledTimes(2);
  });

  it.each([
    { switchBy: "project", stale: READY_IDENTITY, current: BLOCKED_UNAVAILABLE },
    { switchBy: "repository", stale: new ApiFailure("unsupported", "Unsupported.", 422), current: BLOCKED_UNAVAILABLE },
    { switchBy: "repository", stale: new ApiFailure("bad_gateway", "Old failure.", 502), current: READY_IDENTITY },
  ])("keeps the latest write guard after switching $switchBy away and back (case %#)", async ({ switchBy, stale, current }) => {
    const onBlockedChange = vi.fn();
    // Ignore abort like a transport whose reply is already queued.
    let finishFirst!: () => void;
    const first = new Promise<ResolvedForgeIdentity>((resolve, reject) => {
      finishFirst = () => stale instanceof ApiFailure ? reject(stale) : resolve(stale);
    });
    let finishOther!: (identity: ResolvedForgeIdentity) => void;
    const other = new Promise<ResolvedForgeIdentity>((resolve) => { finishOther = resolve; });
    const fetchIdentity = vi.spyOn(api, "projectForgeIdentity")
      .mockReturnValueOnce(first)
      .mockReturnValueOnce(other)
      .mockResolvedValueOnce(current);
    const banner = (projectId: string, repoId: string) => (
      <ForgeIdentityBanner projectId={projectId} repoId={repoId} onBlockedChange={onBlockedChange} />
    );
    const { rerender } = render(banner("p-1", "repo-a"));
    const next = switchBy === "project" ? banner("p-2", "repo-a") : banner("p-1", "repo-b");
    rerender(next);
    rerender(banner("p-1", "repo-a"));
    expect(fetchIdentity.mock.calls.map(([project, repo]) => [project, repo])).toEqual([
      ["p-1", "repo-a"],
      switchBy === "project" ? ["p-2", "repo-a"] : ["p-1", "repo-b"],
      ["p-1", "repo-a"],
    ]);
    const blocked = current.status !== "ready";
    const line = blocked ? BLOCKED_UNAVAILABLE.problem! : "github.com/team/a · @red · repository rule";
    expect(await screen.findByText(line)).toBeVisible();
    await waitFor(() => expect(onBlockedChange).toHaveBeenLastCalledWith(blocked));
    onBlockedChange.mockClear();
    await act(async () => { finishOther(blocked ? READY_IDENTITY : BLOCKED_UNAVAILABLE); });
    await act(async () => { finishFirst(); });
    expect(screen.getByText(line)).toBeVisible();
    expect(onBlockedChange).not.toHaveBeenCalled();
  });

  it("does not block when scoped forge identities are unsupported (e.g. Bitbucket or no origin)", async () => {
    const onBlockedChange = vi.fn();
    vi.spyOn(api, "projectForgeIdentity").mockRejectedValueOnce(
      new ApiFailure("unsupported", "Bitbucket does not support scoped forge identities.", 422),
    );

    const { container } = render(
      <ForgeIdentityBanner projectId="p-1" onBlockedChange={onBlockedChange} />,
    );

    await waitFor(() => expect(onBlockedChange).toHaveBeenLastCalledWith(false));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(container).toBeEmptyDOMElement();
  });

  it("UX-428: synchronously clears stale ready identity and reports blocked on repository switch", async () => {
    const onBlockedChange = vi.fn();
    let resolveRepoB!: (identity: ResolvedForgeIdentity) => void;
    vi.spyOn(api, "projectForgeIdentity")
      .mockResolvedValueOnce(READY_IDENTITY)
      .mockReturnValueOnce(new Promise<ResolvedForgeIdentity>((resolve) => { resolveRepoB = resolve; }));

    const renderedReadyDuringRepoB: boolean[] = [];
    let activeRepo = "repo-a";
    const onRender = () => {
      if (activeRepo === "repo-b") {
        renderedReadyDuringRepoB.push(Boolean(document.querySelector('[data-identity-status="ready"]')));
      }
    };

    const { rerender } = render(
      <Profiler id="banner" onRender={onRender}>
        <ForgeIdentityBanner projectId="p-1" repoId="repo-a" onBlockedChange={onBlockedChange} />
      </Profiler>,
    );
    expect(await screen.findByText("github.com/team/a · @red · repository rule")).toBeVisible();
    await waitFor(() => expect(onBlockedChange).toHaveBeenLastCalledWith(false));
    onBlockedChange.mockClear();

    activeRepo = "repo-b";
    rerender(
      <Profiler id="banner" onRender={onRender}>
        <ForgeIdentityBanner projectId="p-1" repoId="repo-b" onBlockedChange={onBlockedChange} />
      </Profiler>,
    );

    expect(renderedReadyDuringRepoB.length).toBeGreaterThan(0);
    expect(renderedReadyDuringRepoB.every((sawReady) => sawReady === false)).toBe(true);
    expect(screen.getByText("Checking account…")).toBeVisible();
    expect(onBlockedChange).toHaveBeenCalledWith(true);

    await act(async () => { resolveRepoB(BLOCKED_UNAVAILABLE); });
    expect(await screen.findByRole("alert")).toHaveTextContent(BLOCKED_UNAVAILABLE.problem!);
    expect(onBlockedChange).toHaveBeenLastCalledWith(true);
  });
});

describe("GitActionDialog pre-write identity guard", () => {
  const pushPlan = PLANS.find((entry) => entry.label === "Push")!.plan;
  const commitPlan = PLANS.find((entry) => entry.label === "Commit")!.plan;

  it("disables remote push/PR action when identity is blocked, and enables when ready", async () => {
    vi.spyOn(api, "branches").mockResolvedValue([]);
    vi.spyOn(api, "projectForgeIdentity").mockResolvedValue(BLOCKED_UNAVAILABLE);

    const { unmount } = render(<GitActionDialog thread={THREAD} plan={pushPlan} onClose={vi.fn()} />);

    expect(await screen.findByRole("alert")).toHaveTextContent(BLOCKED_UNAVAILABLE.problem!);
    const pushBtn = screen.getByRole("button", { name: pushPlan.title });
    await waitFor(() => expect(pushBtn).toBeDisabled());

    unmount();

    vi.spyOn(api, "projectForgeIdentity").mockResolvedValue(READY_IDENTITY);
    render(<GitActionDialog thread={THREAD} plan={pushPlan} onClose={vi.fn()} />);

    expect(await screen.findByText("github.com/team/a · @red · repository rule")).toBeVisible();
    await waitFor(() => expect(screen.getByRole("button", { name: pushPlan.title })).toBeEnabled());
  });

  it("keeps local commit unblocked without fetching remote forge identity", async () => {
    vi.spyOn(api, "branches").mockResolvedValue([]);
    const spy = vi.spyOn(api, "projectForgeIdentity").mockResolvedValue(BLOCKED_UNAVAILABLE);

    render(<GitActionDialog thread={THREAD} plan={commitPlan} onClose={vi.fn()} />);

    expect(screen.getByRole("button", { name: commitPlan.title })).toBeEnabled();
    expect(spy).not.toHaveBeenCalled();
  });

  it("keeps Push enabled on Bitbucket or origin-less repositories where scoped identities are unsupported", async () => {
    vi.spyOn(api, "branches").mockResolvedValue([]);
    vi.spyOn(api, "projectForgeIdentity").mockRejectedValue(
      new ApiFailure("unsupported", "This repository has no origin remote.", 422),
    );

    render(<GitActionDialog thread={THREAD} plan={pushPlan} onClose={vi.fn()} />);

    await waitFor(() => expect(screen.getByRole("button", { name: pushPlan.title })).toBeEnabled());
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("UX-428: fails closed on initial mount and across repository switch without flashing Push enabled", async () => {
    vi.spyOn(api, "branches").mockResolvedValue([]);
    let resolveRepoA!: (identity: ResolvedForgeIdentity) => void;
    let resolveRepoB!: (identity: ResolvedForgeIdentity) => void;
    vi.spyOn(api, "projectForgeIdentity")
      .mockReturnValueOnce(new Promise<ResolvedForgeIdentity>((resolve) => { resolveRepoA = resolve; }))
      .mockReturnValueOnce(new Promise<ResolvedForgeIdentity>((resolve) => { resolveRepoB = resolve; }));

    const observedPushDisabled: boolean[] = [];
    let captureDisabled = true;
    const onRender = () => {
      if (!captureDisabled) return;
      const btn = screen.queryByRole("button", { name: pushPlan.title }) as HTMLButtonElement | null;
      if (btn) observedPushDisabled.push(btn.disabled);
    };

    const { rerender } = render(
      <Profiler id="dialog" onRender={onRender}>
        <GitActionDialog thread={THREAD} plan={pushPlan} repo={{ id: "repo-a", name: "Repo A" }} onClose={vi.fn()} />
      </Profiler>,
    );

    // Every commit while repo-a is checking must keep Push disabled (never enabled first).
    expect(observedPushDisabled.length).toBeGreaterThan(0);
    expect(observedPushDisabled.every(Boolean)).toBe(true);
    expect(screen.getByRole("button", { name: pushPlan.title })).toBeDisabled();

    captureDisabled = false;
    await act(async () => { resolveRepoA(READY_IDENTITY); });
    await waitFor(() => expect(screen.getByRole("button", { name: pushPlan.title })).toBeEnabled());

    // Switching to repo-b must re-block Push synchronously on the very first commit.
    observedPushDisabled.length = 0;
    captureDisabled = true;
    rerender(
      <Profiler id="dialog" onRender={onRender}>
        <GitActionDialog thread={THREAD} plan={pushPlan} repo={{ id: "repo-b", name: "Repo B" }} onClose={vi.fn()} />
      </Profiler>,
    );
    expect(observedPushDisabled.length).toBeGreaterThan(0);
    expect(observedPushDisabled.every(Boolean)).toBe(true);

    await act(async () => { resolveRepoB(BLOCKED_UNAVAILABLE); });
    expect(screen.getByRole("button", { name: pushPlan.title })).toBeDisabled();
  });

  it("SA-PAN-14: moves focus to Close when transitioning from form to result without stealing external focus", async () => {
    vi.spyOn(api, "branches").mockResolvedValue([]);
    vi.spyOn(api, "gitAction").mockResolvedValue({ notice: null, phases: [{ name: "commit", ok: true, message: null, url: null }] });
    const view = render(<GitActionDialog thread={THREAD} plan={commitPlan} onClose={vi.fn()} />);
    const submit = screen.getByRole("button", { name: commitPlan.title });
    submit.focus();
    submit.click();
    const closeBtn = await screen.findByRole("button", { name: "Close" });
    expect(closeBtn).toHaveFocus();
    view.unmount();

    const outside = document.createElement("button");
    outside.textContent = "Outside";
    document.body.append(outside);
    try {
      let resolveAction!: (value: Awaited<ReturnType<typeof api.gitAction>>) => void;
      vi.spyOn(api, "gitAction").mockReturnValue(new Promise((resolve) => { resolveAction = resolve; }));
      render(<GitActionDialog thread={THREAD} plan={commitPlan} onClose={vi.fn()} />);
      screen.getByRole("button", { name: commitPlan.title }).click();
      outside.focus();
      resolveAction({ notice: null, phases: [{ name: "commit", ok: true, message: null, url: null }] });
      await screen.findByRole("button", { name: "Close" });
      expect(outside).toHaveFocus();
    } finally {
      outside.remove();
    }
  });
});

describe("MergeDialog pre-write identity guard", () => {
  it("disables Merge when forge identity is blocked", async () => {
    vi.spyOn(pullsApi, "creditsSetting").mockResolvedValue(false);
    vi.spyOn(api, "projectForgeIdentity").mockResolvedValue(BLOCKED_MISSING);

    render(
      <MergeDialog
        projectId="p-1"
        detail={PULL_DETAIL}
        initialMethod="squash"
        onClose={vi.fn()}
        onMerged={vi.fn()}
        onStale={vi.fn()}
      />,
    );

    expect(await screen.findByRole("alert")).toHaveTextContent(BLOCKED_MISSING.problem!);
    await waitFor(() => expect(screen.getByRole("button", { name: "Merge" })).toBeDisabled());
  });
});

describe("ApprovalCard pre-write identity guard", () => {
  function makeApproval(forgeIdentity: ResolvedForgeIdentity): Approval {
    return {
      id: "ap-1",
      thread_id: "t-1",
      run_id: "run-1",
      kind: "command",
      summary: "git push origin feat/identity",
      detail: { command: "git push origin feat/identity", forge_identity: forgeIdentity },
      state: "pending",
      created_at: "2026-01-01T00:00:00Z",
      decided_at: null,
    } as unknown as Approval;
  }

  it("disables Allow and Always allow when approval.detail.forge_identity is blocked while keeping Deny enabled", () => {
    render(<ApprovalCard approval={makeApproval(BLOCKED_UNAVAILABLE)} />);

    expect(screen.getByRole("alert")).toHaveTextContent(BLOCKED_UNAVAILABLE.problem!);
    expect(screen.getByRole("button", { name: "Allow" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Always allow this command" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Deny" })).toBeEnabled();
  });

  it("keeps Allow enabled when approval.detail.forge_identity is ready", () => {
    render(<ApprovalCard approval={makeApproval(READY_IDENTITY)} />);

    expect(screen.getByText("github.com/team/a · @red · repository rule")).toBeVisible();
    expect(screen.getByRole("button", { name: "Allow" })).toBeEnabled();
  });
});
