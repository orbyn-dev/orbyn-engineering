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

async function open(scenario: `crew-${string}` = "crew-manual-check") {
  mock.reset(scenario);
  const user = userEvent.setup();
  render(<NeedsYouInbox />);
  const list = await screen.findByRole("list", { name: "Needs you" });
  const row = await waitFor(() => {
    const found = within(list).queryAllByRole("listitem").find((one) => one.getAttribute("data-kind") === "manual_check");
    expect(found).toBeDefined();
    return found!;
  });
  return { user, list, row };
}

// needs-one-source-inbox-manual-check: the field's `manual_check` kind is one task row with one action.
describe("a task held on a check only a person can make (manual_check)", () => {
  it("is one row: the task's name, its id, the item's reason and Open the check alone, with no Dismiss", async () => {
    const { row } = await open();
    expect(row).toHaveTextContent("Check the redirect on a real phone");
    expect(row).toHaveTextContent("Task task-9c41");
    expect(row).toHaveTextContent("Open the redirect on a phone and read the banner.");
    expect(within(row).getAllByRole("button").map((one) => one.textContent)).toEqual(["Open the check"]);
    expect(within(row).queryByRole("button", { name: /Dismiss/ })).toBeNull();
  });

  it("says the service's fixed sentence when the item has no reason of its own", async () => {
    const { row } = await open("crew-manual-check-no-reason");
    expect(row).toHaveTextContent("A check only a person can make is waiting.");
  });

  it("counts under Needs you only: no chip of its own, no waiting time, risk or path", async () => {
    const { list, row } = await open();
    const bar = screen.getByRole("group", { name: "Filter the inbox" });
    expect(within(bar).getAllByRole("button").map((one) => one.textContent)).toEqual(["Needs you 1"]);
    expect(within(list).getAllByRole("listitem")).toHaveLength(1);
    expect(row.querySelector(".ny-tag")).toBeNull();
  });

  it("Open the check goes to the task page and writes nothing", async () => {
    const { user, row } = await open();
    await user.click(within(row).getByRole("button", { name: /Open the check/ }));
    expect(window.location.hash).toBe("#/crew/flow/task/task-9c41");
    expect(posts()).toHaveLength(0);
  });
});
