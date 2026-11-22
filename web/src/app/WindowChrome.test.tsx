import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { WindowChrome, useWindowChrome } from "./WindowChrome";

const state = { supported: true, enabled: true, maximized: false, fullscreen: false, generation: "1" };
const win = window as unknown as { __TAURI_INTERNALS__?: { invoke: ReturnType<typeof vi.fn> } };
afterEach(() => { delete win.__TAURI_INTERNALS__; });
function Toolbar() {
  const chrome = useWindowChrome();
  return chrome ? <header {...chrome.dragProps}><button>Interactive</button><WindowChrome chrome={chrome} /></header> : null;
}
it("keeps browser UI free of caption controls", async () => {
  render(<Toolbar />); expect(screen.queryByRole("button", { name: "Close window" })).toBeNull();
});
it("uses native maximize state after OS resize and closes through the existing close action", async () => {
  const invoke = vi.fn(async () => state); win.__TAURI_INTERNALS__ = { invoke };
  render(<Toolbar />);
  fireEvent.click(await screen.findByRole("button", { name: "Maximize window" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("window_chrome", { request: { action: "toggle_maximize" } }));
  act(() => window.dispatchEvent(new CustomEvent("orbyn-window-chrome", { detail: { ...state, maximized: true } })));
  expect(screen.getByRole("button", { name: "Restore window" })).toBeInTheDocument();
  fireEvent.click(screen.getByRole("button", { name: "Close window" }));
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("window_chrome", { request: { action: "close" } }));
});
it("never drags interactive controls but delegates empty toolbar presses and context menus to native", async () => {
  const invoke = vi.fn<(command: string, args: { request: { action: string } }) => Promise<typeof state>>(async () => state); win.__TAURI_INTERNALS__ = { invoke };
  const { container } = render(<Toolbar />); await screen.findByRole("button", { name: "Close window" });
  invoke.mockClear();
  fireEvent.mouseDown(screen.getByText("Interactive"), { button: 0 });
  expect(invoke.mock.calls.some(([, args]) => args.request.action === "drag")).toBe(false);
  fireEvent.mouseDown(container.querySelector("header")!, { button: 0 });
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("window_chrome", { request: { action: "drag" } }));
  fireEvent.contextMenu(container.querySelector("header")!);
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("window_chrome", { request: { action: "system_menu" } }));
});
it("F10 opens the native menu and cancellation returns focus to Menu", async () => {
  let finish!: (value: typeof state) => void;
  const invoke = vi.fn(async (_: string, args: { request: { action: string } }) => args.request.action === "app_menu" ? new Promise<typeof state>(resolve => { finish = resolve; }) : state);
  win.__TAURI_INTERNALS__ = { invoke };
  render(<Toolbar />); await screen.findByRole("button", { name: "Close window" });
  fireEvent.keyDown(document, { key: "F10" });
  await waitFor(() => expect(screen.getByRole("button", { name: "App menu" })).toHaveAttribute("aria-expanded", "true"));
  await act(async () => finish(state));
  expect(screen.getByRole("button", { name: "App menu" })).toHaveFocus();
});

it("does not replace a newer OS state with a delayed initial status response", async () => {
  let finish!: (value: typeof state) => void;
  const invoke = vi.fn(() => new Promise<typeof state>(resolve => { finish = resolve; }));
  win.__TAURI_INTERNALS__ = { invoke };
  render(<Toolbar />);
  await waitFor(() => expect(invoke).toHaveBeenCalled());
  act(() => window.dispatchEvent(new CustomEvent("orbyn-window-chrome", { detail: { ...state, maximized: true } })));
  expect(screen.getByRole("button", { name: "Restore window" })).toBeInTheDocument();
  await act(async () => finish(state));
  expect(screen.getByRole("button", { name: "Restore window" })).toBeInTheDocument();
});
it("keeps the native frame until controls have mounted before asking to enable chrome", async () => {
  const invoke = vi.fn(async (_: string, args: { request: { action: string } }) => {
    if (args.request.action === "ready") expect(screen.getByRole("button", { name: "Close window" })).toBeInTheDocument();
    return args.request.action === "status" ? { ...state, enabled: false } : state;
  });
  win.__TAURI_INTERNALS__ = { invoke };
  render(<Toolbar />);
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("window_chrome", { request: { action: "ready", generation: "1" } }));
});

it("releases native chrome for its observed document when the toolbar unmounts", async () => {
  const invoke = vi.fn(async () => state); win.__TAURI_INTERNALS__ = { invoke };
  const { unmount } = render(<Toolbar />); await screen.findByRole("button", { name: "Close window" });
  unmount();
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("window_chrome", { request: { action: "release", generation: "1" } }));
});
