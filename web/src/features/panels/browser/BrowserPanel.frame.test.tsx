import { fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { PreviewTab } from "../../../api/types";
import { BrowserPanel, BrowserView } from "./BrowserPanel";

class FakeSocket {
  onmessage: ((event: { data: string }) => void) | null = null;
  close() {}
}

const tab = (id: string, title: string, url: string, over: Partial<PreviewTab> = {}): PreviewTab => ({
  id, thread_id: "t", url, title, control: "none", recording: false, viewers: 0, width: 1280, height: 800,
  can_go_back: false, can_go_forward: false, zoom: 1, appearance: "system", mobile: false, private: false, profile: null, opened_by: "person", crashed: false, load: "idle", ...over,
});

beforeEach(() => vi.stubGlobal("WebSocket", FakeSocket));
afterEach(() => vi.unstubAllGlobals());

function serve(tabs: PreviewTab[]) {
  vi.stubGlobal("fetch", (path: string) => {
    const body = path === "/api/shell" ? { attached: false, windows: 1, facts: {} } : path.endsWith("/previews") ? tabs : {};
    return Promise.resolve(new Response(JSON.stringify(body), { status: 200 }));
  });
}

it("panel-browser: shows the page chips with a + inside the one Browser tab, the address bar and the recording cue", async () => {
  serve([
    tab("a", "Storybook", "http://localhost:5173/", { recording: true }),
    tab("b", "Acme", "http://localhost:5173/login?next=/settings"),
  ]);
  render(<BrowserView threadId="t" />);
  const chips = await screen.findByRole("tablist", { name: "Browser tabs" });
  expect(within(chips).getAllByRole("tab").map((chip) => chip.textContent)).toEqual(["Storybook", "Acme"]);
  expect(within(chips).getByRole("tab", { name: "Storybook" })).toHaveAttribute("aria-selected", "true");
  expect(within(chips).getByRole("tab", { name: "Acme" })).toHaveAttribute("aria-selected", "false");
  expect(within(chips).getByRole("button", { name: "New tab" })).toBeVisible();
  // The address bar, with back and forward off on a page that has no history and reload on.
  expect(screen.getByRole("combobox", { name: "Search or enter URL" })).toHaveValue("http://localhost:5173/");
  expect(screen.getByRole("button", { name: "Page back" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Page forward" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Reload" })).toBeEnabled();
  // The device sizes and the page's own menu sit behind More page actions.
  expect(screen.getByRole("button", { name: "More page actions" })).toBeVisible();
  // The red dot and the words while the page is being recorded, with Stop recording beside them.
  const recording = screen.getByRole("region", { name: "Page recording" });
  expect(within(recording).getByRole("status")).toHaveTextContent("Recording…");
  expect(within(recording).getByRole("button", { name: "Stop recording" })).toBeVisible();
});

it("panel-workflow-browser: restores the selected page and falls back if it closed", async () => {
  const first = tab("a", "Storybook", "http://localhost:5173/");
  serve([first, tab("b", "Acme", "http://localhost:5173/login")]);
  const selection = { current: null };
  const view = <BrowserPanel threadId="t" selection={selection} />;
  const initial = render(view);
  fireEvent.click(await screen.findByRole("tab", { name: "Acme" }));
  initial.unmount();
  const returned = render(view);
  expect(await screen.findByRole("tab", { name: "Acme" })).toHaveAttribute("aria-selected", "true");
  returned.unmount();
  serve([first]);
  render(view);
  expect(await screen.findByRole("tab", { name: "Storybook" })).toHaveAttribute("aria-selected", "true");
});
