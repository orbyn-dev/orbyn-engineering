import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useRef } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { ComposerChip, ReviewChip } from "../../../../product/composer/composerContext";
import { useComposerChips } from "../../../../product/state/composerChipStore";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { ComposerChipShelf, copyChips } from "../ComposerChips";

const pull = (id = "p", number = 7, title = "Fix login"): ComposerChip => ({
  id,
  kind: "pull",
  number,
  title,
  url: `https://example.com/pull/${number}`,
});

const review = (over: Partial<Omit<ReviewChip, "kind">> = {}): ReviewChip => ({
  id: "r",
  path: "src/a.ts",
  line: 3,
  comment: "look here",
  excerpt: "const a = 1;",
  sourceRevision: "r1",
  sourceCwd: "/repo",
  ...over,
  kind: "review",
});

type FileChip = Extract<ComposerChip, { kind: "file" }>;

const file = (over: Partial<Omit<FileChip, "kind">> = {}): FileChip => ({
  id: "f",
  path: "src/a.ts",
  line: 15,
  endLine: 16,
  excerpt: "x",
  language: "typescript",
  ...over,
  kind: "file",
});

const citation = (id: string, text = id): ComposerChip => ({
  id,
  kind: "citation",
  threadId: "worker-1",
  text,
});

function setClipboard(value: unknown) {
  Object.defineProperty(navigator, "clipboard", { value, configurable: true });
}

beforeEach(() => {
  useComposerChips.setState({ chips: {}, sent: {}, reviewDrafts: {} });
  useWorkspace.setState({ threads: {} });
  window.location.hash = "#/threads/t";
});

afterEach(() => {
  useComposerChips.setState({ chips: {}, sent: {}, reviewDrafts: {} });
  setClipboard(undefined);
  vi.restoreAllMocks();
});

it("writes the prompt and rich text forms through ClipboardItem when the browser has it", async () => {
  class FakeClipboardItem {
    constructor(readonly items: Record<string, Blob>) {}
  }
  vi.stubGlobal("ClipboardItem", FakeClipboardItem);
  const write = vi.fn(async (_items: ClipboardItem[]) => undefined);
  setClipboard({ write });

  expect(await copyChips([pull()])).toBe(true);
  const items = write.mock.calls[0]?.[0];
  expect(items).toHaveLength(1);
  const item = items?.[0] as unknown as { items: Record<string, Blob> };
  expect(await item.items["text/plain"]?.text()).toBe("Pull request: [#7 Fix login](https://example.com/pull/7)");
  const html = await item.items["text/html"]?.text();
  expect(html).toContain("data-orbyn-composer=");
  expect(html).toContain("#7 Fix login");
  expect(html).toContain("&quot;version&quot;:1");
});

it("falls back to plain text without ClipboardItem, and writes nothing when the clipboard has no writer", async () => {
  vi.stubGlobal("ClipboardItem", undefined);
  const writeText = vi.fn(async (_text: string) => undefined);
  setClipboard({ writeText });
  expect(await copyChips([pull()])).toBe(true);
  expect(writeText).toHaveBeenCalledWith("Pull request: [#7 Fix login](https://example.com/pull/7)");

  setClipboard({});
  expect(await copyChips([pull()])).toBe(false);
});

it("reports a chip with no readable form, no clipboard, or a refused write as not copied", async () => {
  vi.stubGlobal("ClipboardItem", undefined);
  setClipboard({ writeText: vi.fn(async (_text: string) => undefined) });
  expect(await copyChips([])).toBe(false);
  expect(await copyChips([{ id: "bad", kind: "pull", number: 0, title: "", url: "" } as ComposerChip])).toBe(false);

  setClipboard(undefined);
  expect(await copyChips([pull()])).toBe(false);

  setClipboard({ writeText: vi.fn(async () => Promise.reject(new Error("blocked"))) });
  expect(await copyChips([pull()])).toBe(false);
});

it("draws no shelf for no chips", () => {
  const { container } = render(
    <ComposerChipShelf threadId="t" chips={[]} onRemove={() => undefined} onCopy={() => undefined} />,
  );
  expect(container).toBeEmptyDOMElement();
});

it("draws each chip with copy and remove controls, and Copy all only for more than one chip", async () => {
  const user = userEvent.setup();
  const terminal: ComposerChip = { id: "term", kind: "terminal", title: "npm test", output: "ok", lineStart: 1, lineEnd: 2, exitCode: 1 };
  const onRemove = vi.fn();
  const onCopy = vi.fn();
  const first = pull("p1");
  const one = render(<ComposerChipShelf threadId="t" chips={[first]} onRemove={onRemove} onCopy={onCopy} />);
  const list = screen.getByRole("list", { name: "Context chips" });
  expect(within(list).getByText("#7 Fix login")).toHaveAttribute("title", "#7 Fix login");
  expect(within(list).queryByRole("button", { name: "Copy all chips" })).toBeNull();
  await user.click(within(list).getByRole("button", { name: "Copy pull chip: #7 Fix login" }));
  expect(onCopy).toHaveBeenCalledWith([first]);
  await user.click(within(list).getByRole("button", { name: "Remove pull chip: #7 Fix login" }));
  expect(onRemove).toHaveBeenCalledWith("p1");
  one.unmount();

  const second = terminal;
  render(<ComposerChipShelf threadId="t" chips={[first, second]} onRemove={onRemove} onCopy={onCopy} />);
  const two = screen.getByRole("list", { name: "Context chips" });
  expect(within(two).getAllByRole("listitem")).toHaveLength(3);
  expect(within(two).getByText("npm test lines 1–2 · exit 1")).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Copy all chips" }));
  expect(onCopy).toHaveBeenLastCalledWith([first, second]);
});

it("takes a file chip selected in Changes back there only when the thread names its checkout", async () => {
  const user = userEvent.setup();
  const chip = file({ fromDiff: true });
  useWorkspace.setState({ threads: { t: { id: "t", cwd: "/repo" } as never } });
  const first = render(<ComposerChipShelf threadId="t" chips={[chip]} onRemove={() => undefined} onCopy={() => undefined} />);
  await user.click(screen.getByRole("button", { name: "src/a.ts:15–16" }));
  expect(useUi.getState().diffReveal).toMatchObject({ path: "src/a.ts", threadId: "t", cwd: "/repo" });

  first.unmount();
  useWorkspace.setState({ threads: {} });
  render(<ComposerChipShelf threadId="t" chips={[chip]} onRemove={() => undefined} onCopy={() => undefined} />);
  expect(screen.getByText("src/a.ts:15–16").tagName).toBe("SPAN");
});

it("opens a review comment in a dialog, edits it in the store and saves the trimmed text", async () => {
  const user = userEvent.setup();
  const chip = review();
  const onUpdate = vi.fn((_chip: ReviewChip) => true);
  const onRemove = vi.fn();
  render(<ComposerChipShelf threadId="t" chips={[chip]} onRemove={onRemove} onCopy={() => undefined} onUpdate={onUpdate} />);
  await user.click(screen.getByRole("button", { name: "Review comment src/a.ts:3" }));
  expect(useComposerChips.getState().reviewDrafts.t).toEqual({ chipId: "r", text: "look here" });
  const dialog = screen.getByRole("dialog", { name: "Review comment src/a.ts:3" });
  expect(within(dialog).getByText("const a = 1;")).toBeVisible();
  const textarea = within(dialog).getByRole("textbox", { name: "Review comment" });
  expect(textarea).toHaveValue("look here");

  fireEvent.change(textarea, { target: { value: "  better wording  " } });
  expect(useComposerChips.getState().reviewDrafts.t).toEqual({ chipId: "r", text: "  better wording  " });
  await user.click(within(dialog).getByRole("button", { name: "Save comment" }));
  expect(onUpdate).toHaveBeenCalledWith({ ...chip, comment: "better wording" });
  expect(onRemove).not.toHaveBeenCalled();
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(useComposerChips.getState().reviewDrafts.t).toBeUndefined();
});

it("keeps the dialog open with a sentence when the comment would make the message too long", async () => {
  const user = userEvent.setup();
  const chip = review();
  const onUpdate = vi.fn((_chip: ReviewChip) => false);
  render(<ComposerChipShelf threadId="t" chips={[chip]} onRemove={() => undefined} onCopy={() => undefined} onUpdate={onUpdate} />);
  await user.click(screen.getByRole("button", { name: "Review comment src/a.ts:3" }));
  const dialog = screen.getByRole("dialog", { name: "Review comment src/a.ts:3" });
  await user.click(within(dialog).getByRole("button", { name: "Save comment" }));
  expect(within(dialog).getByRole("alert")).toHaveTextContent(
    "This comment would make your message too long. Shorten it before saving.",
  );
  expect(onUpdate).toHaveBeenLastCalledWith({ ...chip, comment: "look here" });
  expect(screen.getByRole("dialog", { name: "Review comment src/a.ts:3" })).toBeVisible();
});

it("removes a review comment, closes on Cancel, and never saves a blank or read-only comment", async () => {
  const user = userEvent.setup();
  const chip = review();
  const onRemove = vi.fn();
  const first = render(<ComposerChipShelf threadId="t" chips={[chip]} onRemove={onRemove} onCopy={() => undefined} onUpdate={() => true} />);
  await user.click(screen.getByRole("button", { name: "Review comment src/a.ts:3" }));
  let dialog = screen.getByRole("dialog", { name: "Review comment src/a.ts:3" });
  const textarea = within(dialog).getByRole("textbox", { name: "Review comment" });
  fireEvent.change(textarea, { target: { value: "   " } });
  expect(within(dialog).getByRole("button", { name: "Save comment" })).toBeDisabled();
  await user.click(within(dialog).getByRole("button", { name: "Remove comment" }));
  expect(onRemove).toHaveBeenCalledWith("r");
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(useComposerChips.getState().reviewDrafts.t).toBeUndefined();
  first.unmount();

  render(<ComposerChipShelf threadId="t" chips={[chip]} onRemove={() => undefined} onCopy={() => undefined} />);
  await user.click(screen.getByRole("button", { name: "Review comment src/a.ts:3" }));
  dialog = screen.getByRole("dialog", { name: "Review comment src/a.ts:3" });
  const readOnly = within(dialog).getByRole("textbox", { name: "Review comment" });
  expect(readOnly).toHaveProperty("readOnly", true);
  expect(within(dialog).queryByRole("button", { name: "Save comment" })).toBeNull();
  await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(useComposerChips.getState().reviewDrafts.t).toBeUndefined();
});

it("draws no excerpt line when a review comment has none", async () => {
  const user = userEvent.setup();
  const chip = review({ excerpt: null });
  render(<ComposerChipShelf threadId="t" chips={[chip]} onRemove={() => undefined} onCopy={() => undefined} onUpdate={() => true} />);
  await user.click(screen.getByRole("button", { name: "Review comment src/a.ts:3" }));
  const dialog = screen.getByRole("dialog", { name: "Review comment src/a.ts:3" });
  expect(dialog.querySelector(".review-chip-excerpt")).toBeNull();
  expect(within(dialog).getByRole("button", { name: "Save comment" })).toBeEnabled();
});

const EMPTY_CHIPS: readonly ComposerChip[] = [];

function StoreBackedShelf({ threadId = "t", onRemove }: { threadId?: string; onRemove?: (id: string) => void }) {
  const fieldRef = useRef<HTMLTextAreaElement>(null);
  const chips = useComposerChips((state) => state.chips[threadId] ?? EMPTY_CHIPS);
  return (
    <div>
      <button type="button">Elsewhere</button>
      <ComposerChipShelf
        threadId={threadId}
        chips={chips}
        onRemove={onRemove ?? ((id) => useComposerChips.getState().remove(threadId, id))}
        onCopy={() => undefined}
        onEmptyFocus={() => fieldRef.current?.focus()}
      />
      <textarea ref={fieldRef} aria-label="Draft" />
    </div>
  );
}

it("moves focus to the next, previous, or empty target when removing chips and never steals focus on background removal", async () => {
  const user = userEvent.setup();
  const [c1, c2, c3, c4] = [citation("c1", "First"), citation("c2", "Second"), citation("c3", "Third"), citation("c4", "Fourth")];
  useComposerChips.setState({ chips: { t: [c1, c2, c3, c4] } });
  render(<StoreBackedShelf />);

  const removeBtn = (label: string) => screen.getByRole("button", { name: `Remove citation chip: ${label}` });
  removeBtn("First").focus();
  await user.keyboard("{Enter}");
  expect(removeBtn("Second")).toHaveFocus();

  removeBtn("Third").focus();
  await user.keyboard(" ");
  expect(removeBtn("Fourth")).toHaveFocus();

  await user.click(removeBtn("Fourth"));
  expect(removeBtn("Second")).toHaveFocus();

  await user.click(removeBtn("Second"));
  expect(screen.getByRole("textbox", { name: "Draft" })).toHaveFocus();

  useComposerChips.setState({ chips: { t: [c1, c2] } });
  const elsewhere = screen.getByRole("button", { name: "Elsewhere" });
  elsewhere.focus();
  act(() => useComposerChips.getState().remove("t", "c1"));
  expect(elsewhere).toHaveFocus();
  act(() => useComposerChips.getState().remove("t", "c2"));
  expect(elsewhere).toHaveFocus();
});

it("clears pending focus on thread switch or blur, and focuses replacement chips when swapped atomically", async () => {
  const user = userEvent.setup();
  const [c1, c2] = [citation("c1", "First"), citation("c2", "Second")];
  const removeBtn = (label: string) => screen.getByRole("button", { name: `Remove citation chip: ${label}` });

  // (a) Switching threadId clears pending focus so the new thread never steals focus.
  useComposerChips.setState({ chips: { t1: [c1], t2: [c2] } });
  const view = render(<StoreBackedShelf threadId="t1" onRemove={() => undefined} />);
  removeBtn("First").focus();
  await user.keyboard("{Enter}");
  view.rerender(<StoreBackedShelf threadId="t2" />);
  expect(removeBtn("Second")).not.toHaveFocus();
  expect(screen.getByRole("textbox", { name: "Draft" })).not.toHaveFocus();
  view.unmount();

  // (b) Moving focus away clears pending focus so a later background removal does not steal focus.
  const onEmptyFocus = vi.fn();
  const delayed = render(
    <div>
      <button type="button">Elsewhere</button>
      <ComposerChipShelf threadId="t" chips={[c1]} onRemove={() => undefined} onCopy={() => undefined} onEmptyFocus={onEmptyFocus} />
    </div>,
  );
  removeBtn("First").focus();
  await user.keyboard("{Enter}");
  const elsewhere = screen.getByRole("button", { name: "Elsewhere" });
  await user.click(elsewhere);
  elsewhere.blur();
  delayed.rerender(
    <div>
      <button type="button">Elsewhere</button>
      <ComposerChipShelf threadId="t" chips={[]} onRemove={() => undefined} onCopy={() => undefined} onEmptyFocus={onEmptyFocus} />
    </div>,
  );
  expect(onEmptyFocus).not.toHaveBeenCalled();
  delayed.unmount();

  // (c) Simultaneous removal + replacement chip focuses the replacement chip's Remove button.
  useComposerChips.setState({ chips: { t: [c1] } });
  render(<StoreBackedShelf onRemove={() => useComposerChips.setState({ chips: { t: [c2] } })} />);
  removeBtn("First").focus();
  await user.keyboard("{Enter}");
  expect(removeBtn("Second")).toHaveFocus();
});
