import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { useEffect, useRef, useState } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

interface Probe {
  mounts: number;
  starts: number;
  cleanups: number;
  active: number;
  timers: number;
  peak: number;
}

const fresh = (): Probe => ({ mounts: 0, starts: 0, cleanups: 0, active: 0, timers: 0, peak: 0 });
let threadProbe = fresh();
let crewProbe = fresh();

/** Stands in for ThreadView/Inbox: local state, one subscription and one timer. */
function Surface({ name, probe }: { name: string; probe: Probe }) {
  const mounted = useRef(false);
  if (!mounted.current) {
    mounted.current = true;
    probe.mounts += 1;
  }
  const [count, setCount] = useState(0);
  useEffect(() => {
    probe.starts += 1;
    probe.active += 1;
    probe.timers += 1;
    probe.peak = Math.max(probe.peak, probe.active);
    const timer = window.setInterval(() => undefined, 60_000);
    return () => {
      window.clearInterval(timer);
      probe.cleanups += 1;
      probe.active -= 1;
      probe.timers -= 1;
    };
  }, [probe]);
  return (
    <section>
      <h1 data-page-title>{name}</h1>
      <button type="button" onClick={() => setCount((value) => value + 1)}>{name} count {count}</button>
    </section>
  );
}

const stopStream = vi.fn();
beforeEach(async () => {
  stopStream.mockClear();
  vi.spyOn(await import("../../../api/sse"), "followThread").mockReturnValue(stopStream);
  threadProbe = fresh();
  crewProbe = fresh();
  vi.doMock("../../../features/thread", () => ({
    ThreadView: ({ id }: { id: string }) => <Surface name={`Thread ${id}`} probe={threadProbe} />,
  }));
  vi.doMock("../../../features/crew/autopilot/approvals/CrewSurface", () => ({
    CrewSurface: ({ tab }: { tab: string }) => <Surface name={`Crew ${tab}`} probe={crewProbe} />,
  }));
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.doUnmock("../../../features/thread");
  vi.doUnmock("../../../features/crew/autopilot/approvals/CrewSurface");
  vi.resetModules();
});

it("keeps ThreadView and CrewSurface mounted with their state and one live subscription across Chat and Inbox", async () => {
  const { followThread } = await import("../../../api/sse");
  const onScreen = vi.fn();
  const { RouteView } = await import("../routes");
  const chat = (id: string) => <RouteView route={{ name: "thread", id }} needsProject={false} onScreen={onScreen} />;
  const inbox = () => <RouteView route={{ name: "crew", tab: "inbox" }} needsProject={false} onScreen={onScreen} />;

  const view = render(chat("t-one"));
  const threadHeading = await screen.findByRole("heading", { name: "Thread t-one" });
  await waitFor(() => expect(onScreen).toHaveBeenCalledWith("#/threads/t-one"));
  expect(threadHeading).toBeVisible();
  expect(followThread).toHaveBeenCalledTimes(1);
  expect(stopStream).not.toHaveBeenCalled();
  expect(threadProbe).toMatchObject({ mounts: 1, active: 1, starts: 1, timers: 1, peak: 1 });
  const threadButton = screen.getByRole("button", { name: "Thread t-one count 0" });
  fireEvent.click(threadButton);
  fireEvent.click(threadButton);
  expect(threadButton).toHaveTextContent("Thread t-one count 2");

  onScreen.mockClear();
  view.rerender(inbox());
  const crewHeading = await screen.findByRole("heading", { name: "Crew inbox" });
  expect(crewHeading).toBeVisible();
  expect(stopStream).toHaveBeenCalledTimes(1);
  await waitFor(() => expect(onScreen).toHaveBeenCalledWith("#/crew/inbox"));
  expect(onScreen.mock.calls.map(([key]) => key)).toEqual(["#/crew/inbox"]);
  // The hidden thread is out of the accessibility tree, tab order and DOM queries while its state stays.
  expect(screen.queryByRole("heading", { name: "Thread t-one" })).toBeNull();
  expect(threadHeading.closest("[hidden]")).not.toBeNull();
  expect(threadHeading.closest("[inert]")).not.toBeNull();
  expect(threadProbe).toMatchObject({ mounts: 1, active: 0, timers: 0, starts: 1, cleanups: 1, peak: 1 });
  expect(crewProbe).toMatchObject({ mounts: 1, active: 1, timers: 1, starts: 1, peak: 1 });
  const crewButton = screen.getByRole("button", { name: "Crew inbox count 0" });
  fireEvent.click(crewButton);
  fireEvent.click(crewButton);

  onScreen.mockClear();
  view.rerender(chat("t-one"));
  expect(await screen.findByRole("heading", { name: "Thread t-one" })).toBe(threadHeading);
  expect(screen.getByRole("button", { name: "Thread t-one count 2" })).toBe(threadButton);
  expect(threadButton).toBeVisible();
  expect(followThread).toHaveBeenCalledTimes(2);
  expect(followThread).toHaveBeenLastCalledWith("t-one", expect.anything());
  expect(stopStream).toHaveBeenCalledTimes(1);
  await waitFor(() => expect(onScreen).toHaveBeenCalledWith("#/threads/t-one"));
  expect(onScreen.mock.calls.map(([key]) => key)).toEqual(["#/threads/t-one"]);
  expect(screen.queryByRole("heading", { name: "Crew inbox" })).toBeNull();
  expect(threadProbe).toMatchObject({ mounts: 1, active: 1, timers: 1, starts: 2, cleanups: 1, peak: 1 });
  expect(crewProbe).toMatchObject({ mounts: 1, active: 0, timers: 0, starts: 1, cleanups: 1, peak: 1 });

  view.rerender(inbox());
  expect(await screen.findByRole("heading", { name: "Crew inbox" })).toBe(crewHeading);
  expect(screen.getByRole("button", { name: "Crew inbox count 2" })).toBe(crewButton);
  expect(stopStream).toHaveBeenCalledTimes(2);
  expect(threadProbe).toMatchObject({ mounts: 1, active: 0, timers: 0, starts: 2, cleanups: 2, peak: 1 });
  expect(crewProbe).toMatchObject({ mounts: 1, active: 1, timers: 1, starts: 2, cleanups: 1, peak: 1 });
});

it("replaces the thread for another thread while the hidden Inbox keeps its state", async () => {
  const onScreen = vi.fn();
  const { RouteView } = await import("../routes");
  const chat = (id: string) => <RouteView route={{ name: "thread", id }} needsProject={false} onScreen={onScreen} />;
  const inbox = () => <RouteView route={{ name: "crew", tab: "inbox" }} needsProject={false} onScreen={onScreen} />;

  const view = render(chat("t-one"));
  fireEvent.click(await screen.findByRole("button", { name: "Thread t-one count 0" }));
  view.rerender(inbox());
  const crewButton = await screen.findByRole("button", { name: "Crew inbox count 0" });
  fireEvent.click(crewButton);

  view.rerender(chat("t-two"));
  expect(await screen.findByRole("heading", { name: "Thread t-two" })).toBeVisible();
  expect(screen.queryByRole("heading", { name: "Thread t-one", hidden: true })).toBeNull();
  expect(threadProbe).toMatchObject({ mounts: 2, active: 1, starts: 2, cleanups: 1, peak: 1 });
  expect(crewProbe).toMatchObject({ mounts: 1, active: 0, starts: 1, cleanups: 1 });
  view.rerender(inbox());
  expect(await screen.findByRole("button", { name: "Crew inbox count 1" })).toBe(crewButton);
  expect(crewProbe).toMatchObject({ mounts: 1, active: 1, starts: 2, peak: 1 });
});

it("releases both surfaces when another address opens and mounts fresh ones on return", async () => {
  const onScreen = vi.fn();
  const { RouteView } = await import("../routes");
  const chat = (id: string) => <RouteView route={{ name: "thread", id }} needsProject={false} onScreen={onScreen} />;
  const inbox = () => <RouteView route={{ name: "crew", tab: "inbox" }} needsProject={false} onScreen={onScreen} />;

  const view = render(chat("t-one"));
  fireEvent.click(await screen.findByRole("button", { name: "Thread t-one count 0" }));
  view.rerender(inbox());
  await screen.findByRole("heading", { name: "Crew inbox" });
  view.rerender(<RouteView route={{ name: "not-found", path: "missing" }} needsProject={false} onScreen={onScreen} />);
  expect(screen.getByRole("heading", { level: 1, name: "Page not found" })).toBeVisible();
  expect(screen.queryByRole("heading", { name: "Thread t-one", hidden: true })).toBeNull();
  expect(screen.queryByRole("heading", { name: "Crew inbox", hidden: true })).toBeNull();
  expect(threadProbe).toMatchObject({ mounts: 1, active: 0, timers: 0, cleanups: 1, peak: 1 });
  expect(crewProbe).toMatchObject({ mounts: 1, active: 0, timers: 0, cleanups: 1, peak: 1 });

  view.rerender(chat("t-one"));
  expect(await screen.findByRole("button", { name: "Thread t-one count 0" })).toBeInTheDocument();
  expect(screen.queryByRole("heading", { name: "Crew inbox", hidden: true })).toBeNull();
  expect(threadProbe).toMatchObject({ mounts: 2, active: 1, timers: 1, starts: 2, peak: 1 });
});
