import { screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { openInboxRow, posts, setupNeedsYouTest } from "./tests/test-support";

const ctx = setupNeedsYouTest();
const open = () => openInboxRow(ctx.mock, "crew-merge-gate-waiting", "merge");

// needs-one-source-inbox and needs-one-source-merge-gate-waiting: the field's twelfth kind is a Merges row.
describe("a merge the queue holds for the person's release (merge_gate_waiting)", () => {
  it("is a Merges row with the task, the service's sentence and Open the merge alone, not dismissible", async () => {
    const { row } = await open();
    expect(row).toHaveTextContent("Rotate the signing key");
    expect(row).toHaveTextContent("claude · Opus 5.5");
    expect(row).toHaveTextContent("A merge waits for your release.");
    expect(within(row).getAllByRole("button").map((one) => one.textContent)).toEqual(["Open the merge"]);
  });

  it("counts in the Merges chip and the inbox total", async () => {
    const { list } = await open();
    const bar = screen.getByRole("group", { name: "Filter the inbox" });
    expect(within(bar).getByRole("button", { name: "Merges 1" })).toBeVisible();
    expect(within(bar).getByRole("button", { name: "Needs you 1" })).toBeVisible();
    expect(within(list).getAllByRole("listitem")).toHaveLength(1);
  });

  it("Open the merge goes to Activity for the task and sends nothing", async () => {
    const { user, row } = await open();
    await user.click(within(row).getByRole("button", { name: /Open the merge/ }));
    expect(window.location.hash).toBe("#/crew/activity?task=rotate-key");
    expect(posts()).toHaveLength(0);
  });
});
