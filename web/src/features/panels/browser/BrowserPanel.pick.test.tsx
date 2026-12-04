import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { PreviewTab } from "../../../api/types";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useUi } from "../../../product/state/ui";
import { Toasts } from "../../../product/ui/Toasts";
import { BrowserPanel } from "./BrowserPanel";
import { useBrowserPanels } from "./browserPanels";

/** A socket that hands out a picture only when the test sends one. */
class FakeSocket {
  static last: FakeSocket | null = null;
  onmessage: ((event: { data: string }) => void) | null = null;
  onclose: (() => void) | null = null;
  constructor() {
    FakeSocket.last = this;
  }
  close() {}
}

const tab: PreviewTab = {
  id: "one", thread_id: "t", url: "http://localhost:5173/login?next=/settings", title: "Acme", control: "none", recording: false, viewers: 1,
  width: 800, height: 600, can_go_back: false, can_go_forward: false, zoom: 1, appearance: "system",
  mobile: false, private: false, profile: null, opened_by: "person", crashed: false, load: "idle",
};

beforeEach(() => {
  useBrowserPanels.setState({ moved: {} });
  useComposerChips.setState({ chips: {} });
  useUi.setState({ toasts: [] });
  vi.stubGlobal("WebSocket", FakeSocket);
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  FakeSocket.last = null;
});

it("x-browser-pick: Pick an element is pressed while picking, and a click on the page adds that element to the thread and ends the pick", async () => {
  const picks: unknown[] = [];
  vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
    const json = (value: unknown) => new Response(JSON.stringify(value), { status: 200 });
    if (path === "/api/shell") return json({ attached: false, windows: 1, facts: {} });
    if (path.endsWith("/previews")) return json([tab]);
    if (path.endsWith("/pick")) {
      picks.push(JSON.parse(String(init?.body)));
      return json({ selector: "button.primary", text: "Sign in", html: "<button class=\"primary\">Sign in</button>" });
    }
    return json({});
  });
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue({ width: 800, height: 600, top: 0, left: 0, right: 800, bottom: 600, x: 0, y: 0, toJSON: () => ({}) } as DOMRect);
  const user = userEvent.setup();
  render(<><BrowserPanel threadId="t" /><Toasts /></>);
  const pick = await screen.findByRole("button", { name: "Pick an element" });
  expect(pick).toHaveAttribute("aria-pressed", "false");
  await user.click(pick);
  expect(pick).toHaveAttribute("aria-pressed", "true");
  await waitFor(() => expect(FakeSocket.last?.onmessage).toBeTypeOf("function"));
  act(() => FakeSocket.last?.onmessage?.({ data: "AAAA" }));
  const page = await screen.findByRole("img", { name: /^Page at/ });
  expect(page.closest(".browser-stage")).toHaveAttribute("data-picking");
  fireEvent.click(page, { clientX: 200, clientY: 150 });
  expect(await screen.findByText("Element added to your message")).toBeInTheDocument();
  expect(picks).toEqual([{ x: 200, y: 150 }]);
  expect(useComposerChips.getState().chips["t"]).toEqual([
    expect.objectContaining({ kind: "annotation", url: "http://localhost:5173/login?next=/settings", selector: "button.primary", text: "Sign in" }),
  ]);
  expect(pick).toHaveAttribute("aria-pressed", "false");
  expect(page.closest(".browser-stage")).not.toHaveAttribute("data-picking");
});
