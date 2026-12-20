import { act, render, screen, waitFor } from "@testing-library/react";
import { beforeEach, expect, it, vi } from "vitest";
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
