import { act, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PreviewTab } from "../../../api/types";
import { useUi } from "../../../product/state/ui";
import { BrowserPanel } from "../browser/BrowserPanel";
import { PreviewFloat, newAgentTab } from "./PreviewFloat";

/** s-x-chat-float-on and s-x-chat-float-off: what the "Float pages agents open" setting does to the chat. */
class IdleSocket {
  onmessage: ((event: { data: string }) => void) | null = null;
  onclose: (() => void) | null = null;
  constructor(readonly url: string) {}
  close() {}
}

const tab = (over: Partial<PreviewTab> = {}): PreviewTab => ({
  id: "tab-1", thread_id: "t", url: "http://localhost:3000/", control: "none", recording: false, viewers: 1, width: 1280, height: 800,
  can_go_back: false, can_go_forward: false, title: "Agent page", zoom: 1, appearance: "system", mobile: false, private: false,
  profile: null, opened_by: "agent", crashed: false, load: "idle", ...over,
});

let tabs: PreviewTab[];
let reads: number;

beforeEach(() => {
  tabs = [];
  reads = 0;
  vi.stubGlobal("WebSocket", IdleSocket);
  vi.stubGlobal("fetch", async (input: string, init?: RequestInit) => {
    if ((init?.method ?? "GET") === "GET" && input.endsWith("/previews")) {
      reads += 1;
      return new Response(JSON.stringify(tabs), { status: 200 });
    }
    return new Response("{}", { status: 200 });
  });
  useUi.setState({ autoFloatPreview: false, previewFloat: null, panelOpen: false });
});
afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); useUi.setState({ autoFloatPreview: false, previewFloat: null, panelOpen: false }); });

describe("newAgentTab", () => {
  it("picks the newest agent tab not seen before, and never a tab the person opened", () => {
    const seen = new Set(["old"]);
    expect(newAgentTab([tab({ id: "old" }), tab({ id: "a" }), tab({ id: "b" })], seen)?.id).toBe("b");
    expect(newAgentTab([tab({ id: "p", opened_by: "person" })], seen)).toBeNull();
    expect(newAgentTab([tab({ id: "old" })], seen)).toBeNull();
  });
});

describe("Float pages agents open", () => {
  it("is off by default: nothing floats and the service is not asked", async () => {
    tabs = [tab()];
    render(<PreviewFloat threadId="t" />);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.queryByRole("complementary", { name: "Floating page" })).toBeNull();
    expect(reads).toBe(0);
  });

  it("is on: a page an agent opens floats over the chat, read-only, with Open in Browser panel and Close", async () => {
    useUi.setState({ autoFloatPreview: true });
    tabs = [tab()];
    render(<PreviewFloat threadId="t" />);
    const float = await screen.findByRole("complementary", { name: "Floating page" });
    expect(float).toHaveTextContent("Agent page");
    expect(screen.getByRole("button", { name: "Open in Browser panel" })).toBeVisible();
    expect(useUi.getState().previewFloat).toEqual({ threadId: "t", tabId: "tab-1" });
    act(() => { screen.getByRole("button", { name: "Close floating page" }).click(); });
    await waitFor(() => expect(screen.queryByRole("complementary", { name: "Floating page" })).toBeNull());
    expect(useUi.getState().previewFloat).toBeNull();
  });

  it("is on: a page the person opened does not float", async () => {
    useUi.setState({ autoFloatPreview: true });
    tabs = [tab({ opened_by: "person" })];
    render(<PreviewFloat threadId="t" />);
    await waitFor(() => expect(reads).toBeGreaterThan(0));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.queryByRole("complementary", { name: "Floating page" })).toBeNull();
  });

  it("is on: nothing floats while the Browser panel is showing", async () => {
    useUi.setState({ autoFloatPreview: true, panelOpen: true, panelTab: "browser" });
    tabs = [tab()];
    render(<PreviewFloat threadId="t" />);
    await waitFor(() => expect(reads).toBeGreaterThan(0));
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(screen.queryByRole("complementary", { name: "Floating page" })).toBeNull();
    expect(useUi.getState().previewFloat).toBeNull();
  });
});

it("shares tab reads across staggered panel and float mounts, then keeps discovering new tabs alone", async () => {
  vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
  tabs = [tab({ opened_by: "person" })];
  const panel = render(<BrowserPanel threadId="t" />);
  await screen.findByRole("tab", { name: "Agent page" });
  await act(async () => { await vi.advanceTimersByTimeAsync(450); });
  useUi.setState({ autoFloatPreview: true, previewFloat: { threadId: "t", tabId: "tab-1" } });
  const watcher = render(<PreviewFloat threadId="t" />);
  // Mount reads may coalesce. Start counting once both views display the tab.
  expect(await screen.findByRole("complementary", { name: "Floating page" })).toHaveTextContent("Agent page");
  const start = reads;
  await act(async () => { await vi.advanceTimersByTimeAsync(60_000); });
  expect(reads - start).toBe(60);
  panel.unmount();
  tabs = [tab({ id: "new", title: "New page" })];
  await act(async () => { await vi.advanceTimersByTimeAsync(3000); });
  expect(reads - start).toBe(61);
  expect(screen.getByRole("complementary", { name: "Floating page" })).toHaveTextContent("New page");
  watcher.unmount();
  await act(async () => { await vi.advanceTimersByTimeAsync(3000); });
  expect(reads - start).toBe(61);
});
