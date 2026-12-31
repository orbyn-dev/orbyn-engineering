import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../mock/api";
import type { Project } from "../api/types";
import { runHandlers } from "../product/shell/shortcuts";
import { useWorkspace } from "../product/state/workspace";
import { installMockFetch, withTauriBridge } from "../test-support";
import { TitleBar } from "./TitleBar";
import { WindowControls } from "./WindowControls";

const shell = vi.hoisted(() => ({ attached: true }));

vi.mock("../api/shell", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../api/shell")>();
  return {
    ...actual,
    inDesktopApp: () => shell.attached,
    readShellStatus: async () => ({ attached: shell.attached }),
    onShellChange: () => () => undefined,
  };
});

let mock: MockApi;

beforeEach(() => {
  mock = installMockFetch();
  shell.attached = true;
});

afterEach(() => {
  withTauriBridge();
  shell.attached = true;
  vi.restoreAllMocks();
});

it("shows window controls only for the Windows desktop frame", async () => {
  mock.patchInfo({ platform: "windows" });
  const windows = render(<TitleBar layout="wide" navShown />);
  expect(await screen.findByRole("button", { name: "Minimize" })).toBeInTheDocument();
  expect(windows.container.querySelector(".titlebar")).toHaveAttribute("data-frame", "windows");
  expect(windows.container.querySelector(".titlebar")).not.toHaveAttribute("data-lights");
  expect(windows.container.querySelector(".titlebar-brand")).toBeNull();
  expect(windows.container.textContent).not.toContain("Orbyn Engineering");
  windows.unmount();

  shell.attached = false;
  const browser = render(<TitleBar layout="wide" navShown />);
  expect(browser.container.querySelector(".titlebar")).not.toHaveAttribute("data-frame");
  expect(screen.queryByRole("button", { name: "Minimize" })).toBeNull();
  expect(browser.container.querySelector(".titlebar-brand")).toBeNull();
  browser.unmount();

  shell.attached = true;
  mock.patchInfo({ platform: "macos" });
  const mac = render(<TitleBar layout="wide" navShown />);
  await waitFor(() => expect(mac.container.querySelector(".titlebar")).toHaveAttribute("data-lights"));
  expect(screen.queryByRole("button", { name: "Minimize" })).toBeNull();
});

it("titles each titlebar icon button, with its key on this platform", async () => {
  const platform = vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
  const windows = render(<TitleBar layout="wide" navShown />);
  expect(await screen.findByRole("button", { name: "Hide sidebar" })).toHaveAttribute("title", "Hide sidebar (Ctrl+B)");
  expect(screen.getByRole("button", { name: "Back" })).toHaveAttribute("title", "Back (Ctrl+[)");
  expect(screen.getByRole("button", { name: "Forward" })).toHaveAttribute("title", "Forward (Ctrl+])");
  windows.unmount();

  platform.mockReturnValue("MacIntel");
  render(<TitleBar layout="wide" navShown={false} />);
  expect(await screen.findByRole("button", { name: "Show sidebar" })).toHaveAttribute("title", "Show sidebar (⌘B)");
  expect(screen.getByRole("button", { name: "Back" })).toHaveAttribute("title", "Back (⌘[)");
  expect(screen.getByRole("button", { name: "Forward" })).toHaveAttribute("title", "Forward (⌘])");
});

it("reads each tooltip shortcut from the saved keymap when a command is remapped", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
  mock.setKeybindings({
    path: "~/.orbyn/keybindings.json",
    rules: [
      { key: "alt+b", command: "sidebar.toggle", when: null, remove: false, custom: true, default_keys: ["mod+b"] },
      { key: "alt+left", command: "navigation.back", when: "!terminalFocus", remove: false, custom: true, default_keys: ["mod+["] },
      { key: "alt+right", command: "navigation.forward", when: "!terminalFocus", remove: false, custom: true, default_keys: ["mod+]"] },
    ],
    issues: [],
    conflicts: [],
  });
  render(<TitleBar layout="wide" navShown />);
  await waitFor(() => expect(screen.getByRole("button", { name: "Hide sidebar" })).toHaveAttribute("title", "Hide sidebar (Alt+B)"));
  expect(screen.getByRole("button", { name: "Back" })).toHaveAttribute("title", "Back (Alt+←)");
  expect(screen.getByRole("button", { name: "Forward" })).toHaveAttribute("title", "Forward (Alt+→)");
});

it("says no key for a command whose key the person removed, and follows a remap while the bar stays mounted", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
  const view = (rules: Array<{ key: string; command: string; remove: boolean }>) => ({
    path: "~/.orbyn/keybindings.json",
    rules: rules.map((rule) => ({ ...rule, when: null, custom: true, default_keys: [] })),
    issues: [],
    conflicts: [],
  });
  mock.setKeybindings(view([{ key: "mod+b", command: "sidebar.toggle", remove: true }, { key: "mod+[", command: "navigation.back", remove: true }]));
  render(<TitleBar layout="wide" navShown />);
  await waitFor(() => expect(screen.getByRole("button", { name: "Hide sidebar" })).toHaveAttribute("title", "Hide sidebar"));
  expect(screen.getByRole("button", { name: "Back" })).toHaveAttribute("title", "Back");
  // Forward is not named by the saved keys, so it keeps its built-in key.
  expect(screen.getByRole("button", { name: "Forward" })).toHaveAttribute("title", "Forward (Ctrl+])");

  mock.setKeybindings(view([{ key: "alt+b", command: "sidebar.toggle", remove: false }]));
  act(() => { runHandlers("keybindings.reload"); });
  await waitFor(() => expect(screen.getByRole("button", { name: "Hide sidebar" })).toHaveAttribute("title", "Hide sidebar (Alt+B)"));
  expect(screen.getByRole("button", { name: "Back" })).toHaveAttribute("title", "Back (Ctrl+[)");
});

it("sends each window control's command to the shell", async () => {
  const invoke = vi.fn(async () => undefined);
  withTauriBridge(invoke);
  const user = userEvent.setup();
  render(<WindowControls />);

  await user.click(screen.getByRole("button", { name: "Minimize" }));
  await user.click(screen.getByRole("button", { name: "Maximize" }));
  await user.click(screen.getByRole("button", { name: "Close" }));

  expect(invoke).toHaveBeenCalledWith("plugin:window|minimize");
  expect(invoke).toHaveBeenCalledWith("plugin:window|toggle_maximize");
  expect(invoke).toHaveBeenCalledWith("plugin:window|close");
});

it("shows Restore when the shell says the window is already maximized", async () => {
  withTauriBridge(async (command: string) => (command === "plugin:window|is_maximized" ? true : undefined));
  render(<WindowControls />);
  expect(await screen.findByRole("button", { name: "Restore" })).toBeInTheDocument();
});

it("shows Restore while maximized and reads the state again on resize", async () => {
  let maximized = false;
  const invoke = vi.fn(async (command: string) => (command === "plugin:window|is_maximized" ? maximized : undefined));
  withTauriBridge(invoke);
  render(<WindowControls />);
  await waitFor(() => expect(invoke).toHaveBeenCalledWith("plugin:window|is_maximized"));
  expect(screen.getByRole("button", { name: "Maximize" })).toBeInTheDocument();

  maximized = true;
  fireEvent(window, new Event("resize"));
  expect(await screen.findByRole("button", { name: "Restore" })).toBeInTheDocument();

  maximized = false;
  fireEvent(window, new Event("resize"));
  expect(await screen.findByRole("button", { name: "Maximize" })).toBeInTheDocument();
});

it("sends the Maximize rect in device pixels (CSS pixels times the zoomed ratio) on mount and clears it on unmount", async () => {
  vi.stubGlobal("devicePixelRatio", 2);
  const box = { x: 12, y: 0, width: 46, height: 32, top: 0, right: 58, bottom: 32, left: 12, toJSON: () => ({}) } as DOMRect;
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue(box);
  const invoke = vi.fn(async () => false);
  withTauriBridge(invoke);
  const controls = render(<WindowControls />);

  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("window_set_maximize_rect", {
      rect: { x: 24, y: 0, width: 92, height: 64 },
    }),
  );

  controls.unmount();
  expect(invoke).toHaveBeenCalledWith("window_set_maximize_rect", { rect: null });
});

it("marks the controls inactive while the window has no focus", () => {
  withTauriBridge(async () => false);
  render(<WindowControls />);
  const controls = screen.getByRole("group", { name: "Window controls" });
  expect(controls).not.toHaveAttribute("data-inactive");
  fireEvent.blur(window);
  expect(controls).toHaveAttribute("data-inactive");
  fireEvent.focus(window);
  expect(controls).not.toHaveAttribute("data-inactive");
});

it("re-measures the Maximize rect when the display scale changes without a resize", async () => {
  vi.stubGlobal("devicePixelRatio", 2);
  const box = { x: 12, y: 0, width: 46, height: 32, top: 0, right: 58, bottom: 32, left: 12, toJSON: () => ({}) } as DOMRect;
  vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockReturnValue(box);
  // Each query the effect watches, with the listeners it registered on it.
  const queries: Array<{ query: string; listeners: Array<EventListenerOrEventListenerObject> }> = [];
  vi.spyOn(window, "matchMedia").mockImplementation((query: string): MediaQueryList => {
    const watched = { query, listeners: [] as Array<EventListenerOrEventListenerObject> };
    queries.push(watched);
    return {
      matches: false,
      media: query,
      onchange: null,
      addEventListener: (_type: string, listener: EventListenerOrEventListenerObject | null) => {
        if (listener) watched.listeners.push(listener);
      },
      removeEventListener: (_type: string, listener: EventListenerOrEventListenerObject | null) => {
        if (listener) watched.listeners = watched.listeners.filter((each) => each !== listener);
      },
      addListener: () => undefined,
      removeListener: () => undefined,
      dispatchEvent: () => false,
    };
  });
  const invoke = vi.fn(async () => false);
  withTauriBridge(invoke);
  const controls = render(<WindowControls />);

  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("window_set_maximize_rect", {
      rect: { x: 24, y: 0, width: 92, height: 64 },
    }),
  );
  const atTwo = queries.find((each) => each.query === "(resolution: 2dppx)");
  expect(atTwo).toBeTruthy();

  // The scale changes and nothing else does: no resize event and no change to the button's CSS box,
  // so only the ratio query can say that the device-pixel rectangle the shell reads has moved.
  vi.stubGlobal("devicePixelRatio", 3);
  act(() => atTwo!.listeners.forEach((listener) => {
    const event = new Event("change");
    if (typeof listener === "function") listener(event);
    else listener.handleEvent(event);
  }));

  await waitFor(() =>
    expect(invoke).toHaveBeenCalledWith("window_set_maximize_rect", {
      rect: { x: 36, y: 0, width: 138, height: 96 },
    }),
  );
  // The query matches only the ratio it names, so the effect watches the new one from now on.
  const atThree = queries.find((each) => each.query === "(resolution: 3dppx)");
  expect(atThree).toBeTruthy();

  controls.unmount();
  expect(atThree?.listeners).toHaveLength(0);
});

it("gives the Maximize button the class that carries the shell's own pointer states", () => {
  withTauriBridge(async () => false);
  render(<WindowControls />);
  // The shell covers this button with its snap-layout window, so the page cannot see :hover or
  // :active there: windowFrame.css draws those two states from this class.
  expect(screen.getByRole("button", { name: "Maximize" })).toHaveClass("window-control-maximize");
  expect(screen.getByRole("button", { name: "Close" })).not.toHaveClass("window-control-maximize");
});

it("hides Chat | Code mode switcher when 0 projects exist and shows it once a project is present", () => {
  useWorkspace.setState({ projects: { data: [], error: null, loading: false } });
  const view = render(<TitleBar layout="wide" navShown />);
  expect(screen.queryByRole("group", { name: "Workspace mode" })).toBeNull();

  useWorkspace.setState({
    projects: {
      data: [{ id: "p1", name: "app", path: "/work/app", trusted: true, is_git: true, managed: false, scratch: false, created_at: "2026-01-01T00:00:00Z" } as Project],
      error: null,
      loading: false,
    },
  });
  view.rerender(<TitleBar layout="wide" navShown />);
  expect(screen.getByRole("group", { name: "Workspace mode" })).toBeVisible();
});

it("draws titlebar toggle focus rings inside 44px touch targets without shrinking the 44px titlebar row (UX-728)", () => {
  const view = render(<TitleBar layout="phone" navShown={false} />);
  const toggle = screen.getByRole("button", { name: "Show sidebar" });
  expect(toggle).toHaveClass("tbi");
  expect(view.container.querySelector(".titlebar")).toHaveAttribute("data-nav", "hidden");
  view.unmount();

  const shellCss = readFileSync(join(process.cwd(), "src/styles/shell.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
  const chromeCss = readFileSync(join(process.cwd(), "src/app/shell/styles/shell-chrome.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
  const ruleBody = (css: string, selector: RegExp) =>
    new RegExp(`(?:^|[;\\n}])\\s*${selector.source}\\s*\\{([^}]*)\\}`, "s").exec(css)?.[1] ?? "";

  const rowBar = ruleBody(shellCss, /\.titlebar\[data-nav="hidden"\],\s*\.shell\[data-layout="phone"\]\s*>\s*\.titlebar/);
  expect(rowBar).toMatch(/border-bottom:\s*0;/);
  expect(rowBar).toMatch(/box-shadow:\s*inset 0 -1px 0 var\(--color-border\);/);

  const floatBar = ruleBody(shellCss, /\.titlebar\[data-nav="hidden"\]\[data-bar="float"\]/);
  expect(floatBar).toMatch(/border-bottom:\s*0;/);
  expect(floatBar).toMatch(/box-shadow:\s*none;/);

  const codeBar = ruleBody(shellCss, /\.titlebar\[data-code="true"\]/);
  expect(codeBar).toMatch(/border-bottom:\s*0;/);
  expect(codeBar).toMatch(/box-shadow:\s*inset 0 -1px 0 var\(--color-border\);/);

  const coarseMedia = [...shellCss.matchAll(/@media \(max-width:\s*640px\),\s*\(pointer:\s*coarse\)\s*\{([\s\S]*?)\n\}/g)]
    .map((m) => m[1] ?? "")
    .join("\n");
  const coarseTbi = ruleBody(coarseMedia, /\.tbi/);
  expect(coarseTbi).toMatch(/width:\s*44px;/);
  expect(coarseTbi).toMatch(/height:\s*44px;/);

  const focusRule = ruleBody(shellCss, /\.tbi:focus-visible,\s*\.focus-exit:focus-visible/);
  expect(focusRule).toMatch(/outline:\s*2px solid var\(--color-focus\);/);
  expect(focusRule).toMatch(/outline-offset:\s*-3px;/);

  const endFocusRule = ruleBody(chromeCss, /\.titlebar \.titlebar-end :is\(button, a, \[tabindex\]\):focus-visible/);
  expect(endFocusRule).toMatch(/outline-offset:\s*-3px;/);
});
