import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createIssuesMock } from "../../../../mock/issues";
import { pullsApi } from "../../../api/pulls";
import type { Thread } from "../../../api/types";
import type { ThreadLinkSuggestion } from "../../../generated/ThreadLinkSuggestion";
import { useConnection } from "../../../product/state/connection";
import { resetLinkSuggestions } from "../../../product/state/linkSuggestions";
import { setIssuesApi } from "../api";
import { resetIssueLinks } from "../model/links";
import { IssuesRow } from "./ThreadIssues";
import { resetIssueWatches } from "../model/watches";

const thread = { id: "thread-1", project_id: "p1" } as Thread;

const issueSuggestion: ThreadLinkSuggestion = {
  kind: "issue",
  target_key: "orbyn-dev/orbyn-engineering#409",
  url: "https://github.com/orbyn-dev/orbyn-engineering/issues/409",
  title: "Project icon picker is not reachable by keyboard",
  created_at: "2026-12-13T00:00:00Z",
};

beforeEach(() => {
  resetIssueLinks();
  resetIssueWatches();
  resetLinkSuggestions();
  useConnection.setState({ offline: false, serviceDown: false });
});

afterEach(() => {
  setIssuesApi(null);
  vi.restoreAllMocks();
});

describe("IssuesRow watches and link suggestions", () => {
  it("toggles Watch / Watching on a linked issue", async () => {
    const user = userEvent.setup();
    const mock = createIssuesMock();
    setIssuesApi(mock);
    vi.spyOn(pullsApi, "linkSuggestions").mockResolvedValue([]);

    render(<IssuesRow thread={thread} />);

    const watchBtn = await screen.findByRole("button", { name: "Watch #412" });
    expect(watchBtn).toHaveAttribute("aria-pressed", "false");
    expect(watchBtn).toHaveTextContent("Watch");

    await user.click(watchBtn);

    const watchingBtn = await screen.findByRole("button", { name: "Stop watching #412" });
    expect(watchingBtn).toHaveAttribute("aria-pressed", "true");
    expect(watchingBtn).toHaveTextContent("Watching");
    expect(mock.writes).toEqual(["watch:thread-1:412"]);

    await user.click(watchingBtn);

    await waitFor(() => expect(screen.getByRole("button", { name: "Watch #412" })).toHaveAttribute("aria-pressed", "false"));
    expect(mock.writes).toEqual(["watch:thread-1:412", "unwatch:thread-1:412"]);
  });

  it("shows active Watching state when the thread already watches the issue", async () => {
    const mock = createIssuesMock({
      watches: {
        "thread-1": [
          {
            thread_id: "thread-1",
            tracker: "github",
            scope: "orbyn-dev/orbyn-engineering",
            key: "412",
            last_state: "open",
            last_comment_count: 2,
            last_checked_at: "2026-12-13T00:00:00Z",
            failures: 0,
            comment_wakes: 0,
            created_at: "2026-12-13T00:00:00Z",
          },
        ],
      },
    });
    setIssuesApi(mock);
    vi.spyOn(pullsApi, "linkSuggestions").mockResolvedValue([]);

    render(<IssuesRow thread={thread} />);

    const watchingBtn = await screen.findByRole("button", { name: "Stop watching #412" });
    expect(watchingBtn).toHaveAttribute("aria-pressed", "true");
    expect(watchingBtn).toHaveTextContent("Watching");
  });

  it("links a suggested issue and refreshes links and suggestions", async () => {
    const user = userEvent.setup();
    const mock = createIssuesMock();
    setIssuesApi(mock);
    let suggestions: ThreadLinkSuggestion[] = [issueSuggestion];
    vi.spyOn(pullsApi, "linkSuggestions").mockImplementation(async () => suggestions);

    render(<IssuesRow thread={thread} />);

    const chip = await screen.findByRole("button", { name: "Link #409?" });
    suggestions = [];
    await user.click(chip);

    await waitFor(() => expect(mock.writes).toContain("link:thread-1:409"));
    expect(await screen.findByRole("button", { name: /#409 Project icon picker/ })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Link #409?" })).not.toBeInTheDocument();
  });

  it("dismisses a suggested issue", async () => {
    const user = userEvent.setup();
    setIssuesApi(createIssuesMock());
    vi.spyOn(pullsApi, "linkSuggestions").mockResolvedValue([issueSuggestion]);
    const dismissSpy = vi.spyOn(pullsApi, "dismissLinkSuggestion").mockResolvedValue(undefined);

    render(<IssuesRow thread={thread} />);

    const dismissBtn = await screen.findByRole("button", { name: "Dismiss suggestion #409" });
    await user.click(dismissBtn);

    await waitFor(() => expect(dismissSpy).toHaveBeenCalledWith("thread-1", {
      kind: "issue",
      target_key: "orbyn-dev/orbyn-engineering#409",
    }));
    expect(screen.queryByRole("button", { name: "Dismiss suggestion #409" })).not.toBeInTheDocument();
  });

  it("preserves concurrent watch updates when another issue watch fails", async () => {
    const user = userEvent.setup();
    const mock = createIssuesMock({
      links: {
        "thread-1": [
          {
            tracker: "github",
            scope: "orbyn-dev/orbyn-engineering",
            key: "412",
            display_key: "#412",
            title: "Login sends people back to /home",
            state: { category: "open", name: "Open" },
            labels: [],
          },
          {
            tracker: "github",
            scope: "orbyn-dev/orbyn-engineering",
            key: "377",
            display_key: "#377",
            title: "Second linked issue",
            state: { category: "open", name: "Open" },
            labels: [],
          },
        ],
      },
    });
    let rejectFirst!: (reason: Error) => void;
    const realWatch = mock.watchIssue.bind(mock);
    mock.watchIssue = (id, ref) => {
      if (ref.key === "412") {
        return new Promise((_resolve, reject) => { rejectFirst = reject; });
      }
      return realWatch(id, ref);
    };
    setIssuesApi(mock);
    vi.spyOn(pullsApi, "linkSuggestions").mockResolvedValue([]);

    render(<IssuesRow thread={thread} />);

    const watchFirst = await screen.findByRole("button", { name: "Watch #412" });
    const watchSecond = await screen.findByRole("button", { name: "Watch #377" });

    await user.click(watchFirst);
    await user.click(watchSecond);
    await screen.findByRole("button", { name: "Stop watching #377" });

    rejectFirst(new Error("network failed"));

    await screen.findByRole("button", { name: "Watch #412" });
    expect(screen.getByRole("button", { name: "Stop watching #377" })).toHaveAttribute("aria-pressed", "true");
  });

  it("propagates watch load failures and records error without infinite retries", async () => {
    const { ApiFailure } = await import("../../../api/client");
    const mock = createIssuesMock({ links: {} });
    const listSpy = vi.spyOn(mock, "listIssueWatches").mockRejectedValue(new ApiFailure("unavailable", "watch read failed", 503));
    setIssuesApi(mock);
    const { loadIssueWatches, useThreadIssueWatches } = await import("../model/watches");
    const { renderHook } = await import("@testing-library/react");

    await expect(loadIssueWatches("thread-err", 1)).rejects.toThrow("watch read failed");

    const { result } = renderHook(() => useThreadIssueWatches("thread-err-hook"));
    await waitFor(() => expect(result.current.error?.message).toBe("watch read failed"));
    expect(result.current.watches).toEqual([]);
    // Only one read per hook version (readFrom updated so useEffect does not loop).
    expect(listSpy.mock.calls.filter(([id]) => id === "thread-err-hook")).toHaveLength(1);
  });
});
