import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import {
  DEFAULT_QUICK_LAUNCHER_SHORTCUT,
  installLauncherTransport,
  resetLauncherShellForTests,
  resetQuickLauncherRuntimeForTests,
  useQuickLauncher,
  type LauncherTransport,
} from "./index";
import { QuickLauncher } from "./QuickLauncher";
import { NOW, makeApproval, makeProject, makeThread, minsAgo } from "./tests/test-support";

beforeEach(() => {
  useUi.setState({ draftProject: "p1" });
  useWorkspace.setState({
    projects: {
      data: [makeProject("p1", "orbyn-engineering"), makeProject("p2", "orbyn-planner")],
      error: null,
      loading: false,
    },
    threads: {},
    approvals: { data: [], error: null, loading: false },
  });
});

afterEach(() => {
  resetQuickLauncherRuntimeForTests();
  resetLauncherShellForTests();
  installLauncherTransport(null);
  vi.restoreAllMocks();
});

it("quick-launcher: draws New (last used first, selected), Running, Needs you, keyboard ↑ ↓ ↵ Esc navigation", async () => {
  useWorkspace.setState({
    threads: {
      t1: makeThread("t1", "Fix login redirect", "p1", minsAgo(14), "running"),
      t2: makeThread("t2", "Crew: usage report", "p2", minsAgo(3), "running"),
      t3: makeThread("t3", "Project icon picker", "p1", minsAgo(2), "awaiting_approval"),
    },
    approvals: { data: [makeApproval("t3")], error: null, loading: false },
  });

  const onFocusThread = vi.fn();
  const onNewThread = vi.fn();
  const onClose = vi.fn();
  const user = userEvent.setup();

  const scrollCalls: Array<ScrollIntoViewOptions | boolean | undefined> = [];
  const origScrollIntoView = Element.prototype.scrollIntoView;
  Element.prototype.scrollIntoView = function (arg?: boolean | ScrollIntoViewOptions) {
    scrollCalls.push(arg);
  };
  try {
    render(<QuickLauncher now={NOW} onFocusThread={onFocusThread} onNewThread={onNewThread} onClose={onClose} />);
    const dialog = screen.getByRole("dialog", { name: "Quick launcher" });
    const input = within(dialog).getByRole("combobox");
    const listbox = within(dialog).getByRole("listbox", { name: "Quick launcher options" });
    expect(input).toHaveAttribute("placeholder", "Find a chat or start a new one");
    expect(input).toHaveAttribute("aria-controls", listbox.id);

    const firstNew = within(listbox).getByRole("option", { name: /New chat in orbyn-engineering/ });
    expect(firstNew).toHaveAttribute("data-active", "true");
    expect(firstNew).toHaveAttribute("aria-selected", "true");
    expect(input).toHaveAttribute("aria-activedescendant", firstNew.id);
    expect(within(dialog).getByText("↵ Open")).toBeVisible();
    expect(within(dialog).getByText("↑ ↓ Move")).toBeVisible();
    expect(within(dialog).getByText("Esc Close")).toBeVisible();

    // ArrowDown moves selection, updates aria-activedescendant + scrollIntoView, Enter opens the selected row.
    await user.keyboard("{ArrowDown}{ArrowDown}{Enter}");
    expect(onFocusThread).toHaveBeenCalledWith("t2");
    expect(scrollCalls).toContainEqual({ block: "nearest" });

    // Pressing Enter on first row opens new-thread composer in that project.
    await user.keyboard("{ArrowUp}{ArrowUp}{Enter}");
    expect(onNewThread).toHaveBeenCalledWith("p1", null);

    await user.keyboard("{Escape}");
    expect(onClose).toHaveBeenCalledTimes(1);
  } finally {
    Element.prototype.scrollIntoView = origScrollIntoView;
  }
});

it("quick-launcher-results: typing filters on title and project name, selects first match above New row carrying typed text", async () => {
  useWorkspace.setState({
    threads: {
      t1: makeThread("t1", "Fix login redirect", "p1", minsAgo(14), "running"),
      t2: makeThread("t2", "Crew: usage report", "p2", minsAgo(3), "running"),
    },
  });

  const onFocusThread = vi.fn();
  const onNewThread = vi.fn();
  const user = userEvent.setup();

  render(<QuickLauncher now={NOW} onFocusThread={onFocusThread} onNewThread={onNewThread} />);
  const dialog = screen.getByRole("dialog", { name: "Quick launcher" });
  const input = within(dialog).getByRole("combobox");

  await user.type(input, "login");
  expect(within(dialog).getByText("Chats")).toBeVisible();
  const match = within(dialog).getByRole("option", { name: /Fix login redirect/ });
  expect(match).toHaveAttribute("data-active", "true");
  expect(match).toHaveAttribute("aria-selected", "true");
  expect(within(dialog).queryByRole("option", { name: /Crew: usage report/ })).toBeNull();

  const newRow = within(dialog).getByRole("option", { name: /New chat · “login” in orbyn-engineering/ });
  expect(newRow).toBeVisible();

  await user.keyboard("{ArrowDown}{Enter}");
  expect(onNewThread).toHaveBeenCalledWith("p1", "login");

  await user.clear(input);
  await user.type(input, "planner{Enter}");
  expect(onFocusThread).toHaveBeenCalledWith("t2");
});

it("quick-launcher-empty: omits Running and Needs you and shows muted line while keeping New rows", () => {
  render(<QuickLauncher now={NOW} />);
  const dialog = screen.getByRole("dialog", { name: "Quick launcher" });
  expect(within(dialog).queryByText("Running")).toBeNull();
  expect(within(dialog).queryByText("Needs you")).toBeNull();
  expect(within(dialog).getByText("No chats need attention.")).toBeVisible();
  expect(within(dialog).getByRole("option", { name: /New chat in orbyn-engineering/ })).toBeVisible();
  expect(within(dialog).getByRole("option", { name: /New chat in orbyn-planner/ })).toBeVisible();
});

it("resets query, resets active selection, and refocuses input on quick_launcher://opened and window focus", async () => {
  useWorkspace.setState({
    threads: {
      t1: makeThread("t1", "Fix login redirect", "p1", minsAgo(14), "running"),
    },
  });

  const listeners = new Map<string, (payload: unknown) => void>();
  const transport: LauncherTransport = {
    invoke: async () => ({
      supported: true,
      platform: "macos",
      shortcut: DEFAULT_QUICK_LAUNCHER_SHORTCUT,
      shortcut_registered: true,
      shortcut_message: null,
    }),
    listen: async (event, handler) => {
      listeners.set(event, handler);
      return () => {
        listeners.delete(event);
      };
    },
  };
  installLauncherTransport(transport);
  await useQuickLauncher.getState().start({ configure: false });

  const user = userEvent.setup();
  render(<QuickLauncher now={NOW} />);
  await waitFor(() => expect(listeners.has("quick_launcher://opened")).toBe(true));

  const dialog = screen.getByRole("dialog", { name: "Quick launcher" });
  const input = within(dialog).getByRole("combobox");
  await user.type(input, "login");
  await user.keyboard("{ArrowDown}");
  expect(input).toHaveValue("login");
  expect(within(dialog).getByRole("option", { name: /New chat · “login”/ })).toHaveAttribute("aria-selected", "true");

  // Reopening clears the stale query, restores row 0 selection, and focuses the input.
  input.blur();
  listeners.get("quick_launcher://opened")?.(null);
  await waitFor(() => expect(input).toHaveValue(""));
  expect(input).toHaveFocus();
  expect(within(dialog).getByRole("option", { name: /New chat in orbyn-engineering/ })).toHaveAttribute("aria-selected", "true");

  // Focusing the window also resets stale filter/selection state.
  await user.type(input, "login");
  expect(input).toHaveValue("login");
  input.blur();
  window.dispatchEvent(new Event("focus"));
  await waitFor(() => expect(input).toHaveValue(""));
  expect(input).toHaveFocus();
  expect(within(dialog).getByRole("option", { name: /New chat in orbyn-engineering/ })).toHaveAttribute("aria-selected", "true");
});


it("keeps IME confirmation local and allows closing without launching a chat", async () => {
  const onClose = vi.fn();
  const onNewThread = vi.fn();
  const user = userEvent.setup();
  render(<QuickLauncher now={NOW} onClose={onClose} onNewThread={onNewThread} />);
  const input = screen.getByRole("combobox");
  fireEvent.keyDown(input, { key: "Enter", isComposing: true });
  fireEvent.keyDown(input, { key: "Escape", isComposing: true });
  expect(onNewThread).not.toHaveBeenCalled();
  expect(onClose).not.toHaveBeenCalled();
  await user.click(screen.getByRole("button", { name: "Close quick launcher" }));
  expect(onClose).toHaveBeenCalledOnce();
});

it("UX-736: re-syncs scroll when wrapping to index 0 and typing, pasting, or clearing while activeOptionId stays at 0", async () => {
  const threads = Object.fromEntries(
    Array.from({ length: 12 }, (_, idx) => {
      const id = `t${String(idx).padStart(2, "0")}`;
      return [id, makeThread(id, `Fixture ${String(idx).padStart(2, "0")}`, "p1", minsAgo(idx + 1), "running")];
    }),
  );
  useWorkspace.setState({ threads });

  const onFocusThread = vi.fn();
  const user = userEvent.setup();
  const scrollCalls: Array<{ id: string; arg: ScrollIntoViewOptions | boolean | undefined }> = [];
  const origScrollIntoView = Element.prototype.scrollIntoView;
  Element.prototype.scrollIntoView = function (arg?: boolean | ScrollIntoViewOptions) {
    scrollCalls.push({ id: this.id, arg });
  };

  try {
    render(<QuickLauncher now={NOW} onFocusThread={onFocusThread} />);
    const dialog = screen.getByRole("dialog", { name: "Quick launcher" });
    const input = within(dialog).getByRole("combobox");
    const listbox = within(dialog).getByRole("listbox", { name: "Quick launcher options" });
    const optionZeroId = `${listbox.id}-option-0`;

    // Wrap ArrowUp to the bottom row and ArrowDown back to index 0.
    await user.keyboard("{ArrowUp}{ArrowDown}");
    expect(input).toHaveFocus();
    expect(input).toHaveAttribute("aria-activedescendant", optionZeroId);
    expect(scrollCalls.at(-1)).toEqual({ id: optionZeroId, arg: { block: "nearest" } });

    // Simulate scrolled-down list while index 0 is active, then type a query where index 0 stays active.
    listbox.scrollTop = 610;
    scrollCalls.length = 0;
    await user.type(input, "Fixture");
    expect(input).toHaveFocus();
    expect(input).toHaveAttribute("aria-activedescendant", optionZeroId);
    expect(listbox.scrollTop).toBe(0);
    expect(scrollCalls).toContainEqual({ id: optionZeroId, arg: { block: "nearest" } });

    // Paste into a scrolled-down list while index 0 stays active.
    listbox.scrollTop = 610;
    scrollCalls.length = 0;
    await user.clear(input);
    listbox.scrollTop = 610;
    scrollCalls.length = 0;
    input.focus();
    await user.paste("Fixture 0");
    expect(input).toHaveFocus();
    expect(input).toHaveAttribute("aria-activedescendant", optionZeroId);
    expect(listbox.scrollTop).toBe(0);
    expect(scrollCalls).toContainEqual({ id: optionZeroId, arg: { block: "nearest" } });

    // Clear the query while scrolled down and index 0 stays active.
    listbox.scrollTop = 610;
    scrollCalls.length = 0;
    await user.clear(input);
    expect(input).toHaveFocus();
    expect(input).toHaveAttribute("aria-activedescendant", optionZeroId);
    expect(listbox.scrollTop).toBe(0);
    expect(scrollCalls).toContainEqual({ id: optionZeroId, arg: { block: "nearest" } });

    // Re-filter and press Enter: opens the visible first match, never an offscreen row.
    await user.type(input, "Fixture 05{Enter}");
    expect(onFocusThread).toHaveBeenCalledWith("t05");
  } finally {
    Element.prototype.scrollIntoView = origScrollIntoView;
  }
});

it("UX-736: re-syncs scroll when the workspace thread list refreshes while index 0 stays active", async () => {
  useWorkspace.setState({
    threads: {
      t01: makeThread("t01", "Fixture 01", "p1", minsAgo(5), "running"),
      t02: makeThread("t02", "Fixture 02", "p1", minsAgo(10), "running"),
    },
  });

  const onFocusThread = vi.fn();
  const user = userEvent.setup();
  const scrollCalls: Array<{ id: string; arg: ScrollIntoViewOptions | boolean | undefined }> = [];
  const origScrollIntoView = Element.prototype.scrollIntoView;
  Element.prototype.scrollIntoView = function (arg?: boolean | ScrollIntoViewOptions) {
    scrollCalls.push({ id: this.id, arg });
  };

  try {
    render(<QuickLauncher now={NOW} onFocusThread={onFocusThread} />);
    const dialog = screen.getByRole("dialog", { name: "Quick launcher" });
    const input = within(dialog).getByRole("combobox");
    const listbox = within(dialog).getByRole("listbox", { name: "Quick launcher options" });
    const optionZeroId = `${listbox.id}-option-0`;

    await user.type(input, "Fixture");
    expect(input).toHaveAttribute("aria-activedescendant", optionZeroId);

    listbox.scrollTop = 610;
    scrollCalls.length = 0;

    act(() => {
      useWorkspace.setState({
        threads: {
          t99: makeThread("t99", "Fixture 99", "p1", minsAgo(1), "running"),
          t01: makeThread("t01", "Fixture 01", "p1", minsAgo(5), "running"),
        },
      });
    });

    expect(listbox.scrollTop).toBe(0);
    expect(scrollCalls).toContainEqual({ id: optionZeroId, arg: { block: "nearest" } });
    expect(input).toHaveAttribute("aria-activedescendant", optionZeroId);
    expect(input).toHaveFocus();

    await user.keyboard("{Enter}");
    expect(onFocusThread).toHaveBeenCalledWith("t99");
  } finally {
    Element.prototype.scrollIntoView = origScrollIntoView;
  }
});

it("UX-736: keeps input focus, aria-activedescendant, and scroll sync across empty results, single match, and IME composition", async () => {
  useWorkspace.setState({
    threads: {
      t1: makeThread("t1", "Fix login redirect", "p1", minsAgo(14), "running"),
    },
  });

  const onFocusThread = vi.fn();
  const onNewThread = vi.fn();
  const user = userEvent.setup();
  const scrollCalls: Array<{ id: string; arg: ScrollIntoViewOptions | boolean | undefined }> = [];
  const origScrollIntoView = Element.prototype.scrollIntoView;
  Element.prototype.scrollIntoView = function (arg?: boolean | ScrollIntoViewOptions) {
    scrollCalls.push({ id: this.id, arg });
  };

  try {
    render(<QuickLauncher now={NOW} onFocusThread={onFocusThread} onNewThread={onNewThread} />);
    const dialog = screen.getByRole("dialog", { name: "Quick launcher" });
    const input = within(dialog).getByRole("combobox");
    const listbox = within(dialog).getByRole("listbox", { name: "Quick launcher options" });
    const optionZeroId = `${listbox.id}-option-0`;

    // Empty thread results keep New row selected with input focus.
    await user.type(input, "no-such-thread");
    const emptyFallbackOption = within(listbox).getByRole("option", { name: /New chat · “no-such-thread”/ });
    expect(input).toHaveFocus();
    expect(input).toHaveAttribute("aria-activedescendant", emptyFallbackOption.id);
    expect(emptyFallbackOption.id).toBe(optionZeroId);

    // One thread match keeps input focus and matching aria-activedescendant.
    await user.clear(input);
    await user.type(input, "login");
    const singleMatch = within(listbox).getByRole("option", { name: /Fix login redirect/ });
    expect(input).toHaveFocus();
    expect(input).toHaveAttribute("aria-activedescendant", singleMatch.id);

    // IME composition end re-syncs scroll visibility without stealing focus or breaking Enter.
    await user.clear(input);
    listbox.scrollTop = 320;
    scrollCalls.length = 0;
    fireEvent.compositionStart(input);
    fireEvent.change(input, { target: { value: "login" } });
    fireEvent.compositionEnd(input);
    expect(listbox.scrollTop).toBe(0);
    expect(scrollCalls).toContainEqual({ id: optionZeroId, arg: { block: "nearest" } });
    expect(input).toHaveFocus();
    expect(input).toHaveAttribute("aria-activedescendant", optionZeroId);

    await user.keyboard("{Enter}");
    expect(onFocusThread).toHaveBeenCalledWith("t1");
  } finally {
    Element.prototype.scrollIntoView = origScrollIntoView;
  }
});

it("UX-737: scales .ql-dialog and .launcher-window against --ui-scale and keeps .ql-foot visible", () => {
  const css = readFileSync(resolve(process.cwd(), "src/features/launcher/launcher.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
  const rule = (selector: string): string => {
    const blocks: string[] = [];
    for (const [, selectors = "", body = ""] of css.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
      const normalized = selectors.replace(/\s+/g, " ").trim();
      const list = normalized.split(",").map((part) => part.trim());
      if (normalized === selector || list.includes(selector)) blocks.push(body);
    }
    return blocks.join(" ");
  };

  const qlDialogRule = rule(".ql-dialog");
  expect(qlDialogRule).toContain("width: min(560px, calc(100vw / var(--ui-scale, 1)));");
  expect(qlDialogRule).toContain("max-width: calc(100vw / var(--ui-scale, 1));");
  expect(qlDialogRule).toContain("max-height: min(460px, calc(100dvh / var(--ui-scale, 1)));");

  const qlListRule = rule(".ql-list");
  expect(qlListRule).toContain("flex: 1 1 auto;");
  expect(qlListRule).toContain("min-height: 0;");
  expect(qlListRule).toContain("overflow-y: auto;");

  const qlFootRule = rule(".ql-foot");
  expect(qlFootRule).toContain("flex: none;");
  expect(qlFootRule).toContain("flex-wrap: wrap;");
  expect(qlFootRule).toContain("min-height: 34px;");
  expect(qlFootRule).toContain("height: auto;");

  const launcherWindowRule = rule(".launcher-window");
  expect(launcherWindowRule).toContain("min-height: calc(100dvh / var(--ui-scale, 1));");

  const launcherDialogWindowRule = rule(".launcher-window:has(> .ql-dialog)");
  expect(launcherDialogWindowRule).toContain("height: calc(100dvh / var(--ui-scale, 1));");
  expect(launcherDialogWindowRule).toContain("max-height: calc(100dvh / var(--ui-scale, 1));");
  expect(launcherDialogWindowRule).toContain("overflow: hidden;");

  for (const body of [qlDialogRule, launcherWindowRule, launcherDialogWindowRule]) {
    for (const [, value = ""] of body.matchAll(/(?:width|height):\s*([^;]+);/g)) {
      if (/\b100d?v[wh]\b/.test(value)) expect(value).toContain("var(--ui-scale");
    }
  }
});

it("UX-736: pointer hover updates aria-activedescendant without hijacking scrollTop or calling scrollIntoView", async () => {
  useWorkspace.setState({
    threads: {
      t01: makeThread("t01", "Fixture 01", "p1", minsAgo(2), "running"),
      t02: makeThread("t02", "Fixture 02", "p1", minsAgo(4), "running"),
      t03: makeThread("t03", "Fixture 03", "p1", minsAgo(6), "running"),
    },
  });

  const user = userEvent.setup();
  const scrollCalls: Array<{ id: string; arg: ScrollIntoViewOptions | boolean | undefined }> = [];
  const origScrollIntoView = Element.prototype.scrollIntoView;
  Element.prototype.scrollIntoView = function (arg?: boolean | ScrollIntoViewOptions) {
    scrollCalls.push({ id: this.id, arg });
  };

  try {
    render(<QuickLauncher now={NOW} />);
    const dialog = screen.getByRole("dialog", { name: "Quick launcher" });
    const input = within(dialog).getByRole("combobox");
    const listbox = within(dialog).getByRole("listbox", { name: "Quick launcher options" });
    const options = within(listbox).getAllByRole("option");
    expect(options.length).toBeGreaterThanOrEqual(4);

    const row0 = options[0];
    const row2 = options[2];
    const lastRow = options.at(-1);
    if (!row0 || !row2 || !lastRow) throw new Error("expected launcher options");
    listbox.scrollTop = 180;
    scrollCalls.length = 0;

    // Hovering a non-zero row and then back onto row 0 preserves scrollTop and does not call scrollIntoView.
    fireEvent.mouseMove(row2);
    expect(input).toHaveAttribute("aria-activedescendant", row2.id);
    expect(listbox.scrollTop).toBe(180);
    expect(scrollCalls).toEqual([]);

    fireEvent.mouseMove(row0);
    expect(input).toHaveAttribute("aria-activedescendant", row0.id);
    expect(listbox.scrollTop).toBe(180);
    expect(scrollCalls).toEqual([]);

    // Hovering a clamped last row does not leave pointerMoveRef stuck; subsequent keyboard/typing still re-syncs scroll.
    await user.keyboard("{ArrowUp}");
    expect(input).toHaveAttribute("aria-activedescendant", lastRow.id);
    act(() => {
      useWorkspace.setState({
        threads: {
          t01: makeThread("t01", "Fixture 01", "p1", minsAgo(2), "running"),
        },
      });
    });
    const shrunkOptions = within(listbox).getAllByRole("option");
    const clampedLastRow = shrunkOptions.at(-1);
    if (!clampedLastRow) throw new Error("expected clamped option");
    expect(input).toHaveAttribute("aria-activedescendant", clampedLastRow.id);
    scrollCalls.length = 0;
    fireEvent.mouseMove(clampedLastRow);
    expect(scrollCalls).toEqual([]);

    listbox.scrollTop = 180;
    await user.keyboard("{ArrowDown}");
    expect(listbox.scrollTop).toBe(0);
    expect(scrollCalls).toContainEqual({ id: `${listbox.id}-option-0`, arg: { block: "nearest" } });

    listbox.scrollTop = 180;
    scrollCalls.length = 0;
    await user.type(input, "Fixture");
    expect(listbox.scrollTop).toBe(0);
    expect(scrollCalls).toContainEqual({ id: `${listbox.id}-option-0`, arg: { block: "nearest" } });
  } finally {
    Element.prototype.scrollIntoView = origScrollIntoView;
  }
});
