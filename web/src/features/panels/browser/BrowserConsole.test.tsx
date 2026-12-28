import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PreviewConsoleEntry, PreviewTab } from "../../../api/types";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useUi } from "../../../product/state/ui";
import { setViewportWidth } from "../../../test-support";
import { BrowserPanel } from "./BrowserPanel";
import { useBrowserPanels } from "./browserPanels";

class FakeSocket {
  onmessage: ((event: { data: string }) => void) | null = null;
  close() {}
}

const sampleEntries = (): PreviewConsoleEntry[] => [
  { id: 1, level: "log", text: "GET /login 200", ts_ms: new Date(2026, 0, 1, 14, 2, 11).getTime() },
  {
    id: 2,
    level: "warn",
    text: "warn · Cookie without SameSite",
    ts_ms: new Date(2026, 0, 1, 14, 2, 11).getTime(),
    source: "auth.ts:8",
  },
  { id: 3, level: "info", text: "Session restored", ts_ms: new Date(2026, 0, 1, 14, 2, 12).getTime() },
  {
    id: 4,
    level: "error",
    text: "TypeError: next is undefined",
    ts_ms: new Date(2026, 0, 1, 14, 2, 13).getTime(),
    source: "redirect.ts:16",
  },
];

function serve(consoleEntries: PreviewConsoleEntry[] = sampleEntries()) {
  let current = [...consoleEntries];
  const calls: { method: string; path: string }[] = [];
  const tab = (): PreviewTab => ({
    id: "one",
    thread_id: "t1",
    url: "http://localhost:5173/login?next=/settings",
    title: "Acme",
    control: "none",
    recording: false,
    viewers: 0,
    width: 1280,
    height: 800,
    can_go_back: false,
    can_go_forward: false,
    zoom: 1,
    appearance: "system",
    mobile: false,
    private: false,
    profile: null,
    opened_by: "person",
    crashed: false,
    load: "idle",
    console: current,
  });
  vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
    const method = init?.method ?? "GET";
    calls.push({ method, path });
    if (method === "DELETE" && path.endsWith("/console")) {
      current = [];
      return new Response(null, { status: 204 });
    }
    const body = path === "/api/shell"
      ? { attached: false, windows: 1, facts: {} }
      : path.endsWith("/previews")
      ? [tab()]
      : {};
    return new Response(JSON.stringify(body), { status: 200 });
  });
  return {
    calls,
    pushEntry(entry: PreviewConsoleEntry) {
      current = [...current, entry];
    },
  };
}

beforeEach(() => {
  useBrowserPanels.setState({ moved: {} });
  useComposerChips.setState({ chips: {}, reviewDrafts: {} });
  useUi.setState({ toasts: [] });
  vi.stubGlobal("WebSocket", FakeSocket);
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

describe("x-browser-console", () => {
  it("shows the error count badge, toggles the read-only console drawer, and filters by level", async () => {
    const user = userEvent.setup();
    serve();
    render(<BrowserPanel threadId="t1" />);

    const toggle = await screen.findByRole("button", { name: "Browser console (1 error)" });
    expect(toggle).toHaveAttribute("aria-pressed", "false");
    expect(toggle.querySelector(".browser-console-badge")).toHaveTextContent("1");
    expect(screen.queryByRole("region", { name: "Browser console" })).toBeNull();

    await user.click(toggle);
    expect(toggle).toHaveAttribute("aria-pressed", "true");

    const drawer = screen.getByRole("region", { name: "Browser console" });
    const log = within(drawer).getByRole("log", { name: "Console output" });
    expect(within(log).getAllByRole("listitem")).toHaveLength(4);
    expect(log.querySelector('[data-level="error"]')).toHaveTextContent("TypeError: next is undefined");
    expect(log.querySelector('[data-level="error"]')).toHaveTextContent("redirect.ts:16");
    expect(log.querySelector('[data-level="warn"]')).toHaveTextContent("warn · Cookie without SameSite");

    const filters = within(drawer).getByRole("group", { name: "Filter console messages" });
    await user.click(within(filters).getByRole("button", { name: "Errors 1" }));
    expect(within(log).getAllByRole("listitem")).toHaveLength(1);
    expect(within(log).getByText("TypeError: next is undefined")).toBeVisible();

    await user.click(within(filters).getByRole("button", { name: "Warnings 1" }));
    expect(within(log).getAllByRole("listitem")).toHaveLength(1);
    expect(within(log).getByText("warn · Cookie without SameSite")).toBeVisible();

    await user.click(within(filters).getByRole("button", { name: "Info 2" }));
    expect(within(log).getAllByRole("listitem")).toHaveLength(2);
    expect(within(log).getByText("GET /login 200")).toBeVisible();
    expect(within(log).getByText("Session restored")).toBeVisible();

    await user.click(within(filters).getByRole("button", { name: "All 4" }));
    expect(within(log).getAllByRole("listitem")).toHaveLength(4);

    await user.click(within(drawer).getByRole("button", { name: "Close console" }));
    expect(screen.queryByRole("region", { name: "Browser console" })).toBeNull();
  });

  it("clears console logs via DELETE .../console and shows empty states", async () => {
    const user = userEvent.setup();
    const { calls, pushEntry } = serve();
    render(<BrowserPanel threadId="t1" />);

    await user.click(await screen.findByRole("button", { name: "Browser console (1 error)" }));
    const drawer = screen.getByRole("region", { name: "Browser console" });
    await user.click(within(drawer).getByRole("button", { name: "Clear console" }));

    await waitFor(() =>
      expect(calls.some((call) => call.method === "DELETE" && call.path === "/api/threads/t1/previews/one/console")).toBe(true),
    );
    expect(within(drawer).getByText("No console messages.")).toBeVisible();
    expect(within(drawer).getByRole("button", { name: "Clear console" })).toBeDisabled();
    expect(within(drawer).getByRole("button", { name: "Copy" })).toBeDisabled();
    expect(within(drawer).getByRole("button", { name: "Send error to the agent" })).toBeDisabled();

    await user.click(within(drawer).getByRole("button", { name: "Errors 0" }));
    expect(within(drawer).getByText("No console errors.")).toBeVisible();

    pushEntry({ id: 5, level: "error", text: "Late error", ts_ms: new Date(2026, 0, 1, 14, 2, 15).getTime() });
    await user.click(screen.getByRole("button", { name: "Reload" }));
    expect(await within(drawer).findByText("Late error")).toBeVisible();
  });

  it("reverts the optimistic clear and shows a failed toast when DELETE .../console fails", async () => {
    const user = userEvent.setup();
    serve();
    const originalFetch = globalThis.fetch;
    let resolveDelete!: (response: Response) => void;
    vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
      if ((init?.method ?? "GET") === "DELETE" && path.endsWith("/console")) {
        return new Promise<Response>((resolve) => {
          resolveDelete = resolve;
        });
      }
      return originalFetch(path, init);
    });
    render(<BrowserPanel threadId="t1" />);

    await user.click(await screen.findByRole("button", { name: "Browser console (1 error)" }));
    const drawer = screen.getByRole("region", { name: "Browser console" });
    await user.click(within(drawer).getByRole("button", { name: "Clear console" }));

    // Optimistically hidden while DELETE is still in flight.
    expect(within(drawer).getByText("No console messages.")).toBeVisible();
    expect(within(drawer).queryByText("TypeError: next is undefined")).toBeNull();

    resolveDelete(
      new Response(JSON.stringify({ code: "internal", message: "Console clear failed." }), {
        status: 500,
        headers: { "Content-Type": "application/json" },
      }),
    );

    await waitFor(() =>
      expect(useUi.getState().toasts).toContainEqual(
        expect.objectContaining({
          text: "Couldn't clear console. Console clear failed.",
          kind: "failed",
        }),
      ),
    );
    expect(within(drawer).getByText("TypeError: next is undefined")).toBeVisible();
    expect(within(drawer).getAllByRole("listitem")).toHaveLength(4);
  });

  it("restores all entries when overlapping DELETE .../console calls fail (#1 before #2)", async () => {
    const user = userEvent.setup();
    const { pushEntry } = serve();
    const originalFetch = globalThis.fetch;
    const pendingDeletes: Array<(response: Response) => void> = [];
    vi.stubGlobal("fetch", async (path: string, init?: RequestInit) => {
      if ((init?.method ?? "GET") === "DELETE" && path.endsWith("/console")) {
        return new Promise<Response>((resolve) => {
          pendingDeletes.push(resolve);
        });
      }
      return originalFetch(path, init);
    });
    render(<BrowserPanel threadId="t1" />);

    await user.click(await screen.findByRole("button", { name: "Browser console (1 error)" }));
    const drawer = screen.getByRole("region", { name: "Browser console" });

    // Start first clear (entries 1..4) and leave it pending.
    await user.click(within(drawer).getByRole("button", { name: "Clear console" }));
    await waitFor(() => expect(pendingDeletes).toHaveLength(1));
    expect(within(drawer).getByText("No console messages.")).toBeVisible();

    // A new entry arrives while clear #1 is in flight; trigger clear #2 (entry 5).
    pushEntry({ id: 5, level: "error", text: "Late overlapping error", ts_ms: new Date(2026, 0, 1, 14, 2, 15).getTime() });
    await user.click(screen.getByRole("button", { name: "Reload" }));
    expect(await within(drawer).findByText("Late overlapping error")).toBeVisible();

    await user.click(within(drawer).getByRole("button", { name: "Clear console" }));
    await waitFor(() => expect(pendingDeletes).toHaveLength(2));
    expect(within(drawer).getByText("No console messages.")).toBeVisible();

    const failResponse = () =>
      new Response(JSON.stringify({ code: "internal", message: "Server error." }), {
        status: 500,
        headers: { "Content-Type": "application/json" },
      });

    // Fail #1 first: entries stay hidden while #2 is still in flight.
    pendingDeletes[0]!(failResponse());
    await waitFor(() =>
      expect(useUi.getState().toasts).toContainEqual(
        expect.objectContaining({ text: "Couldn't clear console. Server error.", kind: "failed" }),
      ),
    );
    expect(within(drawer).getByText("No console messages.")).toBeVisible();

    // Fail #2 second: all 5 entries must return (none stuck hidden behind clear #1's watermark).
    pendingDeletes[1]!(failResponse());
    expect(await within(drawer).findByText("TypeError: next is undefined")).toBeVisible();
    expect(within(drawer).getByText("Late overlapping error")).toBeVisible();
    expect(within(drawer).getAllByRole("listitem")).toHaveLength(5);
  });

  it("copies filtered logs and sends the latest error to the thread composer without auto-sending", async () => {
    const user = userEvent.setup();
    const writeText = vi.fn(async (_text: string) => undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    const { calls } = serve();
    render(<BrowserPanel threadId="t1" />);

    await user.click(await screen.findByRole("button", { name: "Browser console (1 error)" }));
    const drawer = screen.getByRole("region", { name: "Browser console" });

    await user.click(within(drawer).getByRole("button", { name: "Copy" }));
    expect(writeText).toHaveBeenCalledTimes(1);
    expect(writeText.mock.calls[0]?.[0]).toContain("TypeError: next is undefined (redirect.ts:16)");
    expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Console copied");

    await user.click(within(drawer).getByRole("button", { name: "Send error to the agent" }));
    const chips = useComposerChips.getState().chips.t1 ?? [];
    expect(chips).toHaveLength(1);
    expect(chips[0]).toMatchObject({
      kind: "terminal",
      title: "Browser console",
    });
    if (chips[0]?.kind === "terminal") {
      expect(chips[0].output).toContain("TypeError: next is undefined");
      expect(chips[0].output).toContain("http://localhost:5173/login?next=/settings");
    }
    expect(useUi.getState().toasts.map((toast) => toast.text)).toContain("Console error added to your message");
    expect(calls.some((call) => call.path.includes("/runs"))).toBe(false);

    Object.defineProperty(navigator, "clipboard", { value: undefined, configurable: true });
  });

  it("omits the error badge when there are no errors and keeps scroll containment and narrow wrap CSS", async () => {
    const priorWidth = window.innerWidth;
    setViewportWidth(320);
    try {
      const user = userEvent.setup();
      serve([{ id: 1, level: "info", text: "Ready", ts_ms: new Date(2026, 0, 1, 9, 0, 0).getTime() }]);
      render(<BrowserPanel threadId="t1" />);

      const toggle = await screen.findByRole("button", { name: "Browser console" });
      expect(toggle.querySelector(".browser-console-badge")).toBeNull();
      await user.click(toggle);
      const drawer = screen.getByRole("region", { name: "Browser console" });
      expect(within(drawer).getByRole("button", { name: "Send error to the agent" })).toBeDisabled();

      const css = readFileSync(join(process.cwd(), "src/features/panels/browser/BrowserConsole.css"), "utf8");
      expect(css).toMatch(/\.browser-console-log\s*\{[^}]*overflow-y:\s*auto;[^}]*overscroll-behavior:\s*contain;/s);
      expect(css).toMatch(/\.browser-console-head\s*\{[^}]*flex-wrap:\s*wrap;/s);
      expect(css).toMatch(/\.browser-console-text\s*\{[^}]*overflow-wrap:\s*anywhere;/s);
    } finally {
      Object.defineProperty(window, "innerWidth", { configurable: true, writable: true, value: priorWidth });
    }
  });

  it("restores focus to .browser-console-log on Clear console and to ConsoleToggle on Close console", async () => {
    const user = userEvent.setup();
    serve();
    render(<BrowserPanel threadId="t1" />);

    const toggle = await screen.findByRole("button", { name: "Browser console (1 error)" });
    await user.click(toggle);
    const drawer = screen.getByRole("region", { name: "Browser console" });
    const log = within(drawer).getByRole("log", { name: "Console output" });
    expect(log).toHaveAttribute("tabindex", "0");

    await user.click(within(drawer).getByRole("button", { name: "Clear console" }));
    expect(log).toHaveFocus();

    await user.click(within(drawer).getByRole("button", { name: "Close console" }));
    expect(screen.getByRole("button", { name: /^Browser console/ })).toHaveFocus();
  });
});
