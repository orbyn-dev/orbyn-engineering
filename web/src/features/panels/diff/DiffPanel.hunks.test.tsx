import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api, ApiFailure } from "../../../api/client";
import { pullsApi } from "../../../api/pulls";
import type { FileDiff } from "../../../api/types";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import * as panelsApi from "../api";
import { DiffPanel } from "./DiffPanel";

const HEADER = "diff --git a/auth/redirect.ts b/auth/redirect.ts\nindex 1111111..2222222 100644\n--- a/auth/redirect.ts\n+++ b/auth/redirect.ts\n";
const HUNK = "@@ -14,3 +14,4 @@ after(req)\n export function after(req) {\n-  return \"/home\"\n+  const next = req.query.next\n+  return inside(next) ? next : \"/\"\n }\n";
const REDIRECT: FileDiff = { path: "auth/redirect.ts", status: "modified", additions: 2, deletions: 1, patch: HEADER + HUNK };
const DISK = `${"// filler\n".repeat(13)}export function after(req) {\n  const next = req.query.next\n  return inside(next) ? next : "/"\n}\n`;
const BEFORE = `${"// filler\n".repeat(13)}export function after(req) {\n  return "/home"\n}\n`;

function setup(options: { width?: number; files?: FileDiff[] } = {}) {
  const diff = vi.spyOn(api, "diff").mockResolvedValue(options.files ?? [REDIRECT]);
  vi.spyOn(api, "checkpoints").mockResolvedValue([]);
  vi.spyOn(api, "commits").mockResolvedValue([]);
  vi.spyOn(api, "jjStatus").mockResolvedValue(null);
  vi.spyOn(api, "branches").mockResolvedValue([{ name: "fix/login", current: true, remote: false }]);
  vi.spyOn(pullsApi, "linked").mockResolvedValue([]);
  vi.spyOn(api, "resolveThreadPath").mockResolvedValue({ cwd: "/repo", checkout_path: "auth/redirect.ts", repository_path: "auth/redirect.ts" });
  const read = vi.spyOn(panelsApi, "readThreadFile").mockResolvedValue({ path: "auth/redirect.ts", content: DISK, revision: "r1", size: DISK.length, binary: false, truncated: false, max_bytes: 1048576, read_only: false });
  const save = vi.spyOn(panelsApi, "saveThreadFile").mockResolvedValue({ revision: "r2" } as never);
  useWorkspace.setState({ threads: { t: { id: "t", cwd: "/repo", active_run: null, worktree: { path: "/repo", branch: "fix/login", base: "main" } } as never } });
  if (options.width) {
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      const width = this.classList.contains("x2-pbody") ? options.width! : 0;
      return { width, height: 0, top: 0, left: 0, right: width, bottom: 0, x: 0, y: 0, toJSON: () => ({}) };
    });
  }
  return { diff, read, save };
}

/**
 * The scope button is in the header and is there before the diff has been read; every test below looks at the patch with a plain
 * `getBy`, so this is the file's one readiness wait and each test has to pass through it. Without it a loaded machine reads the
 * screen between the two: a read held at 1.5 s had every test here fail on the patch it never saw, one of them in 29 ms because it
 * read the panel without waiting at all.
 *
 * The wait is longer than Testing Library's 1 s default because the panel is legitimately allowed to be slow: it draws a skeleton
 * once a read passes 400 ms (`MOTION.wait`), so 1 s leaves a loaded machine under twice the app's own threshold for "slow". The same
 * read that failed every test at the 1020 ms default lands inside this budget.
 */
const READY = { timeout: 3000 } as const;

/** The patch a scope or thread change reads again, on the same budget as the first one. */
const awaitPatch = () => screen.findByRole("group", { name: "Patch" }, READY);

const ready = async () => {
  await screen.findByRole("button", { name: "Scope: Working tree" });
  await awaitPatch();
};

const open = async () => {
  render(<DiffPanel threadId="t" />);
  await ready();
};

beforeEach(() => {
  Element.prototype.scrollIntoView = vi.fn();
  HTMLDialogElement.prototype.showModal ??= function showModal(this: HTMLDialogElement) { this.setAttribute("open", ""); };
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.useRealTimers();
  useComposerChips.setState({ chips: {}, sent: {} });
});

// hunk-actions
it("hunk-actions: a hunk's header offers Revert hunk and Copy hunk and its added lines a pencil; a removed line has none", async () => {
  const user = userEvent.setup();
  const writeText = vi.fn(async (_text: string) => undefined);
  const prevClipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");
  Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
  try {
    setup();
    await open();
    const patch = screen.getByRole("group", { name: "Patch" });
    expect(within(patch).getByRole("button", { name: "Revert hunk" })).toBeInTheDocument();
    const copyHunk = within(patch).getByRole("button", { name: "Copy hunk" });
    expect(copyHunk).toBeInTheDocument();
    expect(within(patch).getAllByRole("button", { name: "Edit this line" })).toHaveLength(4);
    const removed = patch.querySelector(".l.del")!;
    expect(within(removed as HTMLElement).queryByRole("button", { name: "Edit this line" })).toBeNull();
    await user.click(copyHunk);
    expect(writeText).toHaveBeenCalledWith(HUNK.trimEnd());
    await waitFor(() => expect(useUi.getState().toasts.at(-1)?.text).toBe("Hunk copied"));
  } finally {
    if (prevClipboard) Object.defineProperty(navigator, "clipboard", prevClipboard);
    else Object.defineProperty(navigator, "clipboard", { value: undefined, configurable: true });
  }
});

it("hunk-actions: offers neither outside the Working tree scope", async () => {
  const user = userEvent.setup();
  setup();
  await open();
  await user.click(screen.getByRole("button", { name: "Scope: Working tree" }));
  await user.click(await screen.findByRole("menuitem", { name: "Thread" }));
  await awaitPatch();
  expect(screen.queryByRole("button", { name: "Revert hunk" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Copy hunk" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Edit this line" })).toBeNull();
});

// hunk-revert-confirm, hunk-reverted
it("hunk-revert-confirm: asks once in words that name the lines, with Cancel the default, danger tone on Revert hunk, and Esc cancels", async () => {
  const user = userEvent.setup();
  const { save } = setup();
  await open();
  await user.click(screen.getByRole("button", { name: "Revert hunk" }));
  const dialog = await screen.findByRole("dialog", { name: "Revert this hunk?", hidden: true });
  expect(dialog).toHaveTextContent("Lines 15 to 16 of auth/redirect.ts go back to the last commit. You can undo it for 10 seconds afterwards.");
  expect(within(dialog).getByRole("button", { name: "Cancel" })).toHaveFocus();
  expect(within(dialog).getByRole("button", { name: "Revert hunk" })).toHaveClass("btn-danger");
  // Esc reaches a modal as the native cancel event.
  fireEvent(dialog, new Event("cancel", { cancelable: true }));
  await waitFor(() => expect(screen.queryByRole("dialog", { hidden: true })).toBeNull());
  expect(save).not.toHaveBeenCalled();
});

it("hunk-reverted: reverting writes the hunk back through the file route at the revision read, refreshes the diff, and offers Undo for 10 seconds", async () => {
  const user = userEvent.setup();
  const { save, diff } = setup();
  await open();
  await user.click(screen.getByRole("button", { name: "Revert hunk" }));
  await user.click(within(await screen.findByRole("dialog", { hidden: true })).getByRole("button", { name: "Revert hunk" }));
  await waitFor(() => expect(save).toHaveBeenCalledWith("t", { path: "auth/redirect.ts", content: BEFORE, base_revision: "r1" }));
  const toast = await screen.findByRole("status");
  expect(toast).toHaveTextContent("Hunk reverted in auth/redirect.ts.");
  // The message offers Undo and counts down. Which second a loaded machine reads is the clock's business, so wait for the
  // affordance instead of pinning a second here; the test below reads the count itself under fake timers.
  const undo = await within(toast).findByRole("button", { name: /^Undo · \d+ s$/ });
  await waitFor(() => expect(diff.mock.calls.length).toBeGreaterThan(1));
  await user.click(undo);
  await waitFor(() => expect(save).toHaveBeenLastCalledWith("t", { path: "auth/redirect.ts", content: DISK, base_revision: "r2" }));
  expect(screen.queryByRole("status")).toBeNull();
});

it("hunk-reverted: the undo message counts down and goes away after 10 seconds", async () => {
  setup();
  await open();
  vi.useFakeTimers({ shouldAdvanceTime: true });
  const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
  await user.click(screen.getByRole("button", { name: "Revert hunk" }));
  await user.click(within(await screen.findByRole("dialog", { hidden: true })).getByRole("button", { name: "Revert hunk" }));
  const toast = await screen.findByRole("status");
  // A countdown's exact second belongs to the clock, not to the product, so read how far it has counted and hold it to taking
  // a second off while seconds pass, then to leaving when the ten are up. Pinning "7 s" failed whenever a loaded machine lost
  // a second before the reading.
  const counted = () => Number(/Undo · (\d+) s/.exec(toast.textContent ?? "")?.[1] ?? NaN);
  const started = counted();
  expect(started).toBeGreaterThan(0);
  expect(started).toBeLessThanOrEqual(10);
  for (let tick = 0; tick < 3; tick += 1) await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
  expect(counted()).toBeLessThan(started);
  for (let tick = 0; tick < 8; tick += 1) await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
  expect(screen.queryByRole("status")).toBeNull();
});

// hunk-revert-error
it("hunk-revert-error: says nothing was changed when the file moved on, and Refresh diff reads the diff again", async () => {
  const user = userEvent.setup();
  const { save, read, diff } = setup();
  read.mockResolvedValue({ path: "auth/redirect.ts", content: DISK.replace("req.query.next", "other"), revision: "r1", size: 1, binary: false, truncated: false, max_bytes: 1048576, read_only: false });
  await open();
  await user.click(screen.getByRole("button", { name: "Revert hunk" }));
  await user.click(within(await screen.findByRole("dialog", { hidden: true })).getByRole("button", { name: "Revert hunk" }));
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Couldn’t revert the hunk. The file has changed since this diff was read. Nothing was changed.");
  expect(save).not.toHaveBeenCalled();
  const reads = diff.mock.calls.length;
  await user.click(within(alert).getByRole("button", { name: "Refresh diff" }));
  await waitFor(() => expect(diff.mock.calls.length).toBeGreaterThan(reads));
  expect(screen.queryByText(/Couldn’t revert/)).toBeNull();
});

it("hunk-revert-error: a write the service refuses as stale reads the same", async () => {
  const user = userEvent.setup();
  const { save } = setup();
  save.mockRejectedValue(new ApiFailure("file_conflict", "changed", 409));
  await open();
  await user.click(screen.getByRole("button", { name: "Revert hunk" }));
  await user.click(within(await screen.findByRole("dialog", { hidden: true })).getByRole("button", { name: "Revert hunk" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("The file has changed since this diff was read. Nothing was changed.");
});

it("labels the line-save hint for a Windows client", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
  const user = userEvent.setup();
  setup();
  await open();
  await user.click(screen.getAllByRole("button", { name: "Edit this line" })[2]!);
  expect(screen.getByText("Esc cancels · Ctrl+↵ saves to the file")).toBeInTheDocument();
});

it("uses the Mac user agent for the line-save hint when navigator.platform is empty", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("");
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Macintosh; Intel Mac OS X)");
  const user = userEvent.setup();
  setup();
  await open();
  await user.click(screen.getAllByRole("button", { name: "Edit this line" })[2]!);
  expect(screen.getByText("Esc cancels · ⌘↵ saves to the file")).toBeInTheDocument();
});

// hunk-edit, hunk-edit-error
it("hunk-edit: the pencil turns the line into a field; ⌘↵ writes only that line, Esc cancels", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
  const user = userEvent.setup();
  const { save } = setup();
  await open();
  const pens = screen.getAllByRole("button", { name: "Edit this line" });
  await user.click(pens[2]!);
  const field = screen.getByRole("textbox", { name: "Edit line 16" });
  expect(field).toHaveValue("  return inside(next) ? next : \"/\"");
  expect(screen.getByText(/Esc cancels · ⌘↵ saves to the file/)).toBeInTheDocument();
  await user.keyboard("{Escape}");
  expect(screen.queryByRole("textbox", { name: "Edit line 16" })).toBeNull();
  await user.dblClick(within(screen.getByRole("group", { name: "Patch" })).getByText(/return inside/));
  const again = screen.getByRole("textbox", { name: "Edit line 16" });
  await user.clear(again);
  await user.type(again, "  return next");
  await user.keyboard("{Meta>}{Enter}{/Meta}");
  await waitFor(() => expect(save).toHaveBeenCalledWith("t", { path: "auth/redirect.ts", content: DISK.replace('  return inside(next) ? next : "/"', "  return next"), base_revision: "r1" }));
  await waitFor(() => expect(screen.queryByRole("textbox", { name: "Edit line 16" })).toBeNull());
});

it("hunk-edit-error: Save line writes it too, and a file that changed keeps the typed text and offers Reload diff", async () => {
  const user = userEvent.setup();
  const { save, diff } = setup();
  save.mockRejectedValue(new ApiFailure("file_conflict", "changed", 409));
  await open();
  await user.click(screen.getAllByRole("button", { name: "Edit this line" })[2]!);
  await user.type(screen.getByRole("textbox", { name: "Edit line 16" }), "!");
  await user.click(screen.getByRole("button", { name: "Save line" }));
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Couldn’t save the line. auth/redirect.ts changed on disk. Reload the diff, then edit again.");
  expect(screen.getByRole("textbox", { name: "Edit line 16" })).toHaveValue("  return inside(next) ? next : \"/\"!");
  const reads = diff.mock.calls.length;
  await user.click(within(alert).getByRole("button", { name: "Reload diff" }));
  await waitFor(() => expect(diff.mock.calls.length).toBeGreaterThan(reads));
});

// hunk-select, hunk-send-chip
it("hunk-select: a selection offers Comment, Send selection to engine and Copy; Copy shows Lines copied and sending adds a chip without sending", async () => {
  const user = userEvent.setup();
  const writeText = vi.fn(async (_text: string) => undefined);
  const prevClipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");
  Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
  try {
    setup();
    await open();
    const patch = screen.getByRole("group", { name: "Patch" });
    await user.pointer([
      { keys: "[MouseLeft>]", target: within(patch).getByRole("button", { name: "Comment on line 15" }) },
      { target: within(patch).getByRole("button", { name: "Comment on line 16" }) },
      { keys: "[/MouseLeft]", target: within(patch).getByRole("button", { name: "Comment on line 16" }) },
    ]);
    const bar = await screen.findByRole("toolbar", { name: "Selection" });
    expect(within(bar).getAllByRole("button").map((button) => button.textContent || button.getAttribute("aria-label"))).toEqual(["Comment", "Send selection to engine", "Copy"]);
    await user.click(within(bar).getByRole("button", { name: "Copy" }));
    expect(writeText).toHaveBeenCalledWith("  const next = req.query.next\n  return inside(next) ? next : \"/\"");
    await waitFor(() => expect(useUi.getState().toasts.at(-1)?.text).toBe("Lines copied"));
    await user.click(within(bar).getByRole("button", { name: "Send selection to engine" }));
    expect(useComposerChips.getState().chips.t).toEqual([
      expect.objectContaining({ kind: "file", path: "auth/redirect.ts", line: 15, endLine: 16, fromDiff: true, excerpt: "  const next = req.query.next\n  return inside(next) ? next : \"/\"" }),
    ]);
    // The lines stay selected, and sending twice does not stack a second chip.
    expect(patch.querySelectorAll(".l.lsel")).toHaveLength(2);
    await user.click(within(bar).getByRole("button", { name: "Send selection to engine" }));
    expect(useComposerChips.getState().chips.t).toHaveLength(1);
  } finally {
    if (prevClipboard) Object.defineProperty(navigator, "clipboard", prevClipboard);
    else Object.defineProperty(navigator, "clipboard", { value: undefined, configurable: true });
  }
});

it("hunk-select: Enter on a selection sends it to the engine", async () => {
  const user = userEvent.setup();
  setup();
  await open();
  const patch = screen.getByRole("group", { name: "Patch" });
  patch.focus();
  await user.keyboard("{ArrowDown}{ArrowDown}{ArrowDown}{ArrowDown}{Shift>}{ArrowDown}{/Shift}{Enter}");
  expect(useComposerChips.getState().chips.t?.[0]).toMatchObject({ kind: "file", line: 15, endLine: 16 });
});

// hunk-narrow
it("hunk-narrow: in a narrow panel the hunk's actions fold into one More menu: Revert hunk, Edit a line and Copy hunk", async () => {
  const user = userEvent.setup();
  setup({ width: 320 });
  await open();
  expect(screen.queryByRole("button", { name: "Revert hunk" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Hunk actions" }));
  const menu = await screen.findByRole("menu", { name: "Hunk actions" });
  expect(within(menu).getAllByRole("menuitem").map((item) => item.textContent)).toEqual(["Revert hunk", "Edit a line…", "Copy hunk"]);
  await user.click(within(menu).getByRole("menuitem", { name: "Edit a line…" }));
  expect(screen.getByRole("textbox", { name: "Edit line 15" })).toBeInTheDocument();
});

// hunk-send-chip
it("hunk-send-chip: a chip made from a selection takes the person back to its file in Changes and can be removed", async () => {
  const { ComposerChipShelf } = await import("../../thread/composer/ComposerChips");
  useWorkspace.setState({ threads: { t: { id: "t", cwd: "/repo" } as never } });
  const chip = { id: "c", kind: "file" as const, path: "auth/redirect.ts", line: 15, endLine: 16, fromDiff: true, excerpt: "x", language: "typescript" };
  const onRemove = vi.fn();
  render(<ComposerChipShelf threadId="t" chips={[chip]} onRemove={onRemove} onCopy={() => undefined} />);
  const label = screen.getByRole("button", { name: "auth/redirect.ts:15–16" });
  label.click();
  expect(useUi.getState().diffReveal).toMatchObject({ path: "auth/redirect.ts", threadId: "t" });
  screen.getByRole("button", { name: "Remove file chip" }).click();
  expect(onRemove).toHaveBeenCalledWith("c");
});

// must-fix: undo belongs to the thread it was made in
it("undo never writes into another thread: switching threads drops the message", async () => {
  const user = userEvent.setup();
  const { save } = setup();
  useWorkspace.setState({ threads: {
    t: { id: "t", cwd: "/repo", active_run: null, worktree: { path: "/repo", branch: "fix/login", base: "main" } } as never,
    u: { id: "u", cwd: "/other", active_run: null, worktree: { path: "/other", branch: "fix/login", base: "main" } } as never,
  } });
  const view = render(<DiffPanel threadId="t" />);
  await ready();
  await user.click(screen.getByRole("button", { name: "Revert hunk" }));
  await user.click(within(await screen.findByRole("dialog", { hidden: true })).getByRole("button", { name: "Revert hunk" }));
  // The message is read by the Undo it offers, not by `role="status"`: the panel's own "Loading changes" state carries that role too,
  // and switching to a thread reads its diff, so a status query answers with the panel loading and this test failed on a slow read.
  await screen.findByRole("button", { name: /^Undo/ });
  expect(save).toHaveBeenCalledTimes(1);
  view.rerender(<DiffPanel threadId="u" />);
  await waitFor(() => expect(screen.queryByRole("button", { name: /^Undo/ })).toBeNull());
  expect(save).toHaveBeenCalledTimes(1);
});

it("hunk-revert-error: a failed undo says so and that nothing was changed", async () => {
  const user = userEvent.setup();
  const { save } = setup();
  await open();
  await user.click(screen.getByRole("button", { name: "Revert hunk" }));
  await user.click(within(await screen.findByRole("dialog", { hidden: true })).getByRole("button", { name: "Revert hunk" }));
  const toast = await screen.findByRole("status");
  save.mockRejectedValueOnce(new ApiFailure("file_conflict", "changed", 409));
  await user.click(within(toast).getByRole("button", { name: /^Undo/ }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Couldn’t undo the revert. Nothing was changed.");
});

// must-fix: Enter on a toolbar button presses it
it("Enter on the selection bar's Comment button opens the comment, and sends nothing", async () => {
  const user = userEvent.setup();
  setup();
  await open();
  const patch = screen.getByRole("group", { name: "Patch" });
  patch.focus();
  await user.keyboard("{ArrowDown}{ArrowDown}{ArrowDown}{ArrowDown}{Shift>}{ArrowDown}{/Shift}");
  const bar = await screen.findByRole("toolbar", { name: "Selection" });
  within(bar).getByRole("button", { name: "Comment" }).focus();
  await user.keyboard("{Enter}");
  expect(await screen.findByRole("textbox", { name: /Review comment on/ })).toBeInTheDocument();
  expect(useComposerChips.getState().chips.t ?? []).toHaveLength(0);
});

it("a new file has no earlier version to go back to, so it offers no Revert hunk", async () => {
  setup({ files: [{ path: "new.ts", status: "added", additions: 1, deletions: 0, patch: "@@ -0,0 +1 @@\n+hello\n" }] });
  await open();
  expect(screen.queryByRole("button", { name: "Revert hunk" })).toBeNull();
});

it("two reverts keep two undos: Undo takes the newest first", async () => {
  const user = userEvent.setup();
  const { save, diff } = setup();
  await open();
  for (let again = 0; again < 2; again += 1) {
    const reads = diff.mock.calls.length;
    await user.click(screen.getByRole("button", { name: "Revert hunk" }));
    await user.click(within(await screen.findByRole("dialog", { hidden: true })).getByRole("button", { name: "Revert hunk" }));
    await waitFor(() => expect(save).toHaveBeenCalledTimes(again + 1));
    // The save having been called is not the revert having finished, and in the second round the first revert's message is already on
    // screen, so `findByRole("status")` answers at once with the old one. A revert that is still writing ignores the next Undo
    // (`busy`). The panel reads the diff again only once the revert is over and its message is set, which is what to wait for.
    await waitFor(() => expect(diff.mock.calls.length).toBeGreaterThan(reads), READY);
    await screen.findByRole("status");
  }
  await user.click(screen.getByRole("button", { name: /^Undo/ }));
  await waitFor(() => expect(save).toHaveBeenCalledTimes(3));
  // The older revert can still be undone.
  expect(await screen.findByRole("button", { name: /^Undo/ })).toBeInTheDocument();
});

it("hunk-narrow: at the default panel width the hunk offers Revert hunk, Edit a line and Copy hunk in full", async () => {
  setup({ width: 380 });
  await open();
  expect(screen.getByRole("button", { name: "Revert hunk" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Edit a line" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Copy hunk" })).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Hunk actions" })).toBeNull();
});

it("hunk-narrow: Edit a line edits the line the pointer is on, else the hunk's first added line", async () => {
  const user = userEvent.setup();
  setup();
  await open();
  const patch = screen.getByRole("group", { name: "Patch" });
  await user.click(screen.getByRole("button", { name: "Edit a line" }));
  expect(screen.getByRole("textbox", { name: "Edit line 15" })).toBeInTheDocument();
  await user.keyboard("{Escape}");
  await user.hover(within(patch).getByText(/return inside/));
  await user.click(screen.getByRole("button", { name: "Edit a line" }));
  expect(screen.getByRole("textbox", { name: "Edit line 16" })).toBeInTheDocument();
});

it("hunk-revert-confirm: a one-line hunk reads Line 15 goes back, in the same dialog", async () => {
  const user = userEvent.setup();
  setup({ files: [{ ...REDIRECT, patch: HEADER + "@@ -15 +15 @@\n-  return \"/home\"\n+  const next = req.query.next\n" }] });
  await open();
  await user.click(screen.getByRole("button", { name: "Revert hunk" }));
  const dialog = await screen.findByRole("dialog", { name: "Revert this hunk?", hidden: true });
  expect(dialog).toHaveTextContent("Line 15 of auth/redirect.ts goes back to the last commit. You can undo it for 10 seconds afterwards.");
});

// F70: a file of a repository that is not the primary sends its repo_id on the read and the write.
const inRepo = (repoId: string) => ({ ...REDIRECT, repo_id: repoId } as FileDiff);
const revertHunk = async (user: ReturnType<typeof userEvent.setup>) => {
  await user.click(screen.getByRole("button", { name: "Revert hunk" }));
  await user.click(within(await screen.findByRole("dialog", { hidden: true })).getByRole("button", { name: "Revert hunk" }));
};

it("sends the repo_id of a non-primary repository on the read and the revert, with the repo-relative path and no checkout lookup", async () => {
  const user = userEvent.setup();
  const { save, read } = setup({ files: [inRepo("planner")] });
  useWorkspace.setState({ threads: { t: { id: "t", project_id: "p", cwd: "/repo", active_run: null, worktree: { path: "/repo", branch: "fix/login", base: "main" } } as never } });
  await open();
  await revertHunk(user);
  await waitFor(() => expect(save).toHaveBeenCalledWith("t", { path: "auth/redirect.ts", content: BEFORE, base_revision: "r1", repo_id: "planner" }));
  expect(read).toHaveBeenCalledWith("t", "auth/redirect.ts", undefined, "planner");
  expect(api.resolveThreadPath).not.toHaveBeenCalled();
  // Undo is a write of the same file in the same repository.
  await user.click(within(await screen.findByRole("status")).getByRole("button", { name: /^Undo/ }));
  await waitFor(() => expect(save).toHaveBeenLastCalledWith("t", { path: "auth/redirect.ts", content: DISK, base_revision: "r2", repo_id: "planner" }));
});

it("leaves repo_id out for the primary repository, whose id is the project's", async () => {
  const user = userEvent.setup();
  const { save, read } = setup({ files: [inRepo("p")] });
  useWorkspace.setState({ threads: { t: { id: "t", project_id: "p", cwd: "/repo", active_run: null, worktree: { path: "/repo", branch: "fix/login", base: "main" } } as never } });
  await open();
  await revertHunk(user);
  await waitFor(() => expect(save).toHaveBeenCalledWith("t", { path: "auth/redirect.ts", content: BEFORE, base_revision: "r1" }));
  expect(read).toHaveBeenCalledWith("t", "auth/redirect.ts", undefined, undefined);
});

it("saves a line edit with the repo_id of a non-primary repository", async () => {
  const user = userEvent.setup();
  const { save } = setup({ files: [inRepo("planner")] });
  useWorkspace.setState({ threads: { t: { id: "t", project_id: "p", cwd: "/repo", active_run: null, worktree: { path: "/repo", branch: "fix/login", base: "main" } } as never } });
  await open();
  await user.click(screen.getAllByRole("button", { name: "Edit this line" })[2]!);
  await user.type(screen.getByRole("textbox", { name: "Edit line 16" }), "!");
  await user.keyboard("{Meta>}{Enter}{/Meta}");
  await waitFor(() => expect(save).toHaveBeenCalledWith("t", expect.objectContaining({ path: "auth/redirect.ts", repo_id: "planner" })));
});

it("shows the service's words for repo_untrusted (409) and not the changed-file message", async () => {
  const user = userEvent.setup();
  const { save } = setup({ files: [inRepo("planner")] });
  useWorkspace.setState({ threads: { t: { id: "t", project_id: "p", cwd: "/repo", active_run: null, worktree: { path: "/repo", branch: "fix/login", base: "main" } } as never } });
  save.mockRejectedValue(new ApiFailure("repo_untrusted", "Trust this repository before using it.", 409));
  await open();
  await revertHunk(user);
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Trust this repository before using it. Nothing was changed.");
  expect(alert).not.toHaveTextContent("has changed since this diff was read");
});

// hunk-revert-staged, hunk-revert-partial
const SECOND = "@@ -30,2 +31,2 @@ inside(path)\n export function inside(path) {\n-  return path.startsWith(\"/\")\n+  return path.startsWith(\"/\") && !path.startsWith(\"//\")\n }\n";
const TWO: FileDiff = { ...REDIRECT, patch: HEADER + HUNK + SECOND };
const STAGED_TIP = "Staged: unstage it in your Git tool first";
const PARTLY_TIP = "Partly staged: unstage it in your Git tool first";
const withStaging = (hunk_staging?: FileDiff["hunk_staging"], file: FileDiff = REDIRECT): FileDiff => ({ ...file, hunk_staging });
const hunkHeaders = () => Array.from(screen.getByRole("group", { name: "Patch" }).querySelectorAll<HTMLElement>(".pd-hh"));

it("hunk-revert-staged: a staged hunk turns Revert hunk and Edit a line off with the reason, and Copy hunk stays on", async () => {
  setup({ files: [withStaging(["staged"])] });
  await open();
  const revert = screen.getByRole("button", { name: "Revert hunk (staged: unstage it first)" });
  const edit = screen.getByRole("button", { name: "Edit a line (staged: unstage it first)" });
  for (const control of [revert, edit]) {
    expect(control).toBeDisabled();
    expect(control).toHaveAttribute("title", STAGED_TIP);
    expect(control).toHaveAccessibleDescription(STAGED_TIP);
  }
  expect(screen.getByRole("button", { name: "Copy hunk" })).toBeEnabled();
  expect(screen.queryByRole("button", { name: "Edit this line" })).toBeNull();
});

it("hunk-revert-partial: a partly staged hunk is off as well, with its own tip", async () => {
  setup({ files: [withStaging(["partial"])] });
  await open();
  const revert = screen.getByRole("button", { name: "Revert hunk (partly staged: unstage it first)" });
  const edit = screen.getByRole("button", { name: "Edit a line (partly staged: unstage it first)" });
  expect(revert).toBeDisabled();
  expect(edit).toBeDisabled();
  expect(revert).toHaveAttribute("title", PARTLY_TIP);
  expect(edit).toHaveAccessibleDescription(PARTLY_TIP);
  expect(screen.getByRole("button", { name: "Copy hunk" })).toBeEnabled();
});

it("hunk-revert-staged: a hunk with nothing staged keeps both on", async () => {
  setup({ files: [withStaging(["none"])] });
  await open();
  expect(screen.getByRole("button", { name: "Revert hunk" })).toBeEnabled();
  expect(screen.getByRole("button", { name: "Edit a line" })).toBeEnabled();
  expect(screen.getAllByRole("button", { name: "Edit this line" }).length).toBeGreaterThan(0);
});

it("hunk-revert-staged: a diff without hunk_staging, or one that stops short of the hunk, keeps both on", async () => {
  setup({ files: [withStaging(undefined, TWO)] });
  const first = await open().then(() => hunkHeaders());
  expect(first).toHaveLength(2);
  for (const header of first) expect(within(header).getByRole("button", { name: "Revert hunk" })).toBeEnabled();
  cleanup();
  vi.restoreAllMocks();
  setup({ files: [withStaging([], TWO)] });
  await open();
  for (const header of hunkHeaders()) expect(within(header).getByRole("button", { name: "Edit a line" })).toBeEnabled();
  cleanup();
  vi.restoreAllMocks();
  setup({ files: [withStaging(["staged"], TWO)] });
  await open();
  const [one, two] = hunkHeaders() as [HTMLElement, HTMLElement];
  expect(within(one).getByRole("button", { name: /^Revert hunk \(staged/ })).toBeDisabled();
  expect(within(two).getByRole("button", { name: "Revert hunk" })).toBeEnabled();
});

it("hunk-revert-staged: two hunks of one file each take their own state", async () => {
  setup({ files: [withStaging(["none", "partial"], TWO)] });
  await open();
  const [one, two] = hunkHeaders() as [HTMLElement, HTMLElement];
  expect(within(one).getByRole("button", { name: "Revert hunk" })).toBeEnabled();
  expect(within(one).getByRole("button", { name: "Edit a line" })).toBeEnabled();
  expect(within(two).getByRole("button", { name: "Revert hunk (partly staged: unstage it first)" })).toBeDisabled();
  expect(within(two).getByRole("button", { name: "Edit a line (partly staged: unstage it first)" })).toBeDisabled();
});

it("hunk-revert-staged: the revert is never sent from a staged hunk", async () => {
  const user = userEvent.setup();
  const { save, read } = setup({ files: [withStaging(["staged"])] });
  await open();
  await user.click(screen.getByRole("button", { name: /^Revert hunk \(staged/ }));
  await user.dblClick(screen.getByText("const next = req.query.next"));
  expect(screen.queryByRole("dialog", { hidden: true })).toBeNull();
  expect(screen.queryByText("Save line")).toBeNull();
  expect(save).not.toHaveBeenCalled();
  expect(read).not.toHaveBeenCalled();
});

it("hunk-revert-staged: a revert dialog opened before the hunk was staged closes when the staging update arrives and sends nothing", async () => {
  const user = userEvent.setup();
  const { diff, save, read } = setup();
  await open();
  await user.click(screen.getByRole("button", { name: "Revert hunk" }));
  await screen.findByRole("dialog", { hidden: true });
  diff.mockResolvedValue([withStaging(["staged"])]);
  await user.click(screen.getByRole("button", { name: "Refresh" }));
  await screen.findByRole("button", { name: /^Revert hunk \(staged/ });
  expect(screen.queryByRole("dialog", { hidden: true })).toBeNull();
  expect(save).not.toHaveBeenCalled();
  expect(read).not.toHaveBeenCalled();
});

it("hunk-revert-staged: a line editor opened before the hunk was staged closes when the staging update arrives and saves nothing", async () => {
  const user = userEvent.setup();
  const { diff, save, read } = setup();
  await open();
  await user.click(screen.getAllByRole("button", { name: "Edit this line" })[2]!);
  await screen.findByRole("textbox", { name: "Edit line 16" });
  diff.mockResolvedValue([withStaging(["staged"])]);
  await user.click(screen.getByRole("button", { name: "Refresh" }));
  await screen.findByRole("button", { name: /^Revert hunk \(staged/ });
  expect(screen.queryByRole("textbox", { name: "Edit line 16" })).toBeNull();
  expect(save).not.toHaveBeenCalled();
  expect(read).not.toHaveBeenCalled();
});
