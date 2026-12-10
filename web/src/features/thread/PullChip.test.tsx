import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useRef, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiFailure } from "../../api/client";
import { pullsApi } from "../../api/pulls";
import type { PullRequest, Thread } from "../../api/types";
import { useConnection } from "../../product/state/connection";
import { useWorkspace } from "../../product/state/workspace";
import { setViewportWidth } from "../../test-support";
import { usePopover } from "../../ui/usePopover";
import { PullChip, PullList, PullsRow } from "./PullChip";
import { useThreadPulls } from "../pulls";
import { WATCH_TIP } from "../../product/pulls/labels";

const thread = { id: "t1", project_id: "p1" } as Thread;

const pull = (number: number, over: Partial<PullRequest> = {}): PullRequest => ({
  number,
  title: `Pull ${number}`,
  url: `https://github.com/acme/orbyn/pull/${number}`,
  state: "open",
  head: `feat/${number}`,
  base: "main",
  author: "ada",
  draft: false,
  updated_at: null,
  labels: [],
  review_state: null,
  checks_state: "pass",
  checks: { total: 4, passing: 4, failing: 0, running: 0, failing_names: [] },
  ...over,
});

const three = [
  pull(142, { checks_state: "fail", checks: { total: 4, passing: 3, failing: 1, running: 0, failing_names: ["e2e"] } }),
  pull(3),
  pull(57, { draft: true, checks_state: "none", checks: undefined }),
];

function serve(pulls: PullRequest[], watched: number[] = []) {
  vi.spyOn(pullsApi, "linked").mockResolvedValue(pulls);
  vi.spyOn(pullsApi, "refreshLinked").mockResolvedValue(pulls);
  vi.spyOn(pullsApi, "watches").mockResolvedValue(watched.map((number) => ({ thread_id: "t1", repo_id: "p1", number, created_at: "" })));
  vi.spyOn(pullsApi, "detail").mockResolvedValue({ mergeable: "mergeable" } as never);
}

beforeEach(() => {
  useThreadPulls.setState({ byThread: {} });
  useConnection.setState({ offline: false, serviceDown: false });
  window.location.hash = "";
});
afterEach(() => vi.restoreAllMocks());

const open = async () => {
  const user = userEvent.setup();
  render(<PullChip thread={thread} />);
  await user.click(await screen.findByRole("button", { name: "Pull requests" }));
  return user;
};

describe("pull request chip", () => {
  it("thread-prs-empty: is not there when nothing is linked", async () => {
    serve([]);
    render(<PullChip thread={thread} />);
    await waitFor(() => expect(pullsApi.linked).toHaveBeenCalled());
    expect(screen.queryByRole("button", { name: "Pull requests" })).not.toBeInTheDocument();
  });

  it("reads #number for one pull request and PRs N for several, with a red dot when a check failed", async () => {
    serve([pull(142)]);
    const { unmount } = render(<PullChip thread={thread} />);
    expect(await screen.findByRole("button", { name: "Pull requests" })).toHaveTextContent("#142");
    unmount();
    useThreadPulls.setState({ byThread: {} });
    serve(three);
    render(<PullChip thread={thread} />);
    const chip = await screen.findByRole("button", { name: "Pull requests" });
    expect(chip).toHaveTextContent("PRs 3");
    expect(chip.querySelector(".pr-dot")).toHaveAttribute("data-tone", "red");
  });

  it("shows a blue dot while checks run", async () => {
    serve([pull(1, { checks_state: "pending", checks: { total: 4, passing: 1, failing: 0, running: 2, failing_names: [] } })]);
    render(<PullChip thread={thread} />);
    expect((await screen.findByRole("button", { name: "Pull requests" })).querySelector(".pr-dot")).toHaveAttribute("data-tone", "blue");
  });
});

describe("pull request popover", () => {
  it("thread-prs-three: lists the pull requests by number with their status, checks and branch, and puts focus on the first row", async () => {
    serve(three);
    await open();
    const dialog = await screen.findByRole("dialog", { name: "Pull requests" });
    expect(within(dialog).getByText("3 linked pull requests")).toBeInTheDocument();
    const rows = within(dialog).getAllByRole("button", { name: /^#\d+ / });
    expect(rows.map((row) => row.getAttribute("aria-label"))).toEqual(["#3 Pull 3", "#57 Pull 57", "#142 Pull 142"]);
    await waitFor(() => expect(rows[0]).toHaveFocus());
    expect(within(rows[0]!).getByText("Ready to merge")).toBeInTheDocument();
    expect(within(rows[0]!).getByText("4 of 4 checks passed")).toBeInTheDocument();
    expect(within(rows[0]!).getByText("Open")).toBeInTheDocument();
    expect(within(rows[0]!).getByText("feat/3")).toBeInTheDocument();
    expect(within(rows[1]!).getByText("Draft")).toBeInTheDocument();
    expect(within(rows[1]!).getByText("No checks")).toBeInTheDocument();
    expect(within(rows[2]!).getByText("1 of 4 checks failed")).toBeInTheDocument();
    expect(within(rows[2]!).queryByText("Ready to merge")).not.toBeInTheDocument();
  });

  it("opens the pull request page from a row", async () => {
    serve(three);
    const user = await open();
    await user.click(await screen.findByRole("button", { name: "#57 Pull 57" }));
    expect(window.location.hash).toBe("#/pulls/p1/57");
  });

  it("thread-prs-focus: moves between rows with the arrow keys", async () => {
    serve(three);
    const user = await open();
    const rows = await screen.findAllByRole("button", { name: /^#\d+ / });
    await waitFor(() => expect(rows[0]).toHaveFocus());
    await user.keyboard("{ArrowDown}");
    expect(rows[1]).toHaveFocus();
  });

  it("thread-prs-watch: turns Watch on and off at once, with the tooltip text", async () => {
    serve(three);
    vi.spyOn(pullsApi, "watch").mockResolvedValue(undefined);
    vi.spyOn(pullsApi, "unwatch").mockResolvedValue(undefined);
    const user = await open();
    const switches = await screen.findAllByRole("switch", { name: "Watch" });
    expect(switches[0]!.closest("label")).toHaveAttribute("title", WATCH_TIP);
    await user.click(switches[0]!);
    expect(switches[0]).toBeChecked();
    expect(pullsApi.watch).toHaveBeenCalledWith("t1", 3);
    await user.click(switches[0]!);
    expect(pullsApi.unwatch).toHaveBeenCalledWith("t1", 3);
  });

  it("refreshes from the forge and says how long ago it was read", async () => {
    serve(three);
    const user = await open();
    expect(await screen.findByText("Updated just now")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Refresh" }));
    expect(pullsApi.refreshLinked).toHaveBeenCalledWith("t1");
  });

  it("thread-prs-refresh-failed: keeps the list and says so when a refresh fails, with Try again", async () => {
    serve(three);
    const user = await open();
    await screen.findAllByRole("button", { name: /^#\d+ / });
    vi.spyOn(pullsApi, "refreshLinked").mockRejectedValue(new Error("no"));
    await user.click(screen.getByRole("button", { name: "Refresh" }));
    expect(await screen.findByText(/GitHub didn’t answer\. Showing what was loaded just now\./)).toBeInTheDocument();
    expect(screen.getAllByRole("button", { name: /^#\d+ / })).toHaveLength(3);
    vi.spyOn(pullsApi, "refreshLinked").mockResolvedValue(three);
    await user.click(screen.getByRole("button", { name: "Try again" }));
    await waitFor(() => expect(screen.queryByText(/didn’t answer/)).not.toBeInTheDocument());
  });

  it("thread-prs-offline: shows what was loaded with no button, and mutes Refresh and Watch", async () => {
    serve(three);
    await open();
    await screen.findAllByRole("button", { name: /^#\d+ / });
    act(() => useConnection.setState({ offline: true }));
    expect(screen.getByText(/You’re offline\. Showing what was loaded/)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Try again" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Refresh" })).toBeDisabled();
    for (const one of screen.getAllByRole("switch")) expect(one).toBeDisabled();
  });

  it("thread-prs-unlink-hover: unlinks a pull request and reads the list again", async () => {
    serve(three);
    vi.spyOn(pullsApi, "unlink").mockResolvedValue(undefined);
    const user = await open();
    await screen.findByRole("button", { name: /^#3 / });
    const rest = three.filter((one) => one.number !== 3);
    vi.mocked(pullsApi.linked).mockResolvedValue(rest);
    vi.mocked(pullsApi.refreshLinked).mockResolvedValue(rest);
    await user.click(await screen.findByRole("button", { name: "Unlink #3" }));
    expect(pullsApi.unlink).toHaveBeenCalledWith("t1", 3);
    await waitFor(() => expect(screen.queryByRole("button", { name: /^#3 / })).toBeNull());
    expect(screen.getByRole("button", { name: /^#142 / })).toBeVisible();
  });

  it("puts every control in the Tab order: the row, its switch and Unlink are siblings", async () => {
    serve(three);
    await open();
    const row = (await screen.findAllByRole("button", { name: /^#\d+ / }))[0]!.closest(".pr-row")!;
    expect(row.querySelector("[role=link]")).toBeNull();
    for (const control of row.querySelectorAll("button, input")) expect(control.closest("button, [role=link]")).toBe(control.tagName === "BUTTON" ? control : null);
    expect([...row.querySelectorAll("button, input")].every((control) => (control as HTMLElement).tabIndex >= 0)).toBe(true);
  });

  it("thread-prs-link-by-number-error: links one by number from the footer, and says when there is no such pull request", async () => {
    serve(three);
    vi.spyOn(pullsApi, "link").mockRejectedValueOnce(new ApiFailure("not_found", "gone", 404)).mockResolvedValue(undefined);
    const user = await open();
    await user.click(await screen.findByRole("button", { name: "Link a pull request…" }));
    await user.type(screen.getByRole("textbox", { name: "Pull request number" }), "9");
    await user.click(screen.getByRole("button", { name: "Link" }));
    expect(await screen.findByText("No pull request #9 in this repository.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Link" }));
    await waitFor(() => expect(pullsApi.link).toHaveBeenLastCalledWith("t1", 9));
  });

  it("thread-prs-refresh-failed-gitlab: writes a GitLab merge request as !number, and names GitLab when it does not answer", async () => {
    serve([pull(3, { url: "https://gitlab.com/acme/orbyn/-/merge_requests/3" })]);
    const user = await open();
    expect(screen.getByRole("button", { name: "Pull requests" })).toHaveTextContent("!3");
    expect(await screen.findByRole("button", { name: "!3 Pull 3" })).toBeInTheDocument();
    vi.spyOn(pullsApi, "refreshLinked").mockRejectedValue(new Error("no"));
    await user.click(screen.getByRole("button", { name: "Refresh" }));
    expect(await screen.findByText(/GitLab didn’t answer\./)).toBeInTheDocument();
  });

  it("keeps the chip, an error with Retry and Link reachable when the first read fails", async () => {
    vi.spyOn(pullsApi, "linked").mockRejectedValueOnce(new Error("no")).mockRejectedValueOnce(new Error("no")).mockResolvedValue(three);
    vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
    vi.spyOn(pullsApi, "detail").mockResolvedValue({ mergeable: "mergeable" } as never);
    const user = userEvent.setup();
    render(<PullChip thread={thread} />);
    await user.click(await screen.findByRole("button", { name: "Pull requests" }));
    const dialog = await screen.findByRole("dialog", { name: "Pull requests" });
    await waitFor(() => expect(within(dialog).getByText("The host didn’t answer.")).toBeInTheDocument());
    expect(within(dialog).getByRole("button", { name: "Link a pull request…" })).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Retry" }));
    expect(await within(dialog).findAllByRole("button", { name: /^#\d+ / })).toHaveLength(3);
  });

  it("returns focus to the Details button when the last pull request is unlinked", async () => {
    serve([pull(1)]);
    vi.spyOn(pullsApi, "unlink").mockImplementation(async () => {
      vi.mocked(pullsApi.linked).mockResolvedValue([]);
    });
    const user = userEvent.setup();
    render(
      <>
        <button data-details-toggle>Details</button>
        <PullChip thread={thread} />
      </>,
    );
    await user.click(await screen.findByRole("button", { name: "Pull requests" }));
    await user.click(await screen.findByRole("button", { name: "Unlink #1" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Details" })).toHaveFocus());
  });
});

describe("pull request list focus and link errors", () => {
  it("moves focus to the next row after a middle row is unlinked, and to the previous row when the last of several goes", async () => {
    serve(three);
    vi.spyOn(pullsApi, "unlink").mockImplementation(async (_thread, number) => {
      vi.mocked(pullsApi.linked).mockResolvedValue(three.filter((entry) => entry.number !== number));
    });
    const user = await open();
    await user.click(await screen.findByRole("button", { name: "Unlink #57" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "#142 Pull 142" })).toHaveFocus());
    await user.click(screen.getByRole("button", { name: "Unlink #142" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "#3 Pull 3" })).toHaveFocus());
  });

  it("returns focus to Link a pull request… when the form is cancelled", async () => {
    serve(three);
    const user = await open();
    await user.click(await screen.findByRole("button", { name: "Link a pull request…" }));
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Link a pull request…" })).toHaveFocus());
  });

  it("returns focus to Link a pull request… after a pull request is linked", async () => {
    serve(three);
    vi.spyOn(pullsApi, "link").mockResolvedValue(undefined);
    const user = await open();
    await user.click(await screen.findByRole("button", { name: "Link a pull request…" }));
    await user.type(screen.getByRole("textbox", { name: "Pull request number" }), "9");
    await user.click(screen.getByRole("button", { name: "Link" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Link a pull request…" })).toHaveFocus());
  });

  it("says there is no such pull request only for a 404; a server error is the host not answering, with Retry", async () => {
    serve(three);
    vi.spyOn(pullsApi, "link").mockRejectedValueOnce(new ApiFailure("boom", "boom", 500)).mockRejectedValueOnce(new ApiFailure("gone", "gone", 404));
    const user = await open();
    await user.click(await screen.findByRole("button", { name: "Link a pull request…" }));
    await user.type(screen.getByRole("textbox", { name: "Pull request number" }), "9");
    await user.click(screen.getByRole("button", { name: "Link" }));
    expect(await screen.findByText("GitHub didn’t answer.")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("No pull request #9 in this repository.")).toBeInTheDocument();
  });

  it("shows the service's own message for another 4xx, such as a 422 or a 400, with no Retry and no claim that the pull request is missing", async () => {
    serve(three);
    vi.spyOn(pullsApi, "link")
      .mockRejectedValueOnce(new ApiFailure("unsupported", "Install gh and sign in to it.", 422))
      .mockRejectedValueOnce(new ApiFailure("bad", "This project has no origin remote.", 400));
    const user = await open();
    await user.click(await screen.findByRole("button", { name: "Link a pull request…" }));
    await user.type(screen.getByRole("textbox", { name: "Pull request number" }), "9");
    await user.click(screen.getByRole("button", { name: "Link" }));
    expect(await screen.findByText("Install gh and sign in to it.")).toBeInTheDocument();
    expect(screen.queryByText(/No pull request/)).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Retry" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Link" }));
    expect(await screen.findByText("This project has no origin remote.")).toBeInTheDocument();
    expect(screen.queryByText(/didn’t answer/)).not.toBeInTheDocument();
  });

  it("rejects a number that is not a safe integer, and sends nothing", async () => {
    serve(three);
    const link = vi.spyOn(pullsApi, "link").mockResolvedValue(undefined);
    const user = await open();
    await user.click(await screen.findByRole("button", { name: "Link a pull request…" }));
    await user.type(screen.getByRole("textbox", { name: "Pull request number" }), "9007199254740993");
    await user.click(screen.getByRole("button", { name: "Link" }));
    expect(await screen.findByText("Enter a pull request number.")).toBeInTheDocument();
    expect(link).not.toHaveBeenCalled();
    expect(screen.getByRole("textbox", { name: "Pull request number" })).toHaveAttribute("maxlength", "17");
  });
});

describe("pull request cache", () => {
  it("keeps the entry the details row shares when the chip unmounts, and drops it with the last consumer", async () => {
    serve(three);
    const chip = render(<PullChip thread={thread} />);
    const row = render(<PullsRow thread={thread} />);
    await screen.findAllByRole("button", { name: "Pull requests" });
    chip.unmount();
    // Real wait: the entry must stay while the row still shows the thread, and a drop would come after a pause.
    await new Promise((resolve) => setTimeout(resolve, 10));
    expect(useThreadPulls.getState().byThread["t1"]?.pulls).toHaveLength(3);
    row.unmount();
    await waitFor(() => expect(useThreadPulls.getState().byThread["t1"]).toBeUndefined());
  });
});

describe("details card Pull requests row", () => {
  it("thread-prs-inline: says how many, and opens the same list in place", async () => {
    serve(three);
    const user = userEvent.setup();
    render(<PullsRow thread={thread} />);
    const row = await screen.findByRole("button", { name: "Pull requests" });
    expect(row).toHaveTextContent("3 pull requests");
    await user.click(row);
    expect(await screen.findAllByRole("button", { name: /^#\d+ / })).toHaveLength(3);
    expect(screen.getByRole("button", { name: "Refresh" })).toBeInTheDocument();
  });

  it("thread-prs-empty: says there is none yet, and offers to link one", async () => {
    serve([]);
    render(<PullsRow thread={thread} />);
    expect(await screen.findByText("No pull request yet")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Link by number" })).toBeInTheDocument();
  });

  it("thread-details-error: says the host did not answer and offers Try again", async () => {
    vi.spyOn(pullsApi, "linked").mockRejectedValue(new Error("no"));
    vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
    render(<PullsRow thread={thread} />);
    expect(await screen.findByText("The host didn’t answer")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Try again" })).toBeInTheDocument();
  });
});

/**
 * The details card as `ThreadView` places it: a popover the card's own rows re-render, holding the
 * Pull requests row. The link dialog is a portal opened from a button inside it, so it is nested.
 */
function DetailsCard({ thread, revision, onClose }: { thread: Thread; revision: number; onClose(): void }) {
  const root = useRef<HTMLDivElement>(null);
  usePopover({ kind: "fields", root, trigger: () => null, onClose });
  return (
    <div ref={root} role="dialog" aria-label="Thread details">
      <b>Read {revision}</b>
      <PullsRow thread={thread} />
    </div>
  );
}

function CardHost({ thread, revision }: { thread: Thread; revision: number }) {
  const [open, setOpen] = useState(true);
  return open ? <DetailsCard thread={thread} revision={revision} onClose={() => setOpen(false)} /> : <p>Details closed</p>;
}

describe("the link dialog inside the details card", () => {
  it("keeps the 404 when the card renders again between opening the dialog and pressing Link", async () => {
    // The shared cleanup resets the route after every test, and a route change closes open popovers.
    // Let that queued change land before the card opens; nothing is open yet, so it closes nothing.
    await act(async () => new Promise((resolve) => setTimeout(resolve, 0)));
    serve([]);
    vi.spyOn(pullsApi, "link").mockRejectedValue(new ApiFailure("not_found", "gone", 404));
    const user = userEvent.setup();
    const view = render(<CardHost thread={thread} revision={0} />);
    await user.click(await screen.findByRole("button", { name: "Link by number" }));
    const link = await screen.findByRole("dialog", { name: "Link by number" });
    const input = within(link).getByRole("textbox", { name: "Pull request number" });
    await user.type(input, "9999");
    // The card's other rows answer while the dialog is up, so it renders again under the dialog: the
    // nested dialog must keep being counted as inside the card, or the card takes it for a press outside.
    view.rerender(<CardHost thread={thread} revision={1} />);
    expect(screen.queryByText("Details closed"), "the card stays open through its own render").not.toBeInTheDocument();
    await user.click(within(link).getByRole("button", { name: "Link" }));
    expect(await screen.findByText("No pull request #9999 in this repository.")).toBeInTheDocument();
    expect(screen.queryByText("Details closed"), "the card outlives the press that links").not.toBeInTheDocument();
    expect(input).toHaveValue("9999");
  });

  it("keeps the 404 when a read of the same list lands after it", async () => {
    await act(async () => new Promise((resolve) => setTimeout(resolve, 0)));
    let late!: (pulls: PullRequest[]) => void;
    vi.spyOn(pullsApi, "linked")
      .mockResolvedValueOnce([])
      .mockImplementationOnce(() => new Promise<PullRequest[]>((resolve) => (late = resolve)))
      .mockResolvedValue([]);
    vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
    vi.spyOn(pullsApi, "detail").mockResolvedValue({ mergeable: "mergeable" } as never);
    vi.spyOn(pullsApi, "link").mockRejectedValue(new ApiFailure("not_found", "gone", 404));
    const user = userEvent.setup();
    render(<PullsRow thread={thread} />);
    await user.click(await screen.findByRole("button", { name: "Link by number" }));
    // Another consumer of this thread reads the list again; its answer has not come back yet.
    act(() => void useThreadPulls.getState().load(thread));
    await user.type(screen.getByRole("textbox", { name: "Pull request number" }), "9999");
    await user.click(screen.getByRole("button", { name: "Link" }));
    expect(await screen.findByText("No pull request #9999 in this repository.")).toBeInTheDocument();
    // That read now lands, with the list as it truly is: it must not take the failure off the dialog.
    await act(async () => late([]));
    expect(screen.getByText("No pull request #9999 in this repository.")).toBeInTheDocument();
    expect(screen.getByRole("textbox", { name: "Pull request number" })).toHaveValue("9999");
  });
});

describe("pull request store", () => {
  it("ignores a read that lands after a newer one, and clears busy only when the last ends", async () => {
    let slow!: (value: PullRequest[]) => void;
    vi.spyOn(pullsApi, "linked")
      .mockImplementationOnce(() => new Promise((resolve) => (slow = resolve)))
      .mockResolvedValue([pull(2)]);
    vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
    vi.spyOn(pullsApi, "detail").mockResolvedValue({ mergeable: "mergeable" } as never);
    const first = useThreadPulls.getState().load(thread);
    await useThreadPulls.getState().load(thread);
    expect(useThreadPulls.getState().byThread["t1"]?.pulls?.map((entry) => entry.number)).toEqual([2]);
    expect(useThreadPulls.getState().byThread["t1"]?.busy).toBe(true);
    slow([pull(1)]);
    await first;
    expect(useThreadPulls.getState().byThread["t1"]?.pulls?.map((entry) => entry.number)).toEqual([2]);
    expect(useThreadPulls.getState().byThread["t1"]?.busy).toBe(false);
  });

  it("drops a thread's entry when its chip goes", async () => {
    serve([pull(1)]);
    const { unmount } = render(<PullChip thread={thread} />);
    await screen.findByRole("button", { name: "Pull requests" });
    unmount();
    await waitFor(() => expect(useThreadPulls.getState().byThread["t1"]).toBeUndefined());
  });
});

describe("the thread's link to its pull request", () => {
  it("pr-detail-thread: a thread with one linked pull request carries a #142 chip with a blue dot while checks run, and its row opens the pull request page", async () => {
    serve([
      pull(142, { title: "Return to the page people came from", head: "fix/login", checks_state: "pending", checks: { total: 4, passing: 2, failing: 0, running: 2, failing_names: [] } }),
    ]);
    const user = await open();
    const chip = screen.getByRole("button", { name: "Pull requests" });
    expect(chip).toHaveTextContent("#142");
    expect(chip.querySelector(".pr-dot")).toHaveAttribute("data-tone", "blue");
    const dialog = await screen.findByRole("dialog", { name: "Pull requests" });
    // One pull request has no count heading; its row names the number and the title.
    expect(within(dialog).queryByText(/linked pull requests/)).toBeNull();
    const row = within(dialog).getByRole("button", { name: "#142 Return to the page people came from" });
    expect(row).toHaveTextContent("fix/login");
    expect(row.querySelector(".pr-checks")).toHaveAttribute("data-tone", "running");
    // The frame's transcript card text and its Open pull request button, and Review requested from @sam, are not drawn here.
    expect(within(dialog).queryByRole("button", { name: "Open pull request" })).toBeNull();
    expect(within(dialog).queryByText(/Review requested from/)).toBeNull();
    await user.click(row);
    expect(window.location.hash).toBe("#/pulls/p1/142");
  });
});

describe("pull request frames", () => {
  it("thread-prs-one: one linked pull request reads #142 with a blue dot on the chip, and its popover has no heading, the status, checks and branch, a Watch switch, Link a pull request… and Refresh", async () => {
    const before = useWorkspace.getState().projects;
    useWorkspace.setState({ projects: { data: [{ id: "p1", name: "orbyn-engineering" }] as never, error: null, loading: false } });
    try {
      serve([
        pull(142, {
          title: "Return to the page people came from",
          head: "fix/login",
          checks_state: "pending",
          checks: { total: 4, passing: 2, failing: 0, running: 2, failing_names: [] },
        }),
      ]);
      const user = userEvent.setup();
      render(<PullChip thread={thread} />);
      const chip = await screen.findByRole("button", { name: "Pull requests" });
      expect(chip).toHaveTextContent("#142");
      expect(chip.querySelector(".pr-dot")).toHaveAttribute("data-tone", "blue");
      await user.click(chip);
      const dialog = await screen.findByRole("dialog", { name: "Pull requests" });
      const row = await within(dialog).findByRole("button", { name: "#142 Return to the page people came from" });
      expect(within(dialog).queryByText(/linked pull requests/)).not.toBeInTheDocument();
      expect(within(row).getByText("Open")).toBeInTheDocument();
      expect(within(row).getByText("2 of 4 checks done")).toBeInTheDocument();
      expect(within(row).getByText("orbyn-engineering · fix/login")).toBeInTheDocument();
      expect(within(dialog).getByRole("switch", { name: "Watch" })).not.toBeChecked();
      expect(within(dialog).queryByText("Review requested")).not.toBeInTheDocument();
      expect(within(dialog).getByRole("button", { name: "Link a pull request…" })).toBeInTheDocument();
      expect(within(dialog).getByRole("button", { name: "Refresh" })).toBeInTheDocument();
      expect(await within(dialog).findByText("Updated just now")).toBeInTheDocument();
      await user.click(row);
      expect(window.location.hash).toBe("#/pulls/p1/142");
    } finally {
      useWorkspace.setState({ projects: before });
    }
  });

  it("thread-prs-link-by-number: the form from the footer has the number field with focus, Cancel and Link, and Enter links that number", async () => {
    serve(three);
    const link = vi.spyOn(pullsApi, "link").mockResolvedValue(undefined);
    const user = await open();
    await user.click(await screen.findByRole("button", { name: "Link a pull request…" }));
    const field = screen.getByRole("textbox", { name: "Pull request number" });
    const form = field.closest("form")!;
    expect(within(form).getByText("Link a pull request")).toBeInTheDocument();
    expect(within(form).getByText("Pull request number")).toBeInTheDocument();
    expect(within(form).getByText("#")).toBeInTheDocument();
    expect(within(form).getByRole("button", { name: "Cancel" })).toBeInTheDocument();
    expect(within(form).getByRole("button", { name: "Link" })).toBeEnabled();
    expect(field).toHaveFocus();
    await user.type(field, "143{Enter}");
    await waitFor(() => expect(link).toHaveBeenCalledExactlyOnceWith("t1", 143));
  });

  it("thread-prs-loading: shows nothing new for 400 ms, then three still skeleton rows under Linked pull requests with Updating… in the footer", async () => {
    vi.spyOn(pullsApi, "linked").mockReturnValue(new Promise<PullRequest[]>(() => undefined));
    vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
    // Its own thread id: a read of "t1" that lands late from an earlier test cannot fill this list.
    const own = { id: "t-loading", project_id: "p1" } as Thread;
    const { container } = render(<PullList thread={own} onOpen={() => undefined} />);
    // The list only reads the store; the chip's popover is what starts the load.
    act(() => void useThreadPulls.getState().load(own));
    expect(container.querySelector("[data-skeleton]")).toBeNull();
    expect(screen.queryByText("Updating…")).not.toBeInTheDocument();
    // Real wait for the 400 ms: the rows draw when it ends, and nothing else announces it.
    await waitFor(() => expect(container.querySelectorAll("[data-skeleton]")).toHaveLength(3), { timeout: 3000 });
    expect(screen.getByText("Linked pull requests")).toBeInTheDocument();
    expect(screen.getByText("Updating…")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Refresh" })).toBeDisabled();
  });

  it("thread-prs-focus, thread-prs-focus-closed: Enter on the chip puts focus on the first row, Tab reaches its Watch switch, and Escape closes the popover with focus back on the chip, not pressed", async () => {
    serve(three);
    const user = userEvent.setup();
    render(<PullChip thread={thread} />);
    const chip = await screen.findByRole("button", { name: "Pull requests" });
    chip.focus();
    await user.keyboard("{Enter}");
    const dialog = await screen.findByRole("dialog", { name: "Pull requests" });
    const rows = await within(dialog).findAllByRole("button", { name: /^#\d+ / });
    await waitFor(() => expect(rows[0]).toHaveFocus());
    expect(chip).toHaveAttribute("aria-expanded", "true");
    await user.tab();
    expect(within(dialog).getAllByRole("switch", { name: "Watch" })[0]).toHaveFocus();
    await user.keyboard("{Escape}");
    // The leaving popover is aria-hidden and inert at once but stays mounted until its exit ends; the chip is pressed until then.
    await waitFor(() => expect(chip).toHaveAttribute("aria-expanded", "false"));
    await waitFor(() => expect(chip).toHaveFocus());
    expect(document.querySelector(".pr-pop")).toBeNull();
  });

  it("thread-details-loading: the Pull requests row keeps its label, shows nothing for 400 ms, then a still bar", async () => {
    vi.useFakeTimers();
    try {
      vi.spyOn(pullsApi, "linked").mockReturnValue(new Promise<PullRequest[]>(() => undefined));
      vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
      const { container } = render(<PullsRow thread={thread} />);
      expect(screen.getByText("Pull requests")).toBeInTheDocument();
      expect(container.querySelector(".sk")).toBeNull();
      await act(() => vi.advanceTimersByTimeAsync(400));
      expect(container.querySelector(".sk")).not.toBeNull();
      expect(screen.getByText("Pull requests")).toBeInTheDocument();
    } finally {
      vi.useRealTimers();
    }
  });

  it("thread-details-offline: with no network the Pull requests row says Offline and has no Try again", async () => {
    vi.spyOn(pullsApi, "linked").mockRejectedValue(new Error("no"));
    vi.spyOn(pullsApi, "watches").mockResolvedValue([]);
    act(() => useConnection.setState({ offline: true }));
    render(<PullsRow thread={thread} />);
    expect(await screen.findByText("Offline")).toBeInTheDocument();
    expect(screen.getByText("Pull requests")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Try again" })).not.toBeInTheDocument();
  });

  it("thread-prs-phone: on a phone the chip opens the same list as a sheet with Close, a Watch switch for each row and Refresh, and Escape closes it with focus back on the chip", async () => {
    setViewportWidth(500);
    try {
      serve(three);
      const user = userEvent.setup();
      render(<PullChip thread={thread} />);
      const chip = await screen.findByRole("button", { name: "Pull requests" });
      await user.click(chip);
      const sheet = await screen.findByRole("dialog", { name: "Pull requests" });
      expect(await within(sheet).findAllByRole("button", { name: /^#\d+ / })).toHaveLength(3);
      expect(within(sheet).getAllByText("3 linked pull requests").length).toBeGreaterThan(0);
      expect(within(sheet).getByRole("button", { name: "Close" })).toBeInTheDocument();
      expect(within(sheet).getAllByRole("switch", { name: "Watch" })).toHaveLength(3);
      expect(within(sheet).getByRole("button", { name: "Refresh" })).toBeInTheDocument();
      await user.keyboard("{Escape}");
      await waitFor(() => expect(chip).toHaveAttribute("aria-expanded", "false"));
      await waitFor(() => expect(chip).toHaveFocus());
    } finally {
      setViewportWidth(1400);
    }
  });
});
