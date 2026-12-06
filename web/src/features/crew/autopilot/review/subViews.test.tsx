import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import { installMockFetch } from "../../../../test-support";
import { MergeQueueView } from "./MergeQueueView";
import { ReviewTab } from "./ReviewTab";

/**
 * The Review tab's sub-views that were not there before: the Merge queue (`#/crew/review/merge-queue`, frames `mergequeue-main`,
 * `mergequeue-removed` and `mergequeue-empty`) and the Digest (`#/crew/review/digest`, frames `digest-daily` and `digest-empty`), and
 * the row of sub-views itself, which is drawn from the frames rather than from a list of everything the designs name.
 */
let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  window.location.hash = "";
});
afterEach(() => {
  vi.restoreAllMocks();
  window.location.hash = "";
});

describe("the Merge queue sub-view of the Review tab", () => {
  it("draws the service's queue in the order it sent it, with each candidate's state and risk tier and no branch the read lacks", async () => {
    mock.reset("crew-review-queue");
    window.location.hash = "#/crew/review/merge-queue";
    render(<ReviewTab />);
    const row = await screen.findByRole("navigation", { name: "Review views" });
    expect(within(row).getByRole("link", { name: "Merge queue" })).toHaveAttribute("aria-current", "page");
    expect(within(row).getByRole("link", { name: "Review queue" })).not.toHaveAttribute("aria-current");
    const queue = await screen.findByRole("region", { name: "Merge queue" });
    expect(queue).toHaveTextContent("3 candidates · 1 merged");
    const [merged, rechecking, waiting] = within(queue).getAllByRole("listitem") as [HTMLElement, HTMLElement, HTMLElement];
    expect(merged).toHaveTextContent("task-keys");
    expect(merged).toHaveTextContent("Merged");
    expect(merged).toHaveTextContent("6 files, 412 lines · claude");
    expect(merged).toHaveTextContent("High");
    expect(rechecking).toHaveTextContent("task-redirect");
    expect(rechecking).toHaveTextContent("Re-checking combined");
    expect(rechecking).toHaveTextContent("Medium");
    expect(waiting).toHaveTextContent("task-docs");
    expect(waiting).toHaveTextContent("Waiting for 2");
    expect(waiting).toHaveTextContent("Low");
    // The two notes the frame draws beside the list.
    expect(screen.getByRole("region", { name: "How the queue works" })).toHaveTextContent("Verified work joins the queue in order.");
    expect(screen.getByRole("region", { name: "Merging is code" })).toHaveTextContent("It merges when the required checks pass on the combined state");
  });

  it("says the queue is empty rather than drawing an empty list", async () => {
    mock.reset("crew-empty");
    window.location.hash = "#/crew/review/merge-queue";
    render(<ReviewTab />);
    expect(await screen.findByText("Nothing in the merge queue")).toBeVisible();
    expect(screen.queryByRole("region", { name: "Merge queue" })).toBeNull();
  });

  it("renders compact 320px cards without the notes sidebar and opens Crew on card click", async () => {
    mock.reset("crew-review-queue");
    const onOpenInCrew = vi.fn();
    const user = userEvent.setup();
    render(<MergeQueueView compact onOpenInCrew={onOpenInCrew} />);
    expect(screen.getByText("Reading the merge queue")).toBeInTheDocument();
    const queue = await screen.findByRole("region", { name: "Merge queue" });
    expect(queue).toHaveClass("crew-mq-compact");
    expect(within(queue).getAllByRole("listitem")).toHaveLength(3);
    expect(screen.queryByRole("region", { name: "How the queue works" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Merging is code" })).toBeNull();

    await user.click(within(queue).getByText("task-redirect").closest("button")!);
    expect(onOpenInCrew).toHaveBeenCalledWith(expect.objectContaining({ n: 2, title: "task-redirect" }));
  });

  it("renders compact empty state and error+retry state", async () => {
    mock.reset("crew-empty");
    const { rerender } = render(<MergeQueueView compact />);
    expect(await screen.findByText("Nothing in the merge queue")).toBeVisible();

    const realFetch = globalThis.fetch;
    let failing = true;
    vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) =>
      failing && input.startsWith("/api/crew/autopilot/merge-queue")
        ? new Response(JSON.stringify({ code: "internal", message: "Broke." }), { status: 500 })
        : realFetch(input, init)));
    mock.reset("crew-review-queue");
    try {
      rerender(<MergeQueueView key="retry" compact />);
      const alert = await screen.findByRole("alert");
      expect(alert).toHaveClass("error-compact");
      expect(alert).toHaveTextContent("Can’t read the merge queue");
      failing = false;
      await userEvent.setup().click(within(alert).getByRole("button", { name: "Retry" }));
      expect(await screen.findByText("task-keys")).toBeVisible();
    } finally {
      vi.unstubAllGlobals();
    }
  });
});

describe("the Digest sub-view of the Review tab", () => {
  it("draws what merged, what waits for review and what was reverted, and the areas whose mode moved", async () => {
    mock.reset("crew-review-queue");
    window.location.hash = "#/crew/review/digest";
    render(<ReviewTab />);
    const row = await screen.findByRole("navigation", { name: "Review views" });
    expect(within(row).getByRole("link", { name: "Digest" })).toHaveAttribute("aria-current", "page");
    expect(within(row).getByRole("link", { name: "Merge queue" })).not.toHaveAttribute("aria-current");
    const merged = await screen.findByRole("region", { name: "Merged" });
    expect(merged).toHaveTextContent("1 High · 1 Low");
    expect(merged).toHaveTextContent("task-keys");
    expect(within(merged).getAllByRole("listitem")).toHaveLength(2);
    const waiting = screen.getByRole("region", { name: "Waiting for your review" });
    expect(waiting).toHaveTextContent("1 overdue");
    expect(waiting).toHaveTextContent("crew/keys-rotate");
    expect(waiting).toHaveTextContent("crew/docs-login");
    expect(within(waiting).getByText("overdue")).toBeVisible();
    const reverted = screen.getByRole("region", { name: "Reverted" });
    expect(reverted).toHaveTextContent("task-returnTo");
    expect(within(reverted).getAllByRole("listitem")).toHaveLength(1);
    // What else the window held, one fact per line rather than a sentence the read does not state.
    expect(screen.getByText("Also today")).toBeVisible();
    expect(screen.getByText("auth/: full → on, lowered by the circuit breaker")).toBeVisible();
    expect(screen.getByText("1 request that needed a person was denied")).toBeVisible();
  });

  it("says the waiting group's rows could not be listed when the queue read fails, and reads it again on Try again", async () => {
    mock.reset("crew-review-queue");
    window.location.hash = "#/crew/review/digest";
    const answer = globalThis.fetch;
    let failing = true;
    vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) =>
      failing && input.startsWith("/api/crew/autopilot/review")
        ? new Response(JSON.stringify({ code: "internal", message: "Broke." }), { status: 500 })
        : answer(input, init)));
    render(<ReviewTab />);
    const waiting = await screen.findByRole("region", { name: "Waiting for your review" });
    // The count stays (the digest read states it); the rows are not drawn, and the page says why.
    expect(waiting).not.toHaveTextContent("crew/keys-rotate");
    const notice = await screen.findByRole("alert");
    expect(notice).toHaveTextContent("The merges waiting for your review could not be listed.");
    failing = false;
    await userEvent.setup().click(within(notice).getByRole("button", { name: "Try again" }));
    expect(await within(screen.getByRole("region", { name: "Waiting for your review" })).findByText("crew/keys-rotate")).toBeVisible();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("draws the quiet day the frame draws, with its one line and the queue one click away", async () => {
    mock.reset("crew-empty");
    window.location.hash = "#/crew/review/digest";
    render(<ReviewTab />);
    expect(await screen.findByText("Nothing merged today")).toBeVisible();
    expect(screen.getByText("Nothing merged in this window, and nothing is waiting for your review.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Open the Review queue" })).toBeVisible();
  });
});

describe("the Review tab's sub-view row", () => {
  it("draws the entries the frames draw, in their order, and none for the two the designs name but draw no frame for", async () => {
    mock.reset("crew-review-queue");
    window.location.hash = "#/crew/review";
    render(<ReviewTab />);
    const row = await screen.findByRole("navigation", { name: "Review views" });
    expect(within(row).getAllByRole("link").map((link) => link.textContent)).toEqual(["Review queue", "Merge queue", "Digest", "Dashboard"]);
    expect(within(row).getByRole("link", { name: "Review queue" })).toHaveAttribute("aria-current", "page");
    expect(within(row).getByRole("link", { name: "Merge queue" })).not.toHaveAttribute("aria-current");
    expect(within(row).getByRole("link", { name: "Merge queue" })).toHaveAttribute("href", "#/crew/review/merge-queue");
    expect(within(row).getByRole("link", { name: "Digest" })).toHaveAttribute("href", "#/crew/review/digest");
    expect(within(row).getByRole("link", { name: "Dashboard" })).toHaveAttribute("href", "#/crew/review/dashboard");
    // The Trust and Background sub-views have no frame of their own: the `background-*` frames draw the Crew Background tab.
    expect(within(row).queryByRole("link", { name: "Trust" })).toBeNull();
    expect(within(row).queryByRole("link", { name: "Background" })).toBeNull();
  });
});
