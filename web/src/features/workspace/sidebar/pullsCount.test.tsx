import { act, render, screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { useConnection } from "../../../product/state/connection";
import { installMockFetch } from "../../../test-support";
import { SidebarNav } from "./SidebarChrome";

let mock: MockApi;
let pendingFetches = 0;
let fetchCount = 0;
beforeEach(() => {
  mock = installMockFetch();
  pendingFetches = 0;
  fetchCount = 0;
  const inner = globalThis.fetch;
  vi.stubGlobal("fetch", (...args: Parameters<typeof fetch>) => {
    fetchCount += 1;
    pendingFetches += 1;
    return inner(...args).finally(() => {
      pendingFetches -= 1;
    });
  });
  useConnection.setState({ remote: false, crewPreview: false });
  window.location.hash = "";
});

const waitSettled = async () => {
  await waitFor(() => expect(fetchCount).toBeGreaterThanOrEqual(2));
  await waitFor(() => expect(pendingFetches).toBe(0));
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
  });
};

const row = () => screen.getByRole("link", { name: /^Reviews/ });

describe("the Pull requests row of the left bar", () => {
  it("sidebar-pulls-count: ends in a bare number in the muted ink for the open pull requests waiting on the person", async () => {
    mock.reset("pulls");
    render(<SidebarNav route={{ name: "pulls" }} ledger={false} />);
    // In this list one pull request, in the second project's reading, asks the signed-in person for a review.
    const count = await waitFor(() => {
      const found = row().querySelector(".nav-count");
      expect(found).not.toBeNull();
      return found as HTMLElement;
    });
    expect(count).toHaveTextContent(/^1$/);
    expect(within(row()).getByLabelText("1 pull request waits for you")).toBe(count);
    expect(count).toHaveAttribute("title", "1 open pull request waiting on you");
  });

  it("sidebar-pulls-count-zero: shows no number when nothing waits on the person", async () => {
    mock.reset("pulls-none");
    render(<SidebarNav route={{ name: "pulls" }} ledger={false} />);
    await screen.findByRole("link", { name: "Reviews" });
    await waitSettled();
    expect(row().querySelector(".nav-count")).toBeNull();
    expect(row()).toHaveAccessibleName("Reviews");
  });

  it("shows no number while the count is not known: the details never came", async () => {
    mock.reset("pulls-details-failed");
    render(<SidebarNav route={{ name: "pulls" }} ledger={false} />);
    await screen.findByRole("link", { name: "Reviews" });
    await waitSettled();
    expect(row().querySelector(".nav-count")).toBeNull();
  });

  it("shows no number while the person is signed out of the forge", async () => {
    mock.reset("pulls-signed-out");
    render(<SidebarNav route={{ name: "pulls" }} ledger={false} />);
    await screen.findByRole("link", { name: "Reviews" });
    await waitSettled();
    expect(row().querySelector(".nav-count")).toBeNull();
  });
});
