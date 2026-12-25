import { useState } from "react";
import { SharedNeedsContext, type SharedNeeds } from "../sharedNeeds";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeAll, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { useConnection } from "../../../product/state/connection";
import { installMockFetch } from "../../../test-support";
import { CrewNavRow } from "../flow/live/CrewNavRow";
import { NeedsYouInbox } from "./NeedsYouInbox";
import { NeedsYouRuntime, NeedsYouShared, refreshNeedsYou } from "./NeedsYouShared";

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
const sharedReads = () => vi.mocked(fetch).mock.calls.filter(([url, init]) => String(url) === "/api/crew/needs-you" && (init?.method ?? "GET") === "GET").length;
const dismissPosts = () => vi.mocked(fetch).mock.calls.filter(([url, init]) => String(url) === "/api/crew/needs-you/dismiss" && init?.method === "POST");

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
    const before = sharedReads();
    await user.click(within(list).getByRole("button", { name: /^Dismiss/ }));
    // The dismissal is the service's, and the one reload that follows drops the row and the shared count together.
    await waitFor(() => expect(dismissPosts()).toHaveLength(1));
    expect(JSON.parse(String(dismissPosts()[0]![1]!.body))).toEqual(
      expect.objectContaining({ kind: "worker_stopped_twice", id: "7a3e91c", expected_since: expect.any(String) }),
    );
    await waitFor(() => expect(sharedReads()).toBe(before + 1));
    await waitFor(() => expect(screen.queryByLabelText(/wait.* for you/)).toBeNull());
    expect(await screen.findByText("No pending requests")).toBeVisible();
    // Nothing was remembered in this browser: the service now answers a shorter read.
    expect(window.localStorage.getItem("orbyn.needsyou.dismissedStops")).toBeNull();
  });
});

it("rechecks a cached empty Inbox before showing it and keeps one subscriber", async () => {
  mock.reset("crew-empty");
  render(<NeedsYouShared><NeedsYouInbox /></NeedsYouShared>);
  await screen.findByText("No pending requests");
  const before = sharedReads();
  mock.reset("crew-worker-stopped-twice");
  const original = vi.mocked(fetch).getMockImplementation()!;
  let release!: () => void;
  const deferred = new Promise<void>((done) => { release = done; });
  vi.mocked(fetch).mockImplementation(async (url, init) => {
    if (String(url) === "/api/crew/needs-you") await deferred;
    return original(url, init);
  });
  window.location.hash = "#/crew/inbox";
  await waitFor(() => expect(sharedReads()).toBe(before + 1));
  expect(screen.queryByText(/^No pending requests/)).toBeNull();
  expect(screen.getByText("Checking for requests…")).toBeInTheDocument();
  release();
  expect(await screen.findByRole("list", { name: "Needs you" })).toBeVisible();
  expect(sharedReads()).toBe(before + 1);
});

it("remembers the selected Inbox project scope on the sidebar link after leaving", async () => {
  mock.reset("crew-empty");
  window.location.hash = "#/crew/inbox?project=p-two";
  const view = render(
    <NeedsYouShared>
      <CrewNavRow route={{ name: "home" }} />
      <NeedsYouInbox />
    </NeedsYouShared>,
  );
  const link = await screen.findByRole("link", { name: /^Inbox/ });
  await waitFor(() => expect(link).toHaveAttribute("href", "#/crew/inbox?project=p-two"));
  act(() => {
    window.location.hash = "#/threads/t-1";
    window.dispatchEvent(new HashChangeEvent("hashchange"));
  });
  await waitFor(() => expect(link).toHaveAttribute("href", "#/crew/inbox?project=p-two"));
  view.unmount();
});

function ShellNeeds({ details }: { details: boolean }) {
  const [value, onChange] = useState<SharedNeeds | null>(null);
  return (
    <SharedNeedsContext.Provider value={value}>
      <CrewNavRow route={{ name: "home" }} />
      <NeedsYouRuntime details={details} onChange={onChange} />
      {details && <NeedsYouInbox />}
    </SharedNeedsContext.Provider>
  );
}

it("uses one notification feed for the shell badge and waits for Crew before reading details", async () => {
  mock.reset("crew-worker-stopped-twice");
  const view = render(<ShellNeeds details={false} />);
  await screen.findByLabelText("1 thing waits for you");
  const crewReads = () => vi.mocked(fetch).mock.calls.map(([url]) => String(url)).filter(url => url.startsWith("/api/crew/"));
  expect(crewReads()).toEqual(["/api/crew/needs-you"]);
  view.rerender(<ShellNeeds details />);
  await screen.findByRole("list", { name: "Needs you" });
  expect(crewReads().some(url => url.startsWith("/api/crew/autopilot/review?"))).toBe(true);
  expect(screen.getByLabelText("1 thing waits for you")).toBeVisible();
});

it("does not poll the shell count with Crew Preview disabled", () => {
  useConnection.setState({ crewPreview: false });
  render(<ShellNeeds details={false} />);
  expect(reads()).toBe(0);
  expect(screen.queryByRole("link", { name: /^Inbox/ })).toBeNull();
});

it("quietly refreshes the shell count without loading Inbox details", async () => {
  mock.reset("crew-worker-stopped-twice");
  render(<ShellNeeds details={false} />);
  await screen.findByLabelText("1 thing waits for you");
  mock.reset("crew-empty");
  act(() => refreshNeedsYou());
  await waitFor(() => expect(screen.queryByLabelText("1 thing waits for you")).toBeNull());
  expect(sharedReads()).toBe(2);
});
