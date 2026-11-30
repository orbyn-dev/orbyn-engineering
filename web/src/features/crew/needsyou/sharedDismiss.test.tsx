import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { useConnection } from "../../../product/state/connection";
import { installMockFetch } from "../../../test-support";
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
  window.location.hash = "";
  window.localStorage.clear();
});

const DISMISS = "/api/crew/needs-you/dismiss";
const KEY = "orbyn.needsyou.dismissedStops";
const TITLE = "Stopped: its worker stopped twice";
const dismissPosts = () => vi.mocked(fetch).mock.calls.filter(([url, init]) => String(url) === DISMISS && init?.method === "POST");

async function openTwice() {
  mock.reset("crew-worker-stopped-twice");
  const user = userEvent.setup();
  const view = render(<NeedsYouInbox />);
  const list = await screen.findByRole("list", { name: "Needs you" });
  const row = await waitFor(() => {
    const found = within(list).queryAllByRole("listitem").find((one) => one.getAttribute("data-kind") === "stopped");
    expect(found).toBeDefined();
    return found!;
  });
  return { user, list, row, view };
}

describe("dismissing a shared needs-you row", () => {
  it("falls back to the browser-only hide when the service has no dismiss route", async () => {
    const { user, row } = await openTwice();
    mock.fail(DISMISS, 1, 404, "not_found", "Not found.", "POST");
    await user.click(within(row).getByRole("button", { name: `Dismiss: ${TITLE}` }));
    expect(await screen.findByText("Nothing needs you")).toBeVisible();
    expect(screen.queryByText(TITLE)).toBeNull();
    expect(dismissPosts()).toHaveLength(1);
    // The service did not take it, so this browser keeps hiding it, as before the route existed.
    expect(JSON.parse(window.localStorage.getItem(KEY) ?? "[]")).toHaveLength(1);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("keeps the row and shows the service's failure when the dismissal is refused", async () => {
    const { user, row } = await openTwice();
    mock.fail(DISMISS, 1, 500, "internal", "The dismissal could not be saved.", "POST");
    await user.click(within(row).getByRole("button", { name: `Dismiss: ${TITLE}` }));
    expect(await screen.findByRole("alert")).toHaveTextContent("The dismissal could not be saved.");
    expect(screen.getByText(TITLE)).toBeVisible();
    expect(dismissPosts()).toHaveLength(1);
    expect(window.localStorage.getItem(KEY)).toBeNull();
  });

  it("still hides a row that is not a shared service item locally, with no request", async () => {
    mock.reset("crew-tripwire");
    const user = userEvent.setup();
    render(<NeedsYouInbox />);
    const item = (await screen.findByText("Stopped · too many denials")).closest("li") as HTMLElement;
    await user.click(within(item).getByRole("button", { name: /^Dismiss/ }));
    expect(screen.queryByText("Stopped · too many denials")).toBeNull();
    expect(dismissPosts()).toHaveLength(0);
    expect(JSON.parse(window.localStorage.getItem(KEY) ?? "[]")).toHaveLength(1);
  });
});
