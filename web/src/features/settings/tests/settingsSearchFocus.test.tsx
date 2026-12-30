import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useEffect, useRef, useState } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useRouteFocus } from "../../../app/shell/focus";
import { routeHref, useRoute } from "../../../product/state/route";
import { useUi } from "../../../product/state/ui";
import { installMockFetch } from "../../../test-support";
import { SettingsPage } from "../SettingsPage";

function RoutedSettingsWithFocus() {
  const route = useRoute();
  const mainRef = useRef<HTMLDivElement>(null);
  const screenKey = routeHref(route);
  const [readyKey, setReadyKey] = useState<string | null>(null);
  useEffect(() => { setReadyKey(screenKey); }, [screenKey]);
  useRouteFocus(screenKey, route.name, readyKey === screenKey, mainRef, "#/new");
  if (route.name !== "settings") return null;
  return <div id="main" ref={mainRef} tabIndex={-1}><SettingsPage section={route.section} unknown={route.unknown} row={route.row} onClose={() => undefined} /></div>;
}

function stubPageWidth(width: number) {
  class StubResizeObserver {
    constructor(private readonly cb: ResizeObserverCallback) {}
    observe(target: Element) { if (target.classList.contains("settings-page")) this.cb([{ target, contentRect: { width } } as ResizeObserverEntry], this as unknown as ResizeObserver); }
    unobserve() {}
    disconnect() {}
  }
  vi.stubGlobal("ResizeObserver", StubResizeObserver);
}

function deferAppPowerQueries() {
  const pending: (() => void)[] = [];
  const base = vi.mocked(fetch).getMockImplementation()!;
  vi.mocked(fetch).mockImplementation((input, init) => {
    const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
    if (url.endsWith("/api/settings/preferences/query") && typeof init?.body === "string" && (JSON.parse(init.body) as { keys?: string[] }).keys?.includes("background_activity_profile")) {
      return new Promise<Response>((resolve) => { pending.push(() => { void base(input, init).then(resolve); }); });
    }
    return base(input, init);
  });
  const flushQueries = async () => { while (pending.length > 0) { const next = pending.shift()!; await act(async () => { next(); await Promise.resolve(); }); } };
  return { flushQueries, pending };
}

function gateInfoToMacOs() {
  let release!: () => void;
  const gate = new Promise<void>((r) => { release = r; });
  let calls = 0;
  const base = vi.mocked(fetch).getMockImplementation()!;
  vi.mocked(fetch).mockImplementation(async (input, init) => {
    const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
    if (!url.endsWith("/api/info")) return base(input, init);
    const idx = ++calls;
    if (idx >= 2) await gate;
    const res = await base(input, init);
    return new Response(JSON.stringify({ ...((await res.json()) as Record<string, unknown>), platform: idx === 1 ? "linux" : "macos" }), { status: res.status, headers: { "Content-Type": "application/json" } });
  });
  return () => release();
}

let scrollSpy: ReturnType<typeof vi.spyOn>;
beforeEach(() => { installMockFetch(); window.location.hash = ""; scrollSpy = vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(() => undefined); });
afterEach(() => { scrollSpy.mockRestore(); vi.unstubAllGlobals(); vi.restoreAllMocks(); });

async function openProvidersAndSearch(user: ReturnType<typeof userEvent.setup>, width: number, query: string, optionLabel: string, method: "keyboard" | "pointer") {
  stubPageWidth(width);
  window.location.hash = "#/settings/providers/default-model";
  const view = render(<RoutedSettingsWithFocus />);
  await screen.findByRole("heading", { level: 1, name: "Providers & Models" });
  if (width < 768) await user.click(await screen.findByRole("button", { name: "Search settings" }));
  await user.type(await screen.findByRole("combobox", { name: "Search settings" }), query);
  const option = await screen.findByRole("option", { name: optionLabel });
  if (method === "pointer") { await user.click(option); return view; }
  const options = within(screen.getByRole("listbox", { name: "Search results" })).getAllByRole("option");
  for (let i = 0; i < options.indexOf(option); i += 1) await user.keyboard("{ArrowDown}");
  expect(option).toHaveAttribute("data-active", "true");
  await user.keyboard("{Enter}");
  return view;
}

async function expectRowUnanchoredAndFocusKept(keptEl: HTMLElement) {
  const row = (await screen.findByText("Activity profile")).closest(".setting-line")!;
  await act(async () => { await new Promise<void>((r) => requestAnimationFrame(() => requestAnimationFrame(() => r()))); });
  expect(row).not.toHaveFocus();
  expect(row).not.toHaveAttribute("data-anchored");
  expect(keptEl).toHaveFocus();
}

describe("Settings search destination focus and reveal (UX-629)", () => {
  it.each([
    ["Activity profile", "Activity profile · General", "general-activity-profile", "keyboard", 390],
    ["Activity profile", "Activity profile · General", "general-activity-profile", "pointer", 390],
    ["Activity profile", "Activity profile · General", "general-activity-profile", "pointer", 1400],
    ["Keep the computer awake during runs", "Keep the computer awake during runs · General", "general-keep-the-computer-awake-during-runs", "keyboard", 390],
    ["Keep the computer awake during runs", "Keep the computer awake during runs · General", "general-keep-the-computer-awake-during-runs", "pointer", 1400],
  ] as const)("focuses %s via %s at %dpx through H1 heading focus and App & power remount", async (query, label, rowId, method, width) => {
    const releaseInfo = gateInfoToMacOs();
    const { flushQueries } = deferAppPowerQueries();
    await openProvidersAndSearch(userEvent.setup(), width, query, label, method);
    await waitFor(() => expect(screen.getByRole("heading", { level: 1, name: "General" })).toHaveFocus());
    await flushQueries();
    let firstRow!: HTMLElement;
    await waitFor(() => { firstRow = document.getElementById(rowId)!; expect(firstRow).toHaveFocus(); });
    await act(async () => { releaseInfo(); });
    await waitFor(() => expect(firstRow.isConnected).toBe(false));
    await flushQueries();
    await waitFor(() => {
      const settled = document.getElementById(rowId);
      expect(settled).not.toBe(firstRow);
      expect(settled).toHaveFocus();
      expect(settled).toHaveAttribute("data-anchored", "true");
    });
    expect(scrollSpy).toHaveBeenCalled();
  });

  it("recovers when target node detaches between MutationObserver callback and animation frame", async () => {
    const frameQueue: FrameRequestCallback[] = [];
    const rafSpy = vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb) => frameQueue.push(cb));
    const cafSpy = vi.spyOn(window, "cancelAnimationFrame").mockImplementation((id) => { if (id > 0 && id <= frameQueue.length) frameQueue[id - 1] = () => undefined; });
    const flushFrames = () => act(async () => { while (frameQueue.length > 0) frameQueue.shift()!(performance.now()); });
    try {
      const releaseInfo = gateInfoToMacOs();
      const { flushQueries } = deferAppPowerQueries();
      await openProvidersAndSearch(userEvent.setup(), 390, "Activity profile", "Activity profile · General", "pointer");
      await screen.findByRole("heading", { level: 1, name: "General" });
      await flushQueries();
      const firstNode = document.getElementById("general-activity-profile")!;
      await act(async () => { releaseInfo(); });
      await waitFor(() => expect(firstNode.isConnected).toBe(false));
      await flushFrames();
      await flushQueries();
      await flushFrames();
      expect(document.getElementById("general-activity-profile")).not.toBe(firstNode);
      expect(document.getElementById("general-activity-profile")).toHaveFocus();
      expect(document.getElementById("general-activity-profile")).toHaveAttribute("data-anchored", "true");
    } finally { rafSpy.mockRestore(); cafSpy.mockRestore(); }
  });

  it("focuses Welcome steps on search and direct links under reduced motion", async () => {
    useUi.getState().setPrefs({ welcomeDone: true, welcomeHistoryDone: false });
    vi.stubGlobal("matchMedia", vi.fn((q: string) => ({ matches: q.includes("prefers-reduced-motion"), media: q, onchange: null, addEventListener: () => undefined, removeEventListener: () => undefined, addListener: () => undefined, removeListener: () => undefined, dispatchEvent: () => false })));
    const searchView = await openProvidersAndSearch(userEvent.setup(), 390, "Welcome steps", "Welcome steps · General", "keyboard");
    await waitFor(() => expect(document.getElementById("general-welcome-steps")).toHaveFocus());
    expect(document.getElementById("general-welcome-steps")).toHaveAttribute("data-anchored", "true");
    searchView.unmount();

    for (const [hash, id] of [["#/settings/general/activity-profile", "general-activity-profile"], ["#/settings/general/keep-the-computer-awake-during-runs", "general-keep-the-computer-awake-during-runs"], ["#/settings/general/welcome-steps", "general-welcome-steps"]] as const) {
      stubPageWidth(1400);
      window.location.hash = hash;
      const directView = render(<RoutedSettingsWithFocus />);
      await waitFor(() => { expect(document.getElementById(id)).toHaveFocus(); expect(document.getElementById(id)).toHaveAttribute("data-anchored", "true"); });
      directView.unmount();
    }
  });

  it.each(["pointer", "focus", "keydown"] as const)("cancels pending target focus immediately on deliberate %s move", async (kind) => {
    const { flushQueries } = deferAppPowerQueries();
    const user = userEvent.setup();
    if (kind === "pointer") await openProvidersAndSearch(user, 1400, "Activity profile", "Activity profile · General", "pointer");
    else { stubPageWidth(1400); window.location.hash = "#/settings/general/activity-profile"; render(<RoutedSettingsWithFocus />); }
    await screen.findByRole("heading", { level: 1, name: "General" });
    let kept: HTMLElement;
    if (kind === "pointer") { kept = screen.getByRole("button", { name: "Return to workspace" }); await user.click(kept); kept.focus(); }
    else if (kind === "focus") { kept = await screen.findByRole("link", { name: "General" }); act(() => { kept.focus(); }); }
    else { await user.keyboard("{Tab}"); kept = document.activeElement as HTMLElement; expect(kept).not.toBe(document.body); }
    await flushQueries();
    await expectRowUnanchoredAndFocusKept(kept);
  });

  it("stops observing after bounded timeout if target row never mounts", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      stubPageWidth(1400);
      const { flushQueries, pending } = deferAppPowerQueries();
      window.location.hash = "#/settings/general/activity-profile";
      render(<RoutedSettingsWithFocus />);
      await act(async () => { await Promise.resolve(); });
      expect(screen.getByRole("heading", { level: 1, name: "General" })).toBeInTheDocument();
      const main = document.getElementById("main")!;
      expect(main).toHaveFocus();
      expect(pending.length).toBeGreaterThan(0);
      expect(document.getElementById("general-activity-profile")).toBeNull();
      await act(async () => { await vi.advanceTimersByTimeAsync(4_500); });
      expect(document.getElementById("general-activity-profile")).toBeNull();
      vi.useRealTimers();
      await flushQueries();
      await expectRowUnanchoredAndFocusKept(main);
    } finally { vi.useRealTimers(); }
  });
});
