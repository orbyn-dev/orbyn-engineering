import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { Thread } from "../../../../generated/Thread";
import { useWorkspace } from "../../../../product/state/workspace";
import { useConnection } from "../../../../product/state/connection";
import { installMockFetch } from "../../../../test-support";
import { needsApi } from "../api";
import { NeedsYouInbox } from "../NeedsYouInbox";
import { NeedsYouShared, refreshNeedsYou } from "../NeedsYouShared";

let mock: ReturnType<typeof installMockFetch>;
const calls = (path: string) => vi.mocked(fetch).mock.calls.filter(([url]) => String(url).split("?")[0] === path).length;
const index = "/api/crew/needs-you";
const background = "/api/crew/background";
const crews = "/api/crew/flow/crews";

beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ remote: false, crewPreview: true });
  window.location.hash = "";
  window.localStorage.clear();
});

it("reports no pending requests when every source is empty", async () => {
  mock.reset("crew-empty");
  render(<NeedsYouInbox />);
  expect(await screen.findByText("No pending requests")).toBeVisible();
  const status = screen.getByRole("status");
  expect(status.querySelector("p")).toBeNull();
  expect(screen.queryByRole("list", { name: "Needs you" })).toBeNull();
});

it("keeps a paused chat available to resume when no requests are pending", async ({ onTestFinished }) => {
  const previous = useWorkspace.getState().threads;
  onTestFinished(() => useWorkspace.setState({ threads: previous }));
  const paused = { id: "paused", title: "Check changes", project_id: "p-app",
    lifecycle: { limit: { resets_at: "2020-01-01T00:00:00Z" } } } as Thread;
  useWorkspace.setState({ threads: { paused } });
  window.location.hash = "#/crew/inbox";
  mock.reset("crew-empty");
  render(<NeedsYouInbox />);
  expect(await screen.findByText("No pending requests")).toBeVisible();
  const section = screen.getByRole("region", { name: "Paused" });
  expect(within(section).getByRole("link", { name: "Check changes" })).toBeVisible();
  expect(within(section).getByRole("button", { name: "Resume Check changes" })).toBeEnabled();
});

it("announces the wait until the stops request completes", async () => {
  mock.reset("crew-empty");
  const stops = "/api/crew/stops";
  const real = vi.mocked(fetch).getMockImplementation()!;
  let release!: () => void;
  const held = new Promise<void>((resolve) => { release = resolve; });
  vi.mocked(fetch).mockImplementation(async (input, init) => {
    if (String(input).split("?")[0] === stops) await held;
    return real(input, init);
  });
  try {
    render(<NeedsYouInbox />);
    await waitFor(() => expect(calls(stops)).toBe(1));
    expect(screen.getByRole("status")).toHaveTextContent("Checking for requests…");
  } finally {
    await act(async () => { release(); });
    vi.mocked(fetch).mockImplementation(real);
  }
  expect(await screen.findByText("No pending requests")).toBeVisible();
  expect(screen.queryByText("Checking for requests…")).toBeNull();
});

it("withholds the empty state until the only failed source recovers", async () => {
  mock.reset("crew-empty");
  mock.fail("/api/crew/stops", 1, 503, "unavailable");
  const user = userEvent.setup();
  render(<NeedsYouInbox />);
  expect(await screen.findByText("Can’t read stops. The rest is shown.")).toBeVisible();
  expect(screen.queryByText(/^No pending requests/)).toBeNull();
  await user.click(screen.getByRole("button", { name: /^Try again/ }));
  expect(await screen.findByText("No pending requests")).toBeVisible();
});

it("rechecks the index after an empty Inbox, then loads only the waiting kinds", async () => {
  mock.reset("crew-empty");
  render(<NeedsYouShared><NeedsYouInbox /></NeedsYouShared>);
  await screen.findByText("No pending requests");
  expect([calls(index), calls(background), calls(crews)]).toEqual([1, 0, 0]);

  mock.reset("crew");
  act(() => refreshNeedsYou());
  await screen.findByText("Paused: budget reached");
  expect([calls(index), calls(background), calls(crews)]).toEqual([2, 1, 0]);

  mock.reset("crew-empty");
  act(() => refreshNeedsYou());
  await screen.findByText("No pending requests");
  expect([calls(index), calls(background), calls(crews)]).toEqual([3, 1, 0]);

  mock.reset("crew-could-not-start");
  act(() => refreshNeedsYou());
  await waitFor(() => expect(document.querySelectorAll('[data-kind="could_not_start"]')).toHaveLength(2));
  expect([calls(index), calls(background), calls(crews)]).toEqual([4, 2, 1]);
});

it("keeps background decisions in their owning project when switching scopes", async () => {
  mock.reset("crew");
  window.location.hash = "#/crew/inbox?project=p-1";
  render(<NeedsYouShared><NeedsYouInbox /></NeedsYouShared>);
  await screen.findByText("Paused: budget reached");
  expect(screen.queryByText("No project assigned")).toBeNull();
  const before = calls(index);
  window.location.hash = "#/crew/inbox?project=p-two";
  await waitFor(() => expect(calls(index)).toBeGreaterThan(before));
  await waitFor(() => expect(screen.queryByText("Paused: budget reached")).toBeNull());
  window.location.hash = "#/crew/inbox";
  await screen.findByText("Paused: budget reached");
});

it.each([404, 503, "capped", "incomplete"])("falls back to direct details on a %s index", async (reason) => {
  mock.reset("crew-could-not-start");
  const original = vi.mocked(fetch).getMockImplementation()!;
  vi.mocked(fetch).mockImplementation(async (url, init) => {
    if (String(url) !== index) return original(url, init);
    if (typeof reason === "number") return Response.json({ code: "unavailable" }, { status: reason });
    const items = reason === "capped" ? Array.from({ length: 200 }, () => ({ kind: "manual_check" })) : [];
    return Response.json({ items, count: 200 });
  });
  const [runs, cards] = await Promise.all([needsApi.backgroundWaiting(), needsApi.couldNotStart()]);
  expect(runs[0]?.runs[0]?.review_waiting).toBe(true);
  expect(cards).toHaveLength(2);
  expect([calls(index), calls(background), calls(crews)]).toEqual([1, 1, 1]);
});
