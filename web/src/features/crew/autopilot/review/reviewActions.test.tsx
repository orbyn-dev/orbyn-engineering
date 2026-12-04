import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import { installMockFetch } from "../../../../test-support";
import { ReviewTab } from "./ReviewTab";

const KEYS = "9be4410c0ffee0123456789abcdef0123456789a";
const REFUSED = "This merge changed since it was shown. Reload the Review queue.";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
});
afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

/** The writes sent so far to one answer route: its method is POST and its body is the one JSON object. */
const sent = (route: string): unknown[] =>
  vi
    .mocked(fetch)
    .mock.calls.filter(([url, init]) => String(url).endsWith(route) && (init as RequestInit | undefined)?.method === "POST")
    .map(([, init]) => JSON.parse(String((init as RequestInit).body)) as unknown);

/** Answers one read of the revert check with merges on top, for the dependents frame. */
function withLaterMerges() {
  const real = vi.mocked(fetch).getMockImplementation()!;
  vi.mocked(fetch).mockImplementation(async (input, init) => {
    if (String(input).endsWith("/task-keys/revert-check")) {
      const body = { task_id: "task-keys", merge_commit: KEYS, already_reverted: false, later_merges: [{ task_id: "task-later", merge_commit: "a7e19d2c0ffee0123456789abcdef0123456789a", risk: "medium" }], truncated: false };
      return new Response(JSON.stringify(body), { status: 200 });
    }
    return real(input, init);
  });
}

const cardOf = async (title: string) => {
  const list = await screen.findByRole("list", { name: "Merges to review" });
  const card = within(list).getAllByRole("article").find((one) => one.textContent?.includes(title));
  if (!card) throw new Error(`no card for ${title}`);
  return card;
};

describe("M23: the Review queue answers", () => {
  it("M23: review-queue: Looks good sends the merge commit the card showed, then the queue is read again without that merge", async () => {
    mock.reset("crew-review-queue");
    const user = userEvent.setup();
    render(<ReviewTab />);
    const card = await cardOf("crew/keys-rotate");
    await user.click(within(card).getByRole("button", { name: "Looks good" }));
    await waitFor(() => expect(screen.queryByText("crew/keys-rotate")).toBeNull());
    expect(sent("/api/crew/autopilot/review/task-keys/looks-good")).toEqual([{ merge_commit: KEYS }]);
    expect(screen.getByText(/crew\/keys-rotate is marked as reviewed/)).toBeVisible();
    expect(screen.getByRole("button", { name: "To review 1" })).toBeVisible();
  });

  it("M23: review-queue: a refused Looks good is named in an alert, not swallowed", async () => {
    mock.reset("crew-review-queue");
    mock.fail("/api/crew/autopilot/review/task-keys/looks-good", 1, 400, "invalid_input", REFUSED, "POST");
    const user = userEvent.setup();
    render(<ReviewTab />);
    const card = await cardOf("crew/keys-rotate");
    await user.click(within(card).getByRole("button", { name: "Looks good" }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Looks good was not saved.");
    expect(alert).toHaveTextContent(REFUSED);
    expect(screen.getByText("crew/keys-rotate")).toBeVisible();
  });

  it("M23: review-overdue: an overdue merge carries the same three actions as the others", async () => {
    mock.reset("crew-review-queue");
    render(<ReviewTab />);
    const card = await cardOf("crew/docs-login");
    expect(card).toHaveTextContent("Overdue");
    expect(card).toHaveTextContent("The review window has passed");
    for (const name of ["Looks good", "Comment", "Revert"]) expect(within(card).getByRole("button", { name })).toBeEnabled();
  });

  it("M23: review-comment: the text becomes a fix brief, sent with the merge commit, and the dialog closes on the result", async () => {
    mock.reset("crew-review-queue");
    const user = userEvent.setup();
    render(<ReviewTab />);
    const card = await cardOf("crew/keys-rotate");
    await user.click(within(card).getByRole("button", { name: "Comment" }));
    const dialog = await screen.findByRole("dialog", { name: "Comment on this merge" });
    expect(dialog).toHaveTextContent("Your comment becomes a fix brief.");
    const send = within(dialog).getByRole("button", { name: "Send as a fix brief" });
    expect(send).toBeDisabled();
    await user.type(within(dialog).getByRole("textbox", { name: "What should change?" }), "  Rotate the key on the next release too  ");
    expect(send).toBeEnabled();
    await user.click(send);
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent("/api/crew/autopilot/review/task-keys/comment")).toEqual([{ merge_commit: KEYS, text: "Rotate the key on the next release too" }]);
    expect(await screen.findByText(/Crew opened a fix brief for it/)).toBeVisible();
    await waitFor(() => expect(screen.queryByText("crew/keys-rotate")).toBeNull());
  });

  it("M23: review-comment: a refused comment stays in the dialog with the service's sentence and the text kept, and can be sent again", async () => {
    mock.reset("crew-review-queue");
    mock.fail("/api/crew/autopilot/review/task-keys/comment", 1, 400, "invalid_input", REFUSED, "POST");
    const user = userEvent.setup();
    render(<ReviewTab />);
    await user.click(within(await cardOf("crew/keys-rotate")).getByRole("button", { name: "Comment" }));
    const dialog = await screen.findByRole("dialog", { name: "Comment on this merge" });
    await user.type(within(dialog).getByRole("textbox", { name: "What should change?" }), "Check the rollback");
    await user.click(within(dialog).getByRole("button", { name: "Send as a fix brief" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(REFUSED);
    expect(within(dialog).getByRole("textbox", { name: "What should change?" })).toHaveValue("Check the rollback");
    await user.click(within(dialog).getByRole("button", { name: "Send as a fix brief" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent("/api/crew/autopilot/review/task-keys/comment")).toHaveLength(2);
  });

  it("M23: review-comment: Cancel sends nothing", async () => {
    mock.reset("crew-review-queue");
    const user = userEvent.setup();
    render(<ReviewTab />);
    await user.click(within(await cardOf("crew/keys-rotate")).getByRole("button", { name: "Comment" }));
    const dialog = await screen.findByRole("dialog", { name: "Comment on this merge" });
    await user.type(within(dialog).getByRole("textbox"), "never mind");
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent("/api/crew/autopilot/review/task-keys/comment")).toEqual([]);
    expect(screen.getByText("crew/keys-rotate")).toBeVisible();
  });

  it("M23: review-revert: names what it reverts and what sits on top, then opens the revert with the merge commit", async () => {
    mock.reset("crew-review-queue");
    const user = userEvent.setup();
    render(<ReviewTab />);
    await user.click(within(await cardOf("crew/keys-rotate")).getByRole("button", { name: "Revert" }));
    const dialog = await screen.findByRole("dialog", { name: "Revert this merge" });
    expect(dialog).toHaveTextContent("Crew opens a revert task, verifies it, and merges it through the queue.");
    expect(dialog).toHaveTextContent("crew/keys-rotate · 9be4410");
    await waitFor(() => expect(dialog).toHaveTextContent(/Later merges on top\s*None/));
    await user.click(within(dialog).getByRole("button", { name: "Open the revert" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent("/api/crew/autopilot/review/task-keys/revert")).toEqual([{ merge_commit: KEYS }]);
    expect(await screen.findByText(/crew\/keys-rotate was reverted in c0ffee1/)).toBeVisible();
    await waitFor(() => expect(screen.queryByText("crew/keys-rotate")).toBeNull());
  });

  it("M23: review-revert: a revert the service refuses stays in the dialog with its sentence", async () => {
    mock.reset("crew-review-queue");
    mock.fail("/api/crew/autopilot/review/task-keys/revert", 1, 400, "invalid_input", "A later merge needs this one, so it cannot be reverted alone.", "POST");
    const user = userEvent.setup();
    render(<ReviewTab />);
    await user.click(within(await cardOf("crew/keys-rotate")).getByRole("button", { name: "Revert" }));
    const dialog = await screen.findByRole("dialog", { name: "Revert this merge" });
    await waitFor(() => expect(within(dialog).getByRole("button", { name: "Open the revert" })).toBeEnabled());
    await user.click(within(dialog).getByRole("button", { name: "Open the revert" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("A later merge needs this one, so it cannot be reverted alone.");
    expect(screen.getByText("crew/keys-rotate")).toBeVisible();
  });

  it("M23: review-revert: a revert check that cannot be read says so and holds the revert back", async () => {
    mock.reset("crew-review-queue");
    mock.fail("/api/crew/autopilot/review/task-keys/revert-check", 1, 500, "internal", "The check could not run.", "GET");
    const user = userEvent.setup();
    render(<ReviewTab />);
    await user.click(within(await cardOf("crew/keys-rotate")).getByRole("button", { name: "Revert" }));
    const dialog = await screen.findByRole("dialog", { name: "Revert this merge" });
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("Can’t check what sits on top of this merge.");
    expect(within(dialog).getByRole("button", { name: "Open the revert" })).toBeDisabled();
    expect(sent("/api/crew/autopilot/review/task-keys/revert")).toEqual([]);
  });

  it("M23: review-revert-dependents: merges on top are listed before the revert, which can go ahead alone", async () => {
    mock.reset("crew-review-queue");
    withLaterMerges();
    const user = userEvent.setup();
    render(<ReviewTab />);
    await user.click(within(await cardOf("crew/keys-rotate")).getByRole("button", { name: "Revert" }));
    const dialog = await screen.findByRole("dialog", { name: "Merges landed on top of this one" });
    await waitFor(() => expect(dialog).toHaveTextContent(/Later merges on top\s*a7e19d2/));
    expect(within(dialog).queryByRole("button", { name: "Open the revert" })).toBeNull();
    await user.click(within(dialog).getByRole("button", { name: "Revert this one alone" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent("/api/crew/autopilot/review/task-keys/revert")).toEqual([{ merge_commit: KEYS }]);
  });

  it("M23: review-empty: answering the last merge leaves Nothing to review, with the result still said", async () => {
    mock.reset("crew");
    const user = userEvent.setup();
    render(<ReviewTab />);
    const card = await cardOf("crew/redirect-impl");
    await user.click(within(card).getByRole("button", { name: "Looks good" }));
    expect(await screen.findByText("Nothing to review")).toBeVisible();
    expect(screen.getByText(/crew\/redirect-impl is marked as reviewed/)).toBeVisible();
  });

  it("M23: review-queue: an answer reads Watch on main again, so a revert does not leave the strip as it was", async () => {
    mock.reset("crew-review-queue");
    const watchReads = () => vi.mocked(fetch).mock.calls.filter(([url]) => String(url).includes("/api/crew/autopilot/watch")).length;
    const user = userEvent.setup();
    render(<ReviewTab />);
    const card = await cardOf("crew/keys-rotate");
    await screen.findByRole("region", { name: "Watch on main" });
    const before = watchReads();
    await user.click(within(card).getByRole("button", { name: "Revert" }));
    const dialog = await screen.findByRole("dialog", { name: "Revert this merge" });
    await waitFor(() => expect(within(dialog).getByRole("button", { name: "Open the revert" })).toBeEnabled());
    await user.click(within(dialog).getByRole("button", { name: "Open the revert" }));
    await waitFor(() => expect(watchReads()).toBeGreaterThan(before));
  });

  it("M23: review-queue: Looks good on one card leaves a Comment dialog open on another, with its draft", async () => {
    mock.reset("crew-review-queue");
    const real = vi.mocked(fetch).getMockImplementation()!;
    let release = () => {};
    const held = new Promise<void>((resolve) => (release = resolve));
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input).endsWith("/task-keys/looks-good")) await held;
      return real(input, init);
    });
    const user = userEvent.setup();
    render(<ReviewTab />);
    await user.click(within(await cardOf("crew/keys-rotate")).getByRole("button", { name: "Looks good" }));
    await user.click(within(await cardOf("crew/docs-login")).getByRole("button", { name: "Comment" }));
    const dialog = await screen.findByRole("dialog", { name: "Comment on this merge" });
    await user.type(within(dialog).getByRole("textbox", { name: "What should change?" }), "Link the old page");
    release();
    expect(await screen.findByText(/crew\/keys-rotate is marked as reviewed/)).toBeVisible();
    expect(screen.getByRole("dialog", { name: "Comment on this merge" })).toBeVisible();
    expect(screen.getByRole("textbox", { name: "What should change?" })).toHaveValue("Link the old page");
  });

  it("M23: review-comment: a queue read that fails while the dialog is open keeps the draft, through the retry", async () => {
    mock.reset("crew-review-queue");
    const user = userEvent.setup();
    render(<ReviewTab />);
    await user.click(within(await cardOf("crew/docs-login")).getByRole("button", { name: "Comment" }));
    const dialog = await screen.findByRole("dialog", { name: "Comment on this merge" });
    await user.type(within(dialog).getByRole("textbox", { name: "What should change?" }), "Link the old page");
    mock.fail("/api/crew/autopilot/review", 1, 500, "internal", "Something went wrong.", "GET");
    await user.click(within(await cardOf("crew/keys-rotate")).getByRole("button", { name: "Looks good" }));
    expect(await screen.findByText("Can’t read the Review queue")).toBeVisible();
    expect(screen.getByRole("textbox", { name: "What should change?" })).toHaveValue("Link the old page");
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("list", { name: "Merges to review" })).toBeVisible();
    expect(screen.getByRole("dialog", { name: "Comment on this merge" })).toBeVisible();
    expect(screen.getByRole("textbox", { name: "What should change?" })).toHaveValue("Link the old page");
  });

  it("M23: review-queue: while one Looks good is being saved the other cards' Looks good wait, with the reason", async () => {
    mock.reset("crew-review-queue");
    const real = vi.mocked(fetch).getMockImplementation()!;
    let release = () => {};
    const held = new Promise<void>((resolve) => (release = resolve));
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input).endsWith("/task-keys/looks-good")) await held;
      return real(input, init);
    });
    const user = userEvent.setup();
    render(<ReviewTab />);
    await user.click(within(await cardOf("crew/keys-rotate")).getByRole("button", { name: "Looks good" }));
    const other = within(await cardOf("crew/docs-login")).getByRole("button", { name: "Looks good" });
    expect(other).toBeDisabled();
    expect(other).toHaveAttribute("title", "Another answer is being saved");
    release();
    await waitFor(() => expect(screen.queryByText("crew/keys-rotate")).toBeNull());
    await waitFor(() => expect(within(screen.getByText("crew/docs-login").closest("article")!).getByRole("button", { name: "Looks good" })).toBeEnabled());
  });

  it("M23: review-queue: a refused Looks good and a queue read that then fails both stay on screen", async () => {
    mock.reset("crew-review-queue");
    mock.fail("/api/crew/autopilot/review/task-keys/looks-good", 1, 400, "invalid_input", REFUSED, "POST");
    const user = userEvent.setup();
    render(<ReviewTab />);
    const card = await cardOf("crew/keys-rotate");
    mock.fail("/api/crew/autopilot/review", 1, 500, "internal", "Something went wrong.", "GET");
    await user.click(within(card).getByRole("button", { name: "Looks good" }));
    expect(await screen.findByText("Can’t read the Review queue")).toBeVisible();
    expect(screen.getAllByRole("alert").some((one) => one.textContent?.includes(REFUSED))).toBe(true);
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("list", { name: "Merges to review" })).toBeVisible();
    expect(screen.getAllByText(/Looks good was not saved/)).toHaveLength(1);
  });
});
