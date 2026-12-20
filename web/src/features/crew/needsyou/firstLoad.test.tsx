import { act, render, screen, waitFor, within } from "@testing-library/react";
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
}, 60_000);
beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ remote: false });
  useWrites.setState({ ops: {} });
  window.location.hash = "";
  window.localStorage.clear();
});

describe("the Inbox on its first read", () => {
  it("never says No pending requests while the shared read is still on its way, then lists what it holds", async () => {
    mock.reset("crew-merge-gate-waiting");
    const real = vi.mocked(fetch).getMockImplementation()!;
    let release: () => void = () => undefined;
    const late = new Promise<void>((resolve) => { release = resolve; });
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input).includes("/api/crew/needs-you")) await late;
      return real(input, init);
    });
    render(<NeedsYouInbox />);
    // The other sources answered empty; this one has not. Real wait: nothing visible changes while it is held back.
    await waitFor(() => expect(vi.mocked(fetch).mock.calls.length).toBeGreaterThan(5));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.queryByText(/^No pending requests/)).toBeNull();
    release();
    const list = await screen.findByRole("list", { name: "Needs you" });
    await waitFor(() => expect(within(list).getAllByRole("listitem")).toHaveLength(1));
    expect(screen.queryByText(/^No pending requests/)).toBeNull();
  });
});
