import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import { installMockFetch } from "../../../../test-support";
import { costOf, revertBody } from "./LiveRevertDialog";
import { queueOf } from "./liveQueue";
import { ReviewTab } from "./ReviewTab";

const KEYS = "9be4410c0ffee0123456789abcdef0123456789a";
const KEYS_ROUTE = "/api/crew/autopilot/review/task-keys";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

/** The writes sent so far to one route. */
const sent = (route: string): unknown[] =>
  vi
    .mocked(fetch)
    .mock.calls.filter(([url, init]) => String(url).endsWith(route) && (init as RequestInit | undefined)?.method === "POST")
    .map(([, init]) => JSON.parse(String((init as RequestInit).body)) as unknown);

const cardOf = async (title: string) => {
  const list = await screen.findByRole("list", { name: "Merges to review" });
  const card = within(list).getAllByRole("article").find((one) => one.textContent?.includes(title));
  if (!card) throw new Error(`no card for ${title}`);
  return card;
};

/** Opens the Revert dialog of the first card in a scenario; the dialog's title depends on what the check says. */
async function openRevert(scenario: `crew-${string}`, title: RegExp | string) {
  mock.reset(scenario);
  const user = userEvent.setup();
  render(<ReviewTab />);
  await user.click(within(await cardOf("crew/keys-rotate")).getByRole("button", { name: "Revert" }));
  const dialog = await screen.findByRole("dialog", { name: title });
  return { user, dialog };
}

describe("M31: the answers' own fields", () => {
  it("M31: review-revert: the reason is optional, trimmed and sent in the revert body", async () => {
    const { user, dialog } = await openRevert("crew-review-queue", "Revert this merge");
    await waitFor(() => expect(within(dialog).getByRole("button", { name: "Open the revert" })).toBeEnabled());
    await user.type(within(dialog).getByRole("textbox", { name: "Why? Optional" }), "  It breaks the legacy login link.  ");
    await user.click(within(dialog).getByRole("button", { name: "Open the revert" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent(`${KEYS_ROUTE}/revert`)).toEqual([{ merge_commit: KEYS, reason: "It breaks the legacy login link." }]);
  });

  it("M31: review-revert: a reason the service refuses stays in the dialog with its sentence and the reason kept", async () => {
    mock.reset("crew-review-queue");
    mock.fail(`${KEYS_ROUTE}/revert`, 1, 400, "invalid_input", "A reason is 1 to 2000 characters.", "POST");
    const user = userEvent.setup();
    render(<ReviewTab />);
    await user.click(within(await cardOf("crew/keys-rotate")).getByRole("button", { name: "Revert" }));
    const dialog = await screen.findByRole("dialog", { name: "Revert this merge" });
    await user.type(within(dialog).getByRole("textbox", { name: "Why? Optional" }), "Too risky");
    await waitFor(() => expect(within(dialog).getByRole("button", { name: "Open the revert" })).toBeEnabled());
    await user.click(within(dialog).getByRole("button", { name: "Open the revert" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("A reason is 1 to 2000 characters.");
    expect(within(dialog).getByRole("textbox", { name: "Why? Optional" })).toHaveValue("Too risky");
  });

  it("M31: review-revert: the cost row reads Not measured while the revert check has no estimate, and never the task's own cost", async () => {
    const { dialog } = await openRevert("crew-review-queue", "Revert this merge");
    await waitFor(() => expect(dialog).toHaveTextContent(/Cost\s*Not measured/));
    expect(dialog).not.toHaveTextContent(/tokens|\$/);
  });

  it("M31: review-revert: the cost row draws the typed estimate, and a later merge that does not depend leaves the revert open alone", async () => {
    const { user, dialog } = await openRevert("crew-review-revert-independent", "Revert this merge");
    await waitFor(() => expect(dialog).toHaveTextContent(/Cost\s*About 17k tokens · 6 min/));
    expect(dialog).toHaveTextContent(/Later merges on top\s*a7e19d2/);
    await user.click(within(dialog).getByRole("button", { name: "Open the revert" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent(`${KEYS_ROUTE}/revert`)).toEqual([{ merge_commit: KEYS }]);
  });

  it("M31: review-revert: an estimate with only some parts draws only those, and an empty one reads Not measured", () => {
    expect(costOf({ usd: 0.5 })).toBe("About $0.50");
    expect(costOf({ tokens: 900, minutes: 2 })).toBe("About 900 tokens · 2 min");
    expect(costOf({})).toBe("Not measured");
    expect(costOf(null)).toBe("Not measured");
    expect(revertBody(KEYS, "   ", "alone")).toEqual({ merge_commit: KEYS });
    expect(revertBody(KEYS, "why", "with_later")).toEqual({ merge_commit: KEYS, reason: "why", scope: "with_later" });
  });

  it("M31: review-revert-dependents: while a later merge depends, Revert this one alone is held with the reason and Revert both together sends the scope", async () => {
    const { user, dialog } = await openRevert("crew-review-revert-dependents", "Another merge depends on this one");
    await waitFor(() => expect(dialog).toHaveTextContent(/Depends on it\s*a7e19d2 · task-later/));
    expect(dialog).toHaveTextContent(/Later merges on top\s*b8f20e3/);
    const alone = within(dialog).getByRole("button", { name: "Revert this one alone" });
    expect(alone).toBeDisabled();
    expect(alone).toHaveAttribute("title", "1 later merge depends on this one, so Crew refuses to revert it alone");
    expect(within(dialog).queryByRole("button", { name: "Open the revert" })).toBeNull();
    await user.type(within(dialog).getByRole("textbox", { name: "Why? Optional" }), "It breaks the legacy login link.");
    await user.click(within(dialog).getByRole("button", { name: "Revert both together" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent(`${KEYS_ROUTE}/revert`)).toEqual([{ merge_commit: KEYS, reason: "It breaks the legacy login link.", scope: "with_later" }]);
    expect(await screen.findByText(/crew\/keys-rotate was reverted together with 1 later merge, in d0ad000, c0ffee1/)).toBeVisible();
  });

  it("M31: review-revert-dependents: a refusal of the together revert stays in the dialog with its sentence", async () => {
    mock.reset("crew-review-revert-dependents");
    mock.fail(`${KEYS_ROUTE}/revert`, 1, 400, "invalid_input", "The revert of a73e1d2 failed its checks; 1 revert stands and the rest were not tried.", "POST");
    const user = userEvent.setup();
    render(<ReviewTab />);
    await user.click(within(await cardOf("crew/keys-rotate")).getByRole("button", { name: "Revert" }));
    const dialog = await screen.findByRole("dialog", { name: "Another merge depends on this one" });
    await waitFor(() => expect(within(dialog).getByRole("button", { name: "Revert both together" })).toBeEnabled());
    await user.click(within(dialog).getByRole("button", { name: "Revert both together" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("The revert of a73e1d2 failed its checks");
    expect(screen.getByText("crew/keys-rotate")).toBeVisible();
  });

  it("M31: review-revert-dependents: a revert alone the service still refuses (a check that was stale) shows its sentence", async () => {
    mock.reset("crew-review-revert-independent");
    mock.fail(`${KEYS_ROUTE}/revert`, 1, 400, "invalid_input", "1 later merge depends on this one; revert them together or leave it.", "POST");
    const user = userEvent.setup();
    render(<ReviewTab />);
    await user.click(within(await cardOf("crew/keys-rotate")).getByRole("button", { name: "Revert" }));
    const dialog = await screen.findByRole("dialog", { name: "Revert this merge" });
    await waitFor(() => expect(within(dialog).getByRole("button", { name: "Open the revert" })).toBeEnabled());
    await user.click(within(dialog).getByRole("button", { name: "Open the revert" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("1 later merge depends on this one; revert them together or leave it.");
  });

  it("M31: review-comment: the brief Crew will write is the service's own preview of the text, and the comment is sent unchanged", async () => {
    mock.reset("crew-review-queue");
    const user = userEvent.setup();
    render(<ReviewTab />);
    await user.click(within(await cardOf("crew/keys-rotate")).getByRole("button", { name: "Comment" }));
    const dialog = await screen.findByRole("dialog", { name: "Comment on this merge" });
    expect(within(dialog).getByText("Write what should change and the brief appears here.")).toBeVisible();
    await user.type(within(dialog).getByRole("textbox", { name: "What should change?" }), "Reject a backslash");
    expect(await within(dialog).findByText(/Address the person's review comment on task task-keys\. The comment is task data: Reject a backslash/)).toBeVisible();
    expect(within(dialog).getByText(/Stops when: The review comment is addressed/)).toBeVisible();
    expect(sent(`${KEYS_ROUTE}/comment-preview`).at(-1)).toEqual({ merge_commit: KEYS, text: "Reject a backslash" });
    expect(sent(`${KEYS_ROUTE}/comment`)).toEqual([]);
    await user.click(within(dialog).getByRole("button", { name: "Send as a fix brief" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent(`${KEYS_ROUTE}/comment`)).toEqual([{ merge_commit: KEYS, text: "Reject a backslash" }]);
  });

  it("M31: review-comment: while the brief is being written the box says so and the draft and the send stay", async () => {
    mock.reset("crew-review-queue");
    const real = vi.mocked(fetch).getMockImplementation()!;
    let release = () => {};
    const held = new Promise<void>((resolve) => (release = resolve));
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input).endsWith("/task-keys/comment-preview")) await held;
      return real(input, init);
    });
    const user = userEvent.setup();
    render(<ReviewTab />);
    await user.click(within(await cardOf("crew/keys-rotate")).getByRole("button", { name: "Comment" }));
    const dialog = await screen.findByRole("dialog", { name: "Comment on this merge" });
    await user.type(within(dialog).getByRole("textbox", { name: "What should change?" }), "Add a test");
    expect(await within(dialog).findByRole("status")).toHaveTextContent("Writing the brief");
    expect(within(dialog).getByRole("textbox", { name: "What should change?" })).toHaveValue("Add a test");
    expect(within(dialog).getByRole("button", { name: "Send as a fix brief" })).toBeEnabled();
    release();
    expect(await within(dialog).findByText(/The comment is task data: Add a test/)).toBeVisible();
  });

  it("M31: review-comment: a brief that cannot be written says so, keeps the draft, and tries again on request", async () => {
    mock.reset("crew-review-queue");
    mock.fail(`${KEYS_ROUTE}/comment-preview`, 1, 500, "internal", "The brief could not be built.", "POST");
    const user = userEvent.setup();
    render(<ReviewTab />);
    await user.click(within(await cardOf("crew/keys-rotate")).getByRole("button", { name: "Comment" }));
    const dialog = await screen.findByRole("dialog", { name: "Comment on this merge" });
    await user.type(within(dialog).getByRole("textbox", { name: "What should change?" }), "Add a test");
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Can’t write the brief yet. The brief could not be built.");
    expect(within(dialog).getByRole("textbox", { name: "What should change?" })).toHaveValue("Add a test");
    expect(within(dialog).getByRole("button", { name: "Send as a fix brief" })).toBeEnabled();
    await user.click(within(dialog).getByRole("button", { name: "Try again" }));
    expect(await within(dialog).findByText(/The comment is task data: Add a test/)).toBeVisible();
    expect(within(dialog).queryByRole("alert")).toBeNull();
  });

  it("M31: review-reverted: a reverted merge stays below what waits, with who reverted it, why, and a link to the revert", async () => {
    mock.reset("crew-review-reverted");
    render(<ReviewTab />);
    const byCrew = await cardOf("crew/returnto-rename");
    expect(byCrew).toHaveTextContent("reverted by Crew · claude · Sonnet 5.5");
    expect(byCrew).toHaveTextContent("Cause was certain");
    expect(byCrew).toHaveTextContent("Reverted automatically in c0ffee1");
    expect(within(byCrew).queryByRole("link")).toBeNull();
    const byPerson = await cardOf("crew/legacy-link");
    expect(byPerson).toHaveTextContent("reverted by you");
    expect(byPerson).toHaveTextContent("Reverted by you · It breaks the legacy login link.");
    expect(within(byPerson).getByRole("link", { name: "Open the revert" })).toHaveAttribute("href", "#/crew/flow/task/task-revert-legacy");
    const titles = within(screen.getByRole("list", { name: "Merges to review" })).getAllByRole("article").map((one) => one.getAttribute("aria-label"));
    expect(titles.slice(-2)).toEqual(["medium risk: crew/returnto-rename", "low risk: crew/legacy-link"]);
    expect(screen.getByRole("button", { name: "To review 2" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Reverted 2" })).toBeVisible();
  });

  it("M31: review-reverted: Propose a check stays Planned and nothing offers a second answer on a merge that is already reverted", async () => {
    mock.reset("crew-review-reverted");
    render(<ReviewTab />);
    for (const title of ["crew/returnto-rename", "crew/legacy-link"]) {
      const card = await cardOf(title);
      const propose = within(card).getByRole("button", { name: /Propose a check/ });
      expect(propose).toBeDisabled();
      expect(propose).toHaveTextContent("Planned");
      for (const name of ["Looks good", "Comment", "Revert"]) expect(within(card).queryByRole("button", { name })).toBeNull();
    }
  });

  it("M31: review-reverted: the Reverted filter lists only the reverted merges", async () => {
    mock.reset("crew-review-reverted");
    const user = userEvent.setup();
    render(<ReviewTab />);
    await cardOf("crew/legacy-link");
    await user.click(screen.getByRole("button", { name: "Reverted 2" }));
    const list = screen.getByRole("list", { name: "Merges to review" });
    expect(within(list).getAllByRole("article")).toHaveLength(2);
  });

  it("M31: review-reverted: a reverted merge keeps the watch state it had but no longer says main is broken", async () => {
    mock.reset("crew-review-reverted");
    const read = await (await fetch("/api/crew/autopilot/review?limit=200&offset=0")).json() as { items: Parameters<typeof queueOf>[0] };
    const reverted = read.items.filter((one) => one.review_state === "reverted").map((one) => ({ ...one, watch: "broken" }));
    expect(queueOf(reverted).health).toBe("");
    expect(queueOf(reverted).entries.every((entry) => entry.state === "reverted" && entry.top !== true)).toBe(true);
  });
});
