import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { useWorkspace } from "../../../product/state/workspace";
import type { Thread } from "../../../generated/Thread";
import { useConnection } from "../../../product/state/connection";
import { installMockFetch } from "../../../test-support";
import { useWrites } from "../writes/store";
import { NeedsYouInbox, resetInboxContinuity } from "./NeedsYouInbox";

let mock: MockApi;
beforeAll(async () => {
  installMockFetch();
  await import("../../../app/App");
  // App's first import is the cold module graph of the whole app; under a full-suite run it passes the 10 s default hook timeout.
}, 60_000);
beforeEach(() => {
  resetInboxContinuity();
  mock = installMockFetch();
  useConnection.setState({ remote: false });
  useWrites.setState({ ops: {} });
  window.location.hash = "";
  window.localStorage.clear();
});

const writes = () => vi.mocked(fetch).mock.calls.filter(([, init]) => init?.method && init.method !== "GET");
const TITLE = "Asked you a question";

async function open() {
  mock.reset("crew-inbox-question");
  const user = userEvent.setup();
  render(<NeedsYouInbox />);
  const list = await screen.findByRole("list", { name: "Needs you" });
  const rows = await waitFor(() => {
    const found = within(list).queryAllByRole("listitem").filter((one) => one.getAttribute("data-kind") === "questions");
    expect(found).toHaveLength(2);
    return found;
  });
  return { user, list, rows };
}

describe("the question rows of the Inbox", () => {
  it("draws both questions with the service's reason, the task and Open thread only where there is a thread", async () => {
    const { rows } = await open();
    expect(rows[0]).toHaveTextContent(TITLE);
    expect(rows[0]).toHaveTextContent("Pick the redirect target");
    expect(rows[0]).toHaveTextContent("Which target wins when both next and returnTo are set?");
    expect(within(rows[0]!).getAllByRole("button").map((one) => one.textContent)).toEqual(["Open thread"]);
    expect(rows[1]).toHaveTextContent(TITLE);
    expect(rows[1]).toHaveTextContent("Render markup as text");
    expect(rows[1]).toHaveTextContent("Is <b>x</b> shown as text?");
    // Nothing in the app answers from the Inbox, and the service clears the item when it is answered: no Answer, no Dismiss.
    expect(within(rows[1]!).queryAllByRole("button")).toEqual([]);
  });

  it("draws the Questions chip with count 2 and filters to the two rows", async () => {
    const { user, list } = await open();
    const bar = screen.getByRole("group", { name: "Filter the inbox" });
    expect(within(bar).getByRole("button", { name: "Needs you 2" })).toBeVisible();
    const chip = within(bar).getByRole("button", { name: "Questions 2" });
    expect(chip).toBeVisible();
    await user.click(chip);
    expect(screen.getByRole("button", { name: "Questions 2" })).toHaveAttribute("aria-pressed", "true");
    expect(within(list).getAllByRole("listitem")).toHaveLength(2);
  });

  it("Open thread opens the lead thread the question was asked in and writes nothing", async () => {
    const { user, rows } = await open();
    await user.click(within(rows[0]!).getByRole("button", { name: `Open thread: ${TITLE}` }));
    expect(window.location.hash).toBe("#/threads/t-question-thread");
    expect(writes()).toEqual([]);
  });

  it("counts the worker question once and opens its answer card instead of the parent", async () => {
    const previous = useWorkspace.getState().threads;
    const worker = { id: "t-question-thread", title: "Worker", project_id: "demo",
      lifecycle: { relation: "subagent", parent_thread_id: "parent" },
      active_run: { state: "awaiting_approval", id: "pending" } } as Thread;
    useWorkspace.setState({ threads: { [worker.id]: worker } });
    try {
      const { user, rows } = await open();
      expect(screen.queryByText("Input needed in Chat")).toBeNull();
      await user.click(within(rows[0]!).getByRole("button", { name: `Open thread: ${TITLE}` }));
      expect(window.location.hash).toBe("#/threads/t-question-thread");
      expect(writes()).toEqual([]);
    } finally {
      useWorkspace.setState({ threads: previous });
    }
  });

  it("draws no Open thread button when the task has no lead thread", async () => {
    const { rows } = await open();
    const row = rows[1]!;
    expect(within(row).queryByRole("button", { name: /Open thread/ })).toBeNull();
    expect(within(row).queryAllByRole("button")).toEqual([]);
    expect(row).toHaveTextContent(TITLE);
    expect(row).toHaveTextContent("Render markup as text");
    expect(row).toHaveTextContent("Is <b>x</b> shown as text?");
    // No empty actions container is left in the row.
    expect(row.querySelector(".ny-ac")).toBeNull();
    expect(writes()).toEqual([]);
  });

  it("draws the service's reason as plain text, never as an element", async () => {
    const { rows } = await open();
    const row = rows[1]!;
    const cost = row.querySelector(".ny-cost");
    expect(cost).toHaveTextContent("Is <b>x</b> shown as text?");
    expect(cost?.querySelector("b")).toBeNull();
    expect(within(row).queryByText("x")).toBeNull();
  });
});
