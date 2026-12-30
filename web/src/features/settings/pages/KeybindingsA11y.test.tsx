import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { KeybindingsView } from "../../../api/types";
import { invalidateKeybindingsCache, useGlobalKeys } from "../../../app/shell/keys";
import { useUi } from "../../../product/state/ui";
import { Toasts } from "../../../product/ui/Toasts";
import { installMockFetch } from "../../../test-support";
import { auditA11y } from "../../crew/shared/a11yAudit.test-support";
import { KeybindingsSection } from "./Keybindings";

function GlobalKeysHost() {
  useGlobalKeys({ name: "settings", section: "keybindings" });
  return null;
}

/** The structural audit over Remove shortcut: the open row menu, then the page with its Not set row and the Undo toast. */
let mock: MockApi;
beforeEach(() => {
  invalidateKeybindingsCache();
  mock = installMockFetch();
  useUi.setState({ toasts: [] });
});
afterEach(() => {
  invalidateKeybindingsCache();
  vi.restoreAllMocks();
});

it("passes the audit with the row menu open, and with the Not set row and the Undo toast", async () => {
  mock.setKeybindings({
    path: "keys.json", issues: [], conflicts: [],
    rules: [
      { key: "mod+b", command: "sidebar.toggle", when: null, remove: false, custom: false, default_keys: ["mod+b"] },
      { key: "mod+j", command: "terminal.toggle", when: null, remove: false, custom: false, default_keys: ["mod+j"] },
    ],
  });
  const { container } = render(<><KeybindingsSection /><Toasts /></>);
  fireEvent.click(await screen.findByRole("button", { name: "More for Toggle sidebar" }));
  const menu = await screen.findByRole("menu", { name: "Keybinding actions" });
  expect(auditA11y(document.body)).toEqual([]);
  fireEvent.click(within(menu).getByRole("menuitem", { name: "Remove shortcut" }));
  expect(await screen.findByRole("button", { name: "Undo" })).toBeVisible();
  await waitFor(() => expect(screen.getByText("Not set")).toBeVisible());
  expect(auditA11y(container)).toEqual([]);
  expect(auditA11y(document.body)).toEqual([]);
});

it("suppresses duplicate Keybindings reloaded toast on Reset to default while keeping Undo (UX-274)", async () => {
  mock.setKeybindings({
    path: "keys.json", issues: [], conflicts: [],
    rules: [
      { key: "mod+shift+p", command: "commandPalette.toggle", when: "!terminalFocus", remove: false, custom: true, default_keys: ["mod+k"] },
    ],
  });
  render(<><GlobalKeysHost /><KeybindingsSection /><Toasts /></>);
  fireEvent.click(await screen.findByRole("button", { name: "More for Search chats" }));
  const menu = await screen.findByRole("menu", { name: "Keybinding actions" });
  fireEvent.click(within(menu).getByRole("menuitem", { name: /Reset to default/ }));
  expect(await screen.findByText("Reset Search chats to default")).toBeVisible();
  expect(screen.getByRole("button", { name: "Undo" })).toBeVisible();
  await waitFor(() => expect(useUi.getState().toasts.map((toast) => toast.text)).toEqual(["Reset Search chats to default"]));
  expect(screen.queryByText("Keybindings reloaded")).toBeNull();
});

it("restores focus to row actions after capture cancel, capture save, Remove shortcut, Reset to default, and Undo (UX-275)", async () => {
  mock.setKeybindings({
    path: "keys.json", issues: [], conflicts: [],
    rules: [
      { key: "mod+b", command: "sidebar.toggle", when: "!terminalFocus", remove: false, custom: false, default_keys: ["mod+b"] },
      { key: "mod+shift+p", command: "commandPalette.toggle", when: "!terminalFocus", remove: false, custom: true, default_keys: ["mod+k"] },
    ],
  });
  render(<><KeybindingsSection /><Toasts /></>);

  // Capture -> Escape returns focus to Change shortcut.
  const editSidebar = await screen.findByRole("button", { name: "Change shortcut for Toggle sidebar" });
  editSidebar.focus();
  fireEvent.click(editSidebar);
  fireEvent.keyDown(screen.getByRole("button", { name: "Press keys…" }), { key: "Escape", code: "Escape" });
  await waitFor(() => expect(screen.getByRole("button", { name: "Change shortcut for Toggle sidebar" })).toHaveFocus());

  // Capture -> save new key (causing row key change) keeps focus on Change shortcut.
  fireEvent.click(screen.getByRole("button", { name: "Change shortcut for Toggle sidebar" }));
  fireEvent.keyDown(screen.getByRole("button", { name: "Press keys…" }), { key: "y", code: "KeyY", ctrlKey: true });
  await waitFor(() => expect(screen.queryByRole("button", { name: "Press keys…" })).toBeNull());
  await waitFor(() => expect(screen.getByRole("button", { name: "Change shortcut for Toggle sidebar" })).toHaveFocus());

  // Menu -> Reset to default (row remounts with default key) keeps focus on More button.
  fireEvent.click(screen.getByRole("button", { name: "More for Search chats" }));
  const resetMenu = await screen.findByRole("menu", { name: "Keybinding actions" });
  fireEvent.click(within(resetMenu).getByRole("menuitem", { name: /Reset to default/ }));
  const undoReset = await screen.findByRole("button", { name: "Undo" });
  await waitFor(() => expect(screen.getByRole("button", { name: "More for Search chats" })).toHaveFocus());

  // Undo on Reset toast restores focus to More button after toast dismisses.
  undoReset.focus();
  fireEvent.click(undoReset);
  await waitFor(() => expect(screen.getByRole("button", { name: "More for Search chats" })).toHaveFocus());

  // Menu -> Remove shortcut keeps focus on More button, and Undo restores it too.
  fireEvent.click(screen.getByRole("button", { name: "More for Toggle sidebar" }));
  const removeMenu = await screen.findByRole("menu", { name: "Keybinding actions" });
  fireEvent.click(within(removeMenu).getByRole("menuitem", { name: "Remove shortcut" }));
  await waitFor(() => expect(screen.getByText("Not set")).toBeVisible());
  await waitFor(() => expect(screen.getByRole("button", { name: "More for Toggle sidebar" })).toHaveFocus());
  const undoRemove = screen.getByRole("button", { name: "Undo" });
  undoRemove.focus();
  fireEvent.click(undoRemove);
  await waitFor(() => expect(screen.queryByText("Not set")).toBeNull());
  await waitFor(() => expect(screen.getByRole("button", { name: "More for Toggle sidebar" })).toHaveFocus());
});

const openRowMenu = async (label: string) => {
  fireEvent.click(await screen.findByRole("button", { name: `More for ${label}` }));
  return screen.findByRole("menu", { name: "Keybinding actions" });
};
const resetRow = async (label: string) => {
  fireEvent.click(within(await openRowMenu(label)).getByRole("menuitem", { name: /Reset to default/ }));
};
const ruleOf = (key: string, command: string, custom = false, default_keys = [key], when: string | null = null) =>
  ({ key, command, when, remove: false, custom, default_keys });

it("scrolls restored focus cleanly into view after shortcut reset (UX-275)", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
  mock.setKeybindings({
    path: "keys.json", issues: [], conflicts: [],
    rules: [ruleOf("mod+b", "sidebar.toggle"), ruleOf("mod+shift+p", "commandPalette.toggle", true, ["mod+k"], "!terminalFocus")],
  });
  const scrollIntoView = vi.fn();
  Object.defineProperty(HTMLElement.prototype, "scrollIntoView", { configurable: true, writable: true, value: scrollIntoView });

  render(<><KeybindingsSection /><Toasts /></>);
  await resetRow("Search chats");
  const moreBtn = await screen.findByRole("button", { name: "More for Search chats" });
  await waitFor(() => expect(moreBtn).toHaveFocus());
  await waitFor(() => expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest", inline: "nearest" }));
  expect(readFileSync(join(import.meta.dirname, "keybindings.css"), "utf8")).toMatch(/\.kb-table \.set-tr\s*\{[^}]*scroll-margin-block:\s*88px/);
});

/** Mounts Keybindings inside `.settings-scroll` with mocked viewport geometry for scroll-clearance assertions. */
function renderKeybindingsWithScrollGeometry(opts: {
  scale?: number;
  btnTopAtBaseScroll: (btn: HTMLElement) => number | null;
  toastTop?: number;
  toastTranslateY?: number;
}) {
  const scale = opts.scale ?? 1;
  const toastTop = opts.toastTop ?? 745.8;
  const { container } = render(<><div className="settings-scroll"><KeybindingsSection /></div><Toasts /></>);
  const scroller = container.querySelector(".settings-scroll") as HTMLElement;
  let scrollTop = 200;
  Object.defineProperty(scroller, "scrollTop", { configurable: true, get: () => scrollTop, set: (v) => { scrollTop = Number(v); } });
  Object.defineProperty(scroller, "scrollHeight", { configurable: true, value: 1200 });
  Object.defineProperty(scroller, "clientHeight", { configurable: true, value: 703 });
  vi.spyOn(Element.prototype, "scrollIntoView").mockImplementation(() => {});

  const rectSpy = vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
    if (this === scroller) return new DOMRect(0, 141 * scale, 390 * scale, 703 * scale);
    if (this.classList.contains("kb-conflicts")) return new DOMRect(16 * scale, 141 * scale, 358 * scale, 79 * scale);
    if (this.classList.contains("toast")) return new DOMRect(79 * scale, toastTop * scale, 295 * scale, 82.2 * scale);
    const baseTop = opts.btnTopAtBaseScroll(this);
    if (baseTop !== null) return new DOMRect(330 * scale, (baseTop - (scrollTop - 200)) * scale, 44 * scale, 44 * scale);
    return new DOMRect(0, 0, 0, 0);
  });

  let styleSpy: ReturnType<typeof vi.spyOn> | null = null;
  if (opts.toastTranslateY) {
    const realGetComputedStyle = window.getComputedStyle.bind(window);
    styleSpy = vi.spyOn(window, "getComputedStyle").mockImplementation((el, pseudo) => {
      const style = realGetComputedStyle(el, pseudo);
      if (el instanceof HTMLElement && el.classList.contains("toast")) {
        return new Proxy(style, {
          get(target, prop) {
            if (prop === "translate") return `0px ${opts.toastTranslateY}px`;
            if (prop === "transform") return "none";
            const value = Reflect.get(target, prop, target);
            return typeof value === "function" ? value.bind(target) : value;
          },
        }) as CSSStyleDeclaration;
      }
      return style;
    });
  }

  return {
    getScrollTop: () => scrollTop,
    cleanup: () => {
      styleSpy?.mockRestore();
      rectSpy.mockRestore();
    },
  };
}

it("scrolls restored row action clearly above remaining floating toast after burst reset and Undo (UX-275)", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
  mock.setKeybindings({
    path: "keys.json", issues: [], conflicts: [],
    rules: [
      ruleOf("mod+k", "sidebar.toggle", true, ["mod+b"]),
      ruleOf("mod+shift+p", "commandPalette.toggle", true, ["mod+k"], "!terminalFocus"),
    ],
  });

  const geo = renderKeybindingsWithScrollGeometry({
    btnTopAtBaseScroll: (el) => {
      if (el.getAttribute("aria-label") !== "More for Toggle sidebar") return null;
      const isCustomRow = el.closest('[role="row"]')?.textContent?.includes("Custom") ?? false;
      return isCustomRow ? 731.8 : 240;
    },
  });

  try {
    await resetRow("Search chats");
    await resetRow("Toggle sidebar");
    await waitFor(() => expect(screen.getByText("Reset Toggle sidebar to default")).toBeVisible());
    const scrollTopBeforeUndo = geo.getScrollTop();
    expect(scrollTopBeforeUndo).toBe(200);

    const undoReset = within(await openRowMenu("Toggle sidebar")).getByRole("menuitem", { name: /Undo reset/ });
    fireEvent.click(undoReset);

    const moreBtn = await screen.findByRole("button", { name: "More for Toggle sidebar" });
    await waitFor(() => expect(moreBtn).toHaveFocus());
    await waitFor(() => expect(geo.getScrollTop()).toBeGreaterThan(scrollTopBeforeUndo));

    const table = screen.getByRole("table", { name: "Keybindings" });
    expect(Number.parseInt(table.style.getPropertyValue("--kb-toast-clearance"), 10)).toBeGreaterThanOrEqual(111);
    const btnRect = moreBtn.getBoundingClientRect();
    const toastRect = document.querySelector(".toasts .toast")!.getBoundingClientRect();
    expect(btnRect.bottom).toBeLessThanOrEqual(toastRect.top - 12);
    expect(btnRect.top).toBeGreaterThanOrEqual(141 + 79 + 12);

    const css = readFileSync(join(import.meta.dirname, "keybindings.css"), "utf8");
    expect(css).toMatch(/\.kb-actions button\s*\{[^}]*var\(--kb-toast-clearance/);
    expect(css).toMatch(/\.kb-scroll ~ \.set-stored\s*\{[^}]*padding-bottom:\s*64px;/);
  } finally {
    geo.cleanup();
  }
});

it("converts viewport rects to local CSS pixels under root zoom when clearing floating toasts (UX-275)", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
  mock.setKeybindings({
    path: "keys.json", issues: [], conflicts: [],
    rules: [ruleOf("mod+shift+p", "commandPalette.toggle", true, ["mod+k"], "!terminalFocus")],
  });
  document.documentElement.style.setProperty("zoom", "1.25");
  const geo = renderKeybindingsWithScrollGeometry({
    scale: 1.25,
    btnTopAtBaseScroll: (el) => (el.getAttribute("aria-label") === "More for Search chats" ? 731.8 : null),
  });

  try {
    await resetRow("Search chats");
    const moreBtn = await screen.findByRole("button", { name: "More for Search chats" });
    await waitFor(() => expect(moreBtn).toHaveFocus());
    await waitFor(() => expect(geo.getScrollTop()).toBeCloseTo(242, 1));

    const table = screen.getByRole("table", { name: "Keybindings" });
    expect(Number.parseInt(table.style.getPropertyValue("--kb-toast-clearance"), 10)).toBe(112);
    const btnRect = moreBtn.getBoundingClientRect();
    const toastRect = document.querySelector(".toasts .toast")!.getBoundingClientRect();
    expect(btnRect.bottom / 1.25).toBeLessThanOrEqual(toastRect.top / 1.25 - 12);
  } finally {
    document.documentElement.style.removeProperty("zoom");
    geo.cleanup();
  }
});

it("accounts for @starting-style toast entrance translate when computing resting clearance (UX-275)", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
  mock.setKeybindings({
    path: "keys.json", issues: [], conflicts: [],
    rules: [ruleOf("mod+shift+p", "commandPalette.toggle", true, ["mod+k"], "!terminalFocus")],
  });
  // Simulated toast mid-entrance: resting top is 745.8, plus 12px entrance translate -> rect.top 757.8.
  const geo = renderKeybindingsWithScrollGeometry({
    toastTop: 757.8,
    toastTranslateY: 12,
    btnTopAtBaseScroll: (el) => (el.getAttribute("aria-label") === "More for Search chats" ? 731.8 : null),
  });

  try {
    await resetRow("Search chats");
    await waitFor(() => expect(geo.getScrollTop()).toBeCloseTo(242, 1));
    const table = screen.getByRole("table", { name: "Keybindings" });
    expect(Number.parseInt(table.style.getPropertyValue("--kb-toast-clearance"), 10)).toBe(112);
  } finally {
    geo.cleanup();
  }
});

it("does not steal focus or scroll when the user moves focus elsewhere while Undo/Reset/Remove is in flight", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
  const initialRules = [
    ruleOf("mod+k", "sidebar.toggle", true, ["mod+b"]),
    ruleOf("mod+shift+p", "commandPalette.toggle", true, ["mod+k"], "!terminalFocus"),
  ];
  mock.setKeybindings({ path: "keys.json", issues: [], conflicts: [], rules: initialRules });

  const pendingSave: { resolve: ((res: Response) => void) | null } = { resolve: null };
  const realFetch = vi.mocked(fetch).getMockImplementation()!;
  vi.mocked(fetch).mockImplementation(async (input, init) => {
    if (String(input) === "/api/keybindings" && init?.method === "POST") {
      const payload = JSON.parse(String(init.body)) as { remove: boolean };
      if (!payload.remove) {
        return new Promise<Response>((resolve) => { pendingSave.resolve = resolve; });
      }
    }
    return realFetch(input, init);
  });

  const geo = renderKeybindingsWithScrollGeometry({
    btnTopAtBaseScroll: (el) => (el.getAttribute("aria-label") === "More for Toggle sidebar" ? 731.8 : null),
  });

  try {
    await resetRow("Toggle sidebar");
    await waitFor(() => expect(screen.getByText("Reset Toggle sidebar to default")).toBeVisible());
    const scrollBeforeUndo = geo.getScrollTop();

    const undoReset = within(await openRowMenu("Toggle sidebar")).getByRole("menuitem", { name: /Undo reset/ });
    fireEvent.click(undoReset);

    const filterInput = screen.getByLabelText("Filter keybindings");
    filterInput.focus();
    expect(filterInput).toHaveFocus();

    const body = JSON.stringify({ path: "keys.json", issues: [], conflicts: [], rules: initialRules });
    pendingSave.resolve?.(new Response(body, { status: 200, headers: { "content-type": "application/json" } }));

    await waitFor(() => expect(screen.queryByText("Reset Toggle sidebar to default")).toBeNull());
    expect(filterInput).toHaveFocus();
    expect(geo.getScrollTop()).toBe(scrollBeforeUndo);
  } finally {
    geo.cleanup();
  }
});

it("keeps distinct named Undo notices and persistent row-menu Undo reset across bursts and expired toasts (UX-556 & UX-562)", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
  mock.setKeybindings({
    path: "keys.json", issues: [], conflicts: [],
    rules: [ruleOf("mod+k", "sidebar.toggle", true, ["mod+b"]), ruleOf("mod+shift+p", "commandPalette.toggle", true, ["mod+k"], "!terminalFocus")],
  });
  render(<><KeybindingsSection /><Toasts /></>);

  await resetRow("Search chats");
  expect(await screen.findByText("Reset Search chats to default")).toBeVisible();
  await resetRow("Toggle sidebar");
  expect(await screen.findByText("Reset Toggle sidebar to default")).toBeVisible();
  expect(screen.getByText("Reset Search chats to default")).toBeVisible();

  act(() => { useUi.setState({ toasts: [] }); });
  const sidebarUndo = within(await openRowMenu("Toggle sidebar")).getAllByRole("menuitem")[0]!;
  expect(sidebarUndo).toHaveTextContent(/Undo reset/);
  expect(within(sidebarUndo).getByText("⌘K")).toBeVisible();
  expect(sidebarUndo).toHaveFocus();
  fireEvent.click(sidebarUndo);

  expect(await screen.findByText(/Toggle sidebar and Search chats both use ⌘K/)).toBeVisible();
  const searchUndo = within(await openRowMenu("Search chats")).getAllByRole("menuitem")[0]!;
  expect(searchUndo).toHaveTextContent(/Undo reset/);
  expect(within(searchUndo).getByText("⌘⇧P")).toBeVisible();
  fireEvent.click(searchUndo);

  await waitFor(() => expect(screen.queryByText(/both use/)).toBeNull());
  expect(within(screen.getByText("Search chats").closest('[role="row"]') as HTMLElement).getByLabelText("⌘⇧P")).toBeVisible();
  expect(within(await openRowMenu("Search chats")).queryByRole("menuitem", { name: /Undo reset/ })).toBeNull();
});

it("refreshes open Settings keybindings rows immediately on external reload while preserving key capture (UX-563)", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
  const viewWith = (key: string): KeybindingsView => ({
    path: "keys.json", issues: [], conflicts: [],
    rules: [ruleOf("mod+b", "sidebar.toggle"), ruleOf(key, "commandPalette.toggle", true, ["mod+k"], "!terminalFocus")],
  });
  mock.setKeybindings(viewWith("mod+shift+p"));
  render(<><KeybindingsSection /><Toasts /></>);
  expect(within((await screen.findByText("Search chats")).closest('[role="row"]') as HTMLElement).getByLabelText("Ctrl+Shift+P")).toBeVisible();

  await resetRow("Search chats");
  await waitFor(() => expect(within(screen.getByText("Search chats").closest('[role="row"]') as HTMLElement).getByLabelText("Ctrl+K")).toBeVisible());
  fireEvent.click(screen.getByRole("button", { name: "Change shortcut for Toggle sidebar" }));
  const captureBtn = screen.getByRole("button", { name: "Press keys…" });
  expect(captureBtn).toHaveFocus();

  act(() => { window.dispatchEvent(new CustomEvent("orbyn:keymap-reloaded", { detail: viewWith("mod+shift+u") })); });
  await waitFor(() => expect(within(screen.getByText("Search chats").closest('[role="row"]') as HTMLElement).getByLabelText("Ctrl+Shift+U")).toBeVisible());
  expect(screen.getByRole("button", { name: "Press keys…" })).toBe(captureBtn);
  expect(captureBtn).toHaveFocus();

  act(() => { window.dispatchEvent(new CustomEvent("orbyn:keymap-reloaded", { detail: viewWith("mod+shift+v") })); });
  await waitFor(() => expect(within(screen.getByText("Search chats").closest('[role="row"]') as HTMLElement).getByLabelText("Ctrl+Shift+V")).toBeVisible());

  fireEvent.keyDown(captureBtn, { key: "Escape", code: "Escape" });
  expect(within(await openRowMenu("Search chats")).queryByRole("menuitem", { name: /Undo reset/ })).toBeNull();
});
