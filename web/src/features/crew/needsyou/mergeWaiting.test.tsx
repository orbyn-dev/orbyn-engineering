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
  mock.reset("crew-merge-waiting");
  const user = userEvent.setup();
  render(<NeedsYouInbox />);
  const list = await screen.findByRole("list", { name: "Needs you" });
  const row = await waitFor(() => {
    const found = within(list).queryAllByRole("listitem").find((one) => one.getAttribute("data-kind") === "review");
    expect(found).toBeDefined();
    return found!;
  });
  return { user, list, row };
}

// needs-one-source-inbox row 3: a merge that landed and waits for the person's review decision (merge_waiting) is a Reviews row.
describe("a merge that waits for the person's review (merge_waiting)", () => {
  it("is a Reviews row with the service's sentence and Open in the Review queue alone, not dismissible", async () => {
    const { row } = await open();
    expect(row).toHaveTextContent("A merge that waits");
    expect(row).toHaveTextContent("Task rotate-key");
    expect(row).toHaveTextContent("A merge needs your decision.");
    expect(within(row).getAllByRole("button").map((one) => one.textContent)).toEqual(["Open in the Review queue"]);
  });

  it("counts in the Reviews chip and the inbox total", async () => {
    const { list } = await open();
    const bar = screen.getByRole("group", { name: "Filter the inbox" });
    expect(within(bar).getByRole("button", { name: "Reviews 1" })).toBeVisible();
    expect(within(bar).getByRole("button", { name: "Needs you 1" })).toBeVisible();
    expect(within(list).getAllByRole("listitem")).toHaveLength(1);
  });

  it("Open in the Review queue goes to the Review tab and sends nothing", async () => {
    const { user, row } = await open();
    await user.click(within(row).getByRole("button", { name: /Open in the Review queue/ }));
    expect(window.location.hash).toBe("#/crew/review");
    expect(posts()).toHaveLength(0);
  });
});
