import { render, screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { useConnection } from "../../../product/state/connection";
import { CrewNavRow } from "../flow/live/CrewNavRow";
import { NeedsYouInbox } from "./NeedsYouInbox";
import { NeedsYouShared } from "./NeedsYouShared";
import { openInboxRow, posts, setupNeedsYouTest } from "./tests/test-support";

const ctx = setupNeedsYouTest();
const open = () => openInboxRow(ctx.mock, "crew-merge-waiting", "merge");

// needs-one-source-inbox, row 3: a merge that landed and waits for the person's review is a Merges row of the one field.
describe("a merge that landed and waits for the person's review (merge_waiting)", () => {
  it("is a Merges row named by the queue's merge, with the design's line and Open in Activity alone", async () => {
    const { row } = await open();
    expect(row).toHaveTextContent("Follow the next parameter after sign-in");
    expect(row).toHaveTextContent("claude · Sonnet 5.5 · Medium risk");
    expect(row).toHaveTextContent("The merge waits for you");
    expect(within(row).getAllByRole("button").map((one) => one.textContent)).toEqual(["Open in Activity"]);
  });

  it("counts in the Merges chip and the inbox total", async () => {
    const { list } = await open();
    const bar = screen.getByRole("group", { name: "Filter the inbox" });
    expect(within(bar).getByRole("button", { name: "Merges 1" })).toBeVisible();
    expect(within(bar).getByRole("button", { name: "Needs you 1" })).toBeVisible();
    expect(within(list).getAllByRole("listitem")).toHaveLength(1);
  });

  it("opens Activity filtered to Reviewer and sends nothing", async () => {
    const { user, row } = await open();
    await user.click(within(row).getByRole("button", { name: /Open in Activity/ }));
    expect(window.location.hash).toBe("#/crew/activity?filter=reviewer&task=task-merge");
    expect(posts()).toHaveLength(0);
  });
});

// One landed merge that waits is one row: the field names it once, and the Review queue's own read of the same merge, which the
// watch found broken with the cause not certain, does not draw a second row for it.
describe("a merge that waits and whose break the crew was not certain of", () => {
  async function openBroken() {
    ctx.mock.reset("crew-merge-waiting-broken");
    useConnection.setState({ crewPreview: true });
    render(<NeedsYouShared><CrewNavRow route={{ name: "home" }} /><NeedsYouInbox /></NeedsYouShared>);
    const list = await screen.findByRole("list", { name: "Needs you" });
    await screen.findByLabelText("1 thing waits for you");
    return list;
  }

  it("is one Inbox row, with the merge's wait and the break in its words", async () => {
    const list = await openBroken();
    const rows = within(list).getAllByRole("listitem");
    expect(rows).toHaveLength(1);
    expect(rows[0]).toHaveTextContent("The merge waits for you");
    expect(rows[0]).toHaveTextContent("Main broke and the cause isn’t certain");
    expect(rows[0]).toHaveTextContent("Nothing has been reverted");
    expect(within(rows[0]!).getAllByRole("button").map((one) => one.textContent)).toEqual(["Open in Activity"]);
  });

  it("counts once in the chips and once in the sidebar's Crew count", async () => {
    await openBroken();
    const bar = screen.getByRole("group", { name: "Filter the inbox" });
    expect(within(bar).getByRole("button", { name: "Needs you 1" })).toBeVisible();
    expect(within(bar).getByRole("button", { name: "Merges 1" })).toBeVisible();
    expect(within(bar).queryByRole("button", { name: /^Main/ })).toBeNull();
    expect(document.querySelector(".fv-nav-count")).toHaveTextContent("1");
  });
});
