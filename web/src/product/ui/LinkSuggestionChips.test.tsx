import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { pullsApi } from "../../api/pulls";
import type { PullRequest, Thread } from "../../api/types";
import type { ThreadLinkSuggestion } from "../../generated/ThreadLinkSuggestion";
import { useConnection } from "../state/connection";
import { resetLinkSuggestions } from "../state/linkSuggestions";
import { useThreadPulls } from "../../features/pulls";
import { PullsRow } from "../../features/thread/header/PullChip";
import { LinkSuggestionChips } from "./LinkSuggestionChips";

const thread = { id: "t-sugg", project_id: "p1" } as Thread;

const pullSuggestion: ThreadLinkSuggestion = {
  kind: "pull",
  target_key: "orbyn-dev/orbyn-engineering#3258",
  url: "https://github.com/orbyn-dev/orbyn-engineering/pull/3258",
  title: "feat: link suggestions",
  created_at: "2026-12-13T00:00:00Z",
};

const pull = (number: number): PullRequest => ({
  number,
  title: `Pull ${number}`,
  url: `https://github.com/orbyn-dev/orbyn-engineering/pull/${number}`,
  state: "open",
  head: `feat/${number}`,
  base: "main",
  author: "ada",
  draft: false,
  updated_at: null,
  labels: [],
  review_state: null,
  checks_state: "pass",
  checks: { total: 1, passing: 1, failing: 0, running: 0, failing_names: [] },
});

beforeEach(() => {
  resetLinkSuggestions();
  useThreadPulls.setState({ byThread: {} });
  useConnection.setState({ offline: false, serviceDown: false });
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("LinkSuggestionChips", () => {
  it("renders chips, prevents duplicate link clicks, and calls onDismiss", async () => {
    const user = userEvent.setup();
    let resolveLink!: () => void;
    const onLink = vi.fn(() => new Promise<void>((resolve) => { resolveLink = resolve; }));
    const onDismiss = vi.fn();

    render(<LinkSuggestionChips suggestions={[pullSuggestion]} onLink={onLink} onDismiss={onDismiss} />);

    const linkBtn = screen.getByRole("button", { name: "Link #3258?" });
    await user.dblClick(linkBtn);
    expect(onLink).toHaveBeenCalledTimes(1);
    expect(onLink).toHaveBeenCalledWith(pullSuggestion);
    resolveLink();

    await waitFor(() => expect(linkBtn).not.toBeDisabled());
    await user.click(screen.getByRole("button", { name: "Dismiss suggestion #3258" }));
    expect(onDismiss).toHaveBeenCalledTimes(1);
    expect(onDismiss).toHaveBeenCalledWith(pullSuggestion);
  });
});

describe("PullsRow link suggestions", () => {
  it("links a suggested pull request and refreshes pulls and suggestions", async () => {
    const user = userEvent.setup();
    let linked: PullRequest[] = [];
    let suggestions: ThreadLinkSuggestion[] = [pullSuggestion];
    vi.spyOn(pullsApi, "linked").mockImplementation(async () => linked);
    vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
    vi.spyOn(pullsApi, "detail").mockResolvedValue({ mergeable: "mergeable" } as never);
    vi.spyOn(pullsApi, "linkSuggestions").mockImplementation(async () => suggestions);
    const linkSpy = vi.spyOn(pullsApi, "link").mockImplementation(async (_id, number) => {
      linked = [pull(number)];
      suggestions = [];
    });

    render(<PullsRow thread={thread} />);

    const chip = await screen.findByRole("button", { name: "Link #3258?" });
    await user.click(chip);

    await waitFor(() => expect(linkSpy).toHaveBeenCalledWith("t-sugg", 3258));
    await waitFor(() => expect(screen.queryByRole("button", { name: "Link #3258?" })).not.toBeInTheDocument());
    expect(await screen.findByText("#3258")).toBeVisible();
  });

  it("dismisses a suggested pull request via dismissLinkSuggestion", async () => {
    const user = userEvent.setup();
    vi.spyOn(pullsApi, "linked").mockResolvedValue([]);
    vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
    vi.spyOn(pullsApi, "linkSuggestions").mockResolvedValue([pullSuggestion]);
    const dismissSpy = vi.spyOn(pullsApi, "dismissLinkSuggestion").mockResolvedValue(undefined);

    render(<PullsRow thread={thread} />);

    const dismissBtn = await screen.findByRole("button", { name: "Dismiss suggestion #3258" });
    await user.click(dismissBtn);

    await waitFor(() => expect(dismissSpy).toHaveBeenCalledWith("t-sugg", {
      kind: "pull",
      target_key: "orbyn-dev/orbyn-engineering#3258",
    }));
    expect(screen.queryByRole("button", { name: "Link #3258?" })).not.toBeInTheDocument();
  });
});
