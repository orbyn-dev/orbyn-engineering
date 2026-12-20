import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { PullDetail } from "../PullDetail";
import { createPullsServer, makePullDetail, signedOutForge } from "../support/fakePullsServer";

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
