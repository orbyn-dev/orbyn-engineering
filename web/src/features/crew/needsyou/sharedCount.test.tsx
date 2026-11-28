import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { useConnection } from "../../../product/state/connection";
import { installMockFetch } from "../../../test-support";
import { CrewNavRow } from "../flow/live/CrewNavRow";
import { NeedsYouInbox } from "./NeedsYouInbox";
import { NeedsYouShared } from "./NeedsYouShared";

let mock: MockApi;
beforeAll(async () => {
  installMockFetch();
  await import("../../../app/App");
}, 60_000);
beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ remote: false, crewPreview: true });
  window.location.hash = "";
  window.localStorage.clear();
});

const reads = () => vi.mocked(fetch).mock.calls.filter(([url]) => String(url).includes("/api/crew/needs-you")).length;

describe("the sidebar's Crew count and the Inbox", () => {
  it("show one number from one read, and both change at once when a row is dismissed", async () => {
    mock.reset("crew-worker-stopped-twice");
    const user = userEvent.setup();
    // What the Inbox alone asks of the service, to compare with the pair.
    const alone = render(<NeedsYouShared><NeedsYouInbox /></NeedsYouShared>);
    await screen.findByRole("list", { name: "Needs you" });
    const inboxReads = reads();
    alone.unmount();
    vi.mocked(fetch).mockClear();
    render(
      <NeedsYouShared>
        <CrewNavRow route={{ name: "home" }} />
        <NeedsYouInbox />
      </NeedsYouShared>,
    );
    const list = await screen.findByRole("list", { name: "Needs you" });
    const count = await screen.findByLabelText("1 thing waits for you");
    expect(within(list).getAllByRole("listitem")).toHaveLength(1);
    expect(count).toHaveTextContent("1");
    // One read feeds both: the sidebar's count adds no read of its own.
    expect(reads()).toBe(inboxReads);
    await user.click(within(list).getByRole("button", { name: /^Dismiss/ }));
    await waitFor(() => expect(screen.queryByLabelText(/wait.* for you/)).toBeNull());
    expect(await screen.findByText("Nothing needs you")).toBeVisible();
  });
});
