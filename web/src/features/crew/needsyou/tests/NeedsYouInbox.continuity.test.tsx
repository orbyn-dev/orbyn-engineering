import { act, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useRouteFocus } from "../../../../app/shell/focus";
import type { MockApi } from "../../../../../mock/api";
import { useConnection } from "../../../../product/state/connection";
import { useRoute } from "../../../../product/state/route";
import { installMockFetch } from "../../../../test-support";
import { inApp } from "../../autopilot/approvals/test-support";
import { SharedNeedsContext } from "../../sharedNeeds";
import { NeedsYouInbox, resetInboxContinuity } from "../NeedsYouInbox";
import { useNeedsYou } from "../useNeedsYou";

let mock: MockApi;

beforeEach(async () => {
  resetInboxContinuity();
  mock = installMockFetch();
  mock.reset("crew-held-account");
  useConnection.setState({ remote: false });
  window.location.hash = "#/crew/inbox";
  window.localStorage.clear();
  vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => {
    cb(0);
    return 1;
  });
  vi.spyOn(window, "cancelAnimationFrame").mockImplementation(() => undefined);
  await inApp(false);
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function ShellHarness({ showInbox, hiddenView = false }: { showInbox: boolean; hiddenView?: boolean }) {
  return (
    <main id="main">
      <div className="main-view" hidden={hiddenView}>
        <div className="ch-body-flush">
          {showInbox ? <NeedsYouInbox /> : <div>Thread view</div>}
        </div>
      </div>
    </main>
  );
}

describe("NeedsYouInbox continuity across Inbox <-> Thread navigation", () => {
  it("keeps a targeted Team request focused when a saved filter becomes available again", async () => {
    const user = userEvent.setup();
    function TargetedInbox({ targeted, refreshed }: { targeted: boolean; refreshed?: boolean }) {
      const state = useNeedsYou(null);
      if (state.status !== "ready") return null;
      const target = state.items.find((item) => item.kind === "main");
      if (!target) return null;
      const items = targeted && !refreshed ? [target] : state.items;
      return (
        <SharedNeedsContext.Provider value={{ project: null, inboxProject: null, state: { ...state, items }, setRequestId: vi.fn() }}>
          <NeedsYouInbox key={String(targeted)} requestId={targeted ? target.id : undefined} />
        </SharedNeedsContext.Provider>
      );
    }
    const view = render(<TargetedInbox targeted={false} />);
    await user.click(await screen.findByRole("button", { name: "Approvals 3" }));
    view.rerender(<TargetedInbox targeted />);
    const row = within(screen.getByRole("list", { name: "Needs you" })).getByRole("listitem");
    expect(row).toHaveFocus();

    view.rerender(<TargetedInbox targeted refreshed />);
    expect(row).toHaveFocus();
    expect(screen.getByRole("button", { name: "Needs you 5" })).toHaveAttribute("aria-pressed", "true");

    view.rerender(<TargetedInbox targeted={false} />);
    expect(screen.getByRole("button", { name: "Approvals 3" })).toHaveAttribute("aria-pressed", "true");
  });

  it.each([0, 180])("restores the mounted Inbox to %i when Settings gives back the shared main scroller", async (position) => {
    function KeptInbox() {
      const route = useRoute();
      const state = useNeedsYou(null);
      return (
        <SharedNeedsContext.Provider value={{ project: null, inboxProject: null, state, setRequestId: vi.fn() }}>
          <ShellHarness showInbox hiddenView={route.name === "settings"} />
        </SharedNeedsContext.Provider>
      );
    }
    render(<KeptInbox />);
    const list = await screen.findByRole("list", { name: "Needs you" });
    const main = screen.getByRole("main");
    main.scrollTop = position;
    act(() => { main.dispatchEvent(new Event("scroll")); });
    const go = (hash: string) => act(() => {
      window.location.hash = hash;
      window.dispatchEvent(new HashChangeEvent("hashchange"));
    });
    go("#/settings/general");
    expect(list).not.toBeVisible();
    main.scrollTop = 95;
    act(() => { main.dispatchEvent(new Event("scroll")); });
    go("#/crew/inbox");
    expect(list).toBeVisible();
    expect(main.scrollTop).toBe(position);
    expect(main.hasAttribute("data-inbox-scroll-restored")).toBe(position > 0);
  });

  it("keeps a newer scroll when the return frame runs after opening a question thread", async () => {
    mock.reset("crew-inbox-question");
    const user = userEvent.setup();
    const view = render(<ShellHarness showInbox />);
    await user.click(await screen.findByRole("button", { name: "Questions 2" }));
    const scroller = view.container.querySelector<HTMLElement>(".ch-body-flush")!;
    scroller.scrollTop = 240;
    await user.click(screen.getByRole("button", { name: /Open thread: Asked you a question/ }));
    expect(window.location.hash).toBe("#/threads/t-question-thread");
    view.rerender(<ShellHarness showInbox={false} />);

    const frames = new Map<number, FrameRequestCallback>();
    let id = 0;
    vi.mocked(window.requestAnimationFrame).mockImplementation((cb) => {
      frames.set(++id, cb);
      return id;
    });
    vi.mocked(window.cancelAnimationFrame).mockImplementation((key) => { frames.delete(key); });
    window.location.hash = "#/crew/inbox";
    scroller.scrollTop = 0;
    view.rerender(<ShellHarness showInbox />);
    expect(await screen.findByRole("button", { name: "Questions 2" })).toHaveAttribute("aria-pressed", "true");
    expect(scroller.scrollTop).toBe(240);
    scroller.scrollTop = 95;
    act(() => {
      scroller.dispatchEvent(new Event("scroll"));
      for (const frame of [...frames.values()]) frame(0);
    });
    expect(scroller.scrollTop).toBe(95);
  });

  it.each([0, 45])("restores a clamped scroll after late rows arrive unless the reader moved to %i", async (moved) => {
    function ReturningInbox({ phase }: { phase: "first" | "away" | "partial" | "complete" }) {
      const state = useNeedsYou(null);
      if (state.status !== "ready" || state.checking) return null;
      const current = phase === "partial" ? { ...state, checking: true, items: state.items.slice(0, 1) } : state;
      return (
        <SharedNeedsContext.Provider value={{ project: null, inboxProject: null, state: current, setRequestId: vi.fn() }}>
          <ShellHarness showInbox={phase !== "away"} />
        </SharedNeedsContext.Provider>
      );
    }
    const view = render(<ReturningInbox phase="first" />);
    const main = await screen.findByRole("main");
    main.scrollTop = 180;
    view.rerender(<ReturningInbox phase="away" />);

    // A short first response cannot scroll to the saved offset, even after the first frame.
    let limit = 60;
    let offset = 0;
    Object.defineProperty(main, "scrollTop", {
      get: () => offset,
      set: (value: number) => { offset = Math.min(value, limit); },
    });
    view.rerender(<ReturningInbox phase="partial" />);
    expect(main.scrollTop).toBe(60);
    if (moved) main.scrollTop = moved;
    act(() => { main.dispatchEvent(new Event("scroll")); });
    limit = 300;
    view.rerender(<ReturningInbox phase="complete" />);
    expect(main.scrollTop).toBe(moved || 180);
  });

  it("preserves active filter and scroll position across unmount and remount per project scope", async () => {
    const user = userEvent.setup();
    const view = render(<ShellHarness showInbox />);
    const main = document.getElementById("main")!;
    const scroller = main.querySelector<HTMLElement>(".ch-body-flush")!;

    await screen.findByRole("list", { name: "Needs you" });
    await user.click(screen.getByRole("button", { name: "Approvals 3" }));
    expect(screen.getByRole("button", { name: "Approvals 3" })).toHaveAttribute("aria-pressed", "true");
    expect(within(screen.getByRole("list", { name: "Needs you" })).getAllByRole("listitem")).toHaveLength(3);

    main.scrollTop = 180;
    scroller.scrollTop = 240;
    act(() => {
      main.dispatchEvent(new Event("scroll"));
      scroller.dispatchEvent(new Event("scroll"));
    });

    // Simulate navigating away to a Thread (unmounts Inbox) and then returning to Inbox.
    view.rerender(<ShellHarness showInbox={false} />);
    expect(screen.getByText("Thread view")).toBeVisible();

    main.scrollTop = 0;
    scroller.scrollTop = 0;
    view.rerender(<ShellHarness showInbox />);
    await screen.findByRole("list", { name: "Needs you" });
    expect(screen.getByRole("button", { name: "Approvals 3" })).toHaveAttribute("aria-pressed", "true");
    expect(within(screen.getByRole("list", { name: "Needs you" })).getAllByRole("listitem")).toHaveLength(3);
    expect(main.scrollTop).toBe(180);
    expect(scroller.scrollTop).toBe(240);

    // Switching to a specific project scope does not inherit the __all__ filter or scroll.
    view.rerender(<ShellHarness showInbox={false} />);
    window.location.hash = "#/crew/inbox?project=p-other";
    window.dispatchEvent(new HashChangeEvent("hashchange"));
    main.scrollTop = 0;
    scroller.scrollTop = 50;
    view.rerender(<ShellHarness showInbox />);
    await screen.findByRole("list", { name: "Needs you" });
    const filterBar = screen.getByRole("group", { name: "Filter the inbox" });
    expect(within(filterBar).getByRole("button", { name: /^Needs you/ })).toHaveAttribute("aria-pressed", "true");
    expect(within(filterBar).getByRole("button", { name: /^Approvals/ })).toHaveAttribute("aria-pressed", "false");
    expect(scroller.scrollTop).toBe(0);
  });

  it("does not overwrite or restore Inbox scroll while .main-view is hidden behind Settings", async () => {
    const view = render(<ShellHarness showInbox />);
    const main = document.getElementById("main")!;
    const scroller = main.querySelector<HTMLElement>(".ch-body-flush")!;

    await screen.findByRole("list", { name: "Needs you" });
    main.scrollTop = 180;
    scroller.scrollTop = 240;
    act(() => {
      main.dispatchEvent(new Event("scroll"));
      scroller.dispatchEvent(new Event("scroll"));
    });

    // Opening Settings marks .main-view hidden and scrolls/resets #main.
    view.rerender(<ShellHarness showInbox hiddenView />);
    main.scrollTop = 0;
    act(() => {
      main.dispatchEvent(new Event("scroll"));
    });
    main.scrollTop = 95;
    act(() => {
      main.dispatchEvent(new Event("scroll"));
    });

    // Returning from Thread while visible still restores Inbox's pre-Settings scroll positions.
    view.rerender(<ShellHarness showInbox={false} />);
    main.scrollTop = 0;
    scroller.scrollTop = 0;
    view.rerender(<ShellHarness showInbox />);
    await screen.findByRole("list", { name: "Needs you" });
    expect(main.scrollTop).toBe(180);
    expect(scroller.scrollTop).toBe(240);

    // Mounting while .main-view is hidden skips restoring onto #main.
    view.rerender(<ShellHarness showInbox={false} hiddenView />);
    main.scrollTop = 40;
    view.rerender(<ShellHarness showInbox hiddenView />);
    await waitFor(() => expect(main.querySelector(".ny-list")).not.toBeNull());
    expect(main.scrollTop).toBe(40);
    expect(main).not.toHaveAttribute("data-inbox-scroll-restored");
  });

  it("does not clobber main.scrollTop in useRouteFocus when returning to #/crew/inbox with restored scroll", () => {
    const main = document.createElement("main");
    main.id = "main";
    main.tabIndex = -1;
    const title = document.createElement("h1");
    title.setAttribute("data-page-title", "");
    title.tabIndex = -1;
    title.textContent = "Inbox";
    main.append(title);
    document.body.append(main);

    const ref = { current: main };
    const view = renderHook(
      (props: { key: string; name: string; ready: boolean; covered: string }) =>
        useRouteFocus(props.key, props.name, props.ready, ref, props.covered),
      { initialProps: { key: "#/threads/t-1", name: "thread", ready: true, covered: "#/threads/t-1" } },
    );

    main.scrollTop = 220;
    main.setAttribute("data-inbox-scroll-restored", "true");
    view.rerender({ key: "#/crew/inbox", name: "crew", ready: true, covered: "#/crew/inbox" });
    expect(main.scrollTop).toBe(220);

    // Other routes still reset scrollTop to 0.
    main.removeAttribute("data-inbox-scroll-restored");
    view.rerender({ key: "#/usage", name: "usage", ready: true, covered: "#/usage" });
    expect(main.scrollTop).toBe(0);

    main.remove();
  });

  it("preserves saved scroll across in-place ready -> loading -> ready transitions with ResizeObserver active", async () => {
    vi.stubGlobal("ResizeObserver", class { observe() {} unobserve() {} disconnect() {} });
    function ReloadingInbox({ loading }: { loading: boolean }) {
      const state = useNeedsYou(null);
      const current = loading ? ({ status: "loading" } as const) : state;
      return (
        <SharedNeedsContext.Provider value={{ project: null, inboxProject: null, state: current, setRequestId: vi.fn() }}>
          <ShellHarness showInbox />
        </SharedNeedsContext.Provider>
      );
    }
    const view = render(<ReloadingInbox loading={false} />);
    await screen.findByRole("list", { name: "Needs you" });
    const main = document.getElementById("main")!;
    main.scrollTop = 180;
    act(() => { main.dispatchEvent(new Event("scroll")); });

    view.rerender(<ReloadingInbox loading />);
    main.scrollTop = 0;
    view.rerender(<ReloadingInbox loading={false} />);
    await screen.findByRole("list", { name: "Needs you" });
    expect(main.scrollTop).toBe(180);
  });
});
