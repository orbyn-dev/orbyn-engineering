import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { PullDetail } from "../PullDetail";
import { createPullsServer, githubForge, makePullDetail, signedOutForge } from "../support/fakePullsServer";

afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.restoreAllMocks();
});

it.each(["extras", "viewer", "other", "changed", "failed", "signed-out", "different-project", "gitlab"] as const)(
  "keeps only matching review geometry after an interrupted read (%s)", async (scenario) => {
    vi.useFakeTimers();
    const server = createPullsServer();
    const name = scenario === "other" ? "sam" : "me";
    const open = async (number: number, projectId = "p") => {
      server.detail = scenario === "gitlab" && number === 41
        ? makePullDetail({ number, url: "https://github-mirror.example.test/o/r/merge_requests/41" }, { forge: "gitlab", reviewers: [name] })
        : makePullDetail({ number }, { reviewers: [name] });
      server.details = { details: [{ project_id: projectId, number, requested_reviewers: [{ name, kind: "user" }] }], paused: [] };
      render(<PullDetail layout="page" projectId={projectId} number={number} />);
      await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
      await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    };
    const hold = () => scenario === "extras"
      ? server.defer("POST", "/api/pulls/details", { once: true })
      : server.defer("GET", "/api/forges", { once: true });
    if (scenario === "signed-out") {
      await open(43);
      expect(screen.getByText("Your review is requested")).toBeVisible();
      cleanup();
    }
    const first = hold();
    await open(41);
    if (scenario === "signed-out") expect(document.querySelector(".pulls-banner")).toHaveTextContent("Checking for updates…");
    cleanup();
    if (scenario === "signed-out") server.forges = [signedOutForge()];
    await open(42, scenario === "different-project" ? "elsewhere" : "p");
    cleanup();
    const revisit = hold();
    const fresh = server.defer("GET", "/api/projects/p/pulls/41", { once: true });
    await open(41);
    const banner = () => document.querySelector(".pulls-banner");
    const matching = !["other", "signed-out", "different-project", "gitlab"].includes(scenario);
    expect(Boolean(banner())).toBe(matching);
    const response = scenario === "changed" ? { ...server.detail, head_sha: "new", reviewers: [] } : server.detail;
    if (scenario === "changed") server.details = { details: [], paused: [] };
    await act(async () => fresh.resolveJson(response));
    await act(async () => first.resolveJson(scenario === "extras" ? server.details : server.forges));
    expect(Boolean(banner())).toBe(matching && scenario !== "changed");
    expect(screen.queryByText("Your review is requested")).toBeNull();
    expect(screen.queryByRole("button", { name: "Approve" })).toBeNull();
    if (scenario === "gitlab") server.forges = [signedOutForge()];
    if (scenario === "failed") await act(async () => revisit.fail(503, "unavailable", "Timeout"));
    else await act(async () => revisit.resolveJson(scenario === "extras" ? server.details : server.forges));
    if (scenario === "extras" || scenario === "viewer" || scenario === "different-project") {
      expect(screen.getByText("Your review is requested")).toBeVisible();
      expect(screen.getByRole("button", { name: "Approve" })).toBeEnabled();
    } else expect(banner()).toBeNull();
  },
);

it("reserves the banner when a revisited PR with a stale negative hint now requests the known viewer", async () => {
  vi.useFakeTimers();
  const server = createPullsServer();
  const flush = async () => {
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
  };
  server.detail = makePullDetail({ number: 51 }, { reviewers: [] });
  server.details = { details: [{ project_id: "p", number: 51, comment_count: 3, requested_reviewers: [] }], paused: [] };
  render(<PullDetail layout="page" projectId="p" number={51} />);
  await flush();
  expect(document.querySelector(".pulls-banner")).toBeNull();
  cleanup();

  const updated = makePullDetail({ number: 51 }, { reviewers: ["me"] });
  server.detail = updated;
  server.details = {
    details: [{ project_id: "p", number: 51, comment_count: 3, requested_reviewers: [{ name: "me", kind: "user" }] }],
    paused: [],
  };
  const fresh = server.defer("GET", "/api/projects/p/pulls/51", { once: true });
  const extras = server.defer("POST", "/api/pulls/details", { once: true });
  const forges = server.defer("GET", "/api/forges", { once: true });
  render(<PullDetail layout="page" projectId="p" number={51} />);
  await flush();
  await act(async () => fresh.resolveJson(updated));
  await flush();
  const banner = () => document.querySelector(".pulls-banner");
  expect(banner()).toHaveTextContent("Checking for updates…");
  expect(banner()?.querySelector("button")).toBeNull();
  expect(screen.queryByText("Your review is requested")).toBeNull();
  await act(async () => extras.resolveJson(server.details));
  await flush();
  expect(banner()).toHaveTextContent("Checking for updates…");
  expect(banner()?.querySelector("button")).toBeNull();
  await act(async () => forges.resolveJson(server.forges));
  await flush();
  expect(screen.getByText("Your review is requested")).toBeVisible();
  expect(screen.getByRole("button", { name: "Approve" })).toBeEnabled();
});

it.each(["match", "approved", "other-viewer", "signed-out", "failed", "gitlab", "different-project"] as const)(
  "reserves the own-PR banner only for a known GitHub viewer while forges loads (%s)", async (scenario) => {
    vi.useFakeTimers();
    const server = createPullsServer();
    const flush = async () => {
      await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
      await act(async () => void (await vi.advanceTimersByTimeAsync(0)));
    };
    const ownDetail = scenario === "gitlab"
      ? makePullDetail({ number: 61, author: "me", url: "https://gitlab.example.test/o/r/merge_requests/61" }, { forge: "gitlab" })
      : scenario === "approved"
        ? makePullDetail({ number: 61, author: "ME", review_state: "approved", checks_state: "pass" }, { mergeable: "mergeable" })
        : makePullDetail({ number: 61, author: "ME" });
    server.detail = makePullDetail({ number: 60 });
    render(<PullDetail layout="page" projectId={scenario === "different-project" ? "elsewhere" : "p"} number={60} />);
    await flush();
    cleanup();

    if (scenario === "signed-out") {
      server.forges = [signedOutForge()];
      render(<PullDetail layout="page" projectId="p" number={60} />);
      await flush();
      cleanup();
    }

    if (scenario !== "different-project") {
      server.detail = ownDetail;
      render(<PullDetail layout="page" projectId="p" number={61} />);
      await flush();
      cleanup();
    }

    server.detail = ownDetail;
    const fresh = server.defer("GET", "/api/projects/p/pulls/61", { once: true });
    const forges = server.defer("GET", "/api/forges", { once: true });
    render(<PullDetail layout="page" projectId="p" number={61} />);
    await flush();
    const banner = () => document.querySelector(".pulls-banner");
    const shouldReserve = scenario === "match" || scenario === "approved" || scenario === "other-viewer" || scenario === "failed";
    if (scenario !== "different-project") {
      expect(Boolean(banner())).toBe(shouldReserve);
      if (shouldReserve) {
        expect(banner()).toHaveTextContent("Checking for updates…");
        expect(banner()?.querySelector("button")).toBeNull();
        expect(banner()?.querySelector(".pulls-banner-end [aria-hidden]")).not.toBeNull();
      }
      expect(screen.queryByText(/Approved\./)).toBeNull();
      expect(screen.queryByText("You opened this pull request.")).toBeNull();
    }
    await act(async () => fresh.resolveJson(ownDetail));
    await flush();
    expect(Boolean(banner())).toBe(shouldReserve);
    if (shouldReserve) {
      expect(banner()).toHaveTextContent("Checking for updates…");
      expect(banner()?.querySelector("button")).toBeNull();
      expect(banner()?.querySelector(".pulls-banner-end [aria-hidden]")).not.toBeNull();
    }
    expect(screen.queryByText(/Approved\./)).toBeNull();
    expect(screen.queryByText("You opened this pull request.")).toBeNull();

    if (scenario === "failed") {
      await act(async () => forges.fail(503, "unavailable", "Timeout"));
    } else if (scenario === "other-viewer") {
      await act(async () => forges.resolveJson([githubForge({ viewer: "sam", accounts: ["sam"] })]));
    } else {
      await act(async () => forges.resolveJson(server.forges));
    }
    await flush();
    if (scenario === "match" || scenario === "approved" || scenario === "different-project" || scenario === "gitlab") {
      expect(screen.getByText("You opened this pull request.")).toBeVisible();
    } else {
      expect(banner()).toBeNull();
    }
  },
);
