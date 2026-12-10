import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { useConnection } from "../../../product/state/connection";
import { installMockFetch } from "../../../test-support";
import { useWrites } from "../writes/store";
import { NeedsYouInbox } from "./NeedsYouInbox";

let mock: MockApi;
beforeAll(async () => {
  installMockFetch();
  await import("../../../app/App");
  // App's first import is the cold module graph of the whole app; under a full-suite run it passes the 10 s default hook timeout.
}, 60_000);
beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ remote: false });
  useWrites.setState({ ops: {} });
  window.location.hash = "";
  window.localStorage.clear();
});

const posts = () => vi.mocked(fetch).mock.calls.filter(([, init]) => init?.method === "POST");

async function open() {
  mock.reset("crew-merge-gate-waiting");
  const user = userEvent.setup();
  render(<NeedsYouInbox />);
  const list = await screen.findByRole("list", { name: "Needs you" });
  const row = await waitFor(() => {
    const found = within(list).queryAllByRole("listitem").find((one) => one.getAttribute("data-kind") === "merge");
    expect(found).toBeDefined();
    return found!;
  });
  return { user, list, row };
}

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
