import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { Viewer } from "../files/FileViewer";
import { EditorTitleExtras } from "./EditorTitleExtras";
import { SaveChangesDialog } from "./SaveChangesDialog";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { fileTabId, useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { fileKey, saveSession, useEditorSessions } from "./editorSessions";
import { useFileTabMenu } from "./useFileTabMenu";

const TEXT = "import { a } from \"./a\"\n\nexport const LIMIT = 25\nexport const next = 1\nnext()\n";

interface Served {
  content?: string;
  /** What the write route answers: a status and a body, or a saved file. */
  put?: { status: number; body: unknown };
  puts: { path: string; content: string; base_revision: string | null }[];
}

/** The content route, the write route and an empty editor list. */
function serve(options: Partial<Served> = {}) {
  const state: Served = { content: TEXT, puts: [], ...options };
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string, init?: RequestInit) => {
      const url = String(input);
      if (url.includes("/api/editors")) return new Response("[]");
      if (init?.method === "PUT") {
        const body = JSON.parse(String(init.body));
        state.puts.push(body);
        if (state.put && state.put.status !== 200) return new Response(JSON.stringify(state.put.body), { status: state.put.status });
        return new Response(JSON.stringify({ path: body.path, revision: "r2", content: body.content, size: body.content.length, binary: false, truncated: false }));
      }
      return new Response(JSON.stringify({ path: "auth/redirect.ts", revision: "r1", content: state.content, size: 10, binary: false, truncated: false }));
    }),
  );
  return state;
}

function open() {
  return render(
    <>
      <EditorTitleExtras threadId="t" tabId="tab" onSave={() => void saveSession(KEY)} />
      <Viewer threadId="t" tabId="tab" path="auth/redirect.ts" line={null} />
    </>,
  );
}
const KEY = fileKey("t", "/repo", "auth/redirect.ts");
const editor = () => screen.findByRole("textbox", { name: "Edit auth/redirect.ts" });

beforeEach(() => {
  useEditorSessions.setState({ sessions: {}, locked: {} });
  useComposerChips.setState({ chips: {} });
  useWorkspace.setState({ threads: { t: { id: "t", cwd: "/repo" } as never } });
});
afterEach(() => vi.restoreAllMocks());

it("labels Find, Go to line and Save for a Windows client", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
  serve();
  open();
  await editor();
  expect(screen.getByRole("button", { name: "Find Ctrl+F" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Go to line Ctrl+G" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Save" })).toHaveAttribute("title", "Save Ctrl+S");
});

it("uses the Mac user agent for editor labels when navigator.platform is empty", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("");
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue("Mozilla/5.0 (Macintosh; Intel Mac OS X)");
  serve();
  open();
  await editor();
  expect(screen.getByRole("button", { name: "Find ⌘F" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Go to line ⌘G" })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Save" })).toHaveAttribute("title", "Save ⌘S");
});

it("editor-default: opens a text file as an editor: crumb, text, cursor, language, and Saved", async () => {
  serve();
  open();
  expect(await editor()).toHaveValue(TEXT);
  expect(screen.getByText("redirect.ts")).toBeInTheDocument();
  expect(screen.getByText("auth")).toBeInTheDocument();
  expect(screen.getByText("Ln 1, Col 1")).toBeInTheDocument();
  expect(screen.getByText("TypeScript · UTF-8 · LF · 2 spaces")).toBeInTheDocument();
  expect(screen.getByText("Saved")).toBeInTheDocument();
  // Save is there and off until something changes.
  expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
  // No bar of the older viewer.
  expect(screen.queryByRole("button", { name: "Copy contents" })).toBeNull();
});

it("x-files-edit, editor-unsaved: marks unsaved changes in the header and the status bar, and saves with the revision it started from", async () => {
  const served = serve();
  open();
  const box = await editor();
  await userEvent.type(box, "!");
  expect(screen.getByText("Unsaved", { selector: ".ed-unsaved" })).toBeInTheDocument();
  expect(screen.getAllByText("Unsaved")).toHaveLength(2);
  expect(useEditorSessions.getState().sessions[KEY]?.text).toBe(`${TEXT}!`);
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.getByText("Saved")).toBeInTheDocument());
  expect(served.puts).toEqual([{ path: "auth/redirect.ts", content: `${TEXT}!`, base_revision: "r1" }]);
  expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
  // The next save starts from the revision the first one wrote.
  await userEvent.type(box, "?");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(served.puts).toHaveLength(2));
  expect(served.puts[1]?.base_revision).toBe("r2");
});

it("saves with Ctrl+S in this test window (⌘S on a Mac), and only when there is something to save", async () => {
  const served = serve();
  open();
  const box = await editor();
  fireEvent.keyDown(box, { key: "s", ctrlKey: true });
  expect(served.puts).toHaveLength(0);
  await userEvent.type(box, "x");
  fireEvent.keyDown(box, { key: "s", ctrlKey: true });
  await waitFor(() => expect(served.puts).toHaveLength(1));
});

it("editor-save-error: keeps the text and says why when a save fails, and Try again repeats it", async () => {
  const served = serve({ put: { status: 500, body: { code: "io", message: "Permission denied (os error 13)" } } });
  open();
  await userEvent.type(await editor(), "x");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Couldn’t save auth/redirect.ts. The file is read-only. Your changes are still here.");
  expect(screen.getAllByText("Unsaved")).toHaveLength(2);
  served.put = undefined;
  await userEvent.click(screen.getByRole("button", { name: "Try again" }));
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  expect(served.puts).toHaveLength(2);
  expect(screen.getByText("Saved")).toBeInTheDocument();
});

it("says a deleted file was deleted when the service finds nothing to write over (editor-save-error)", async () => {
  serve({ put: { status: 409, body: { code: "file_conflict", message: "changed", detail: { revision: null } } } });
  open();
  await userEvent.type(await editor(), "x");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("The file was deleted.");
});

it("editor-conflict: asks when the file changed on disk: Reload drops mine, Keep mine saves over it", async () => {
  const served = serve({ put: { status: 409, body: { code: "file_conflict", message: "changed", detail: { revision: "r9" } } } });
  open();
  await userEvent.type(await editor(), "x");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  const banner = await screen.findByRole("alert");
  expect(banner).toHaveTextContent("Changed on disk since you opened it.");
  // Nothing is chosen for the person: the text is still mine.
  expect(await editor()).toHaveValue(`${TEXT}x`);

  served.put = undefined;
  await userEvent.click(screen.getByRole("button", { name: "Keep mine" }));
  await waitFor(() => expect(served.puts).toHaveLength(2));
  expect(served.puts[1]).toEqual({ path: "auth/redirect.ts", content: `${TEXT}x`, base_revision: "r9" });
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
});

it("Reload brings back what is on disk and clears the unsaved mark", async () => {
  const served = serve({ put: { status: 409, body: { code: "file_conflict", message: "changed", detail: { revision: "r9" } } } });
  open();
  await userEvent.type(await editor(), "x");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await screen.findByRole("alert");
  served.content = "on disk\n";
  await userEvent.click(screen.getByRole("button", { name: "Reload" }));
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  expect(await editor()).toHaveValue("on disk\n");
  expect(screen.getByText("Saved")).toBeInTheDocument();
});

it("editor-find: finds, counts and steps through matches, and says No matches", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
  serve();
  open();
  await editor();
  expect(screen.getByRole("button", { name: "Save" })).toHaveAttribute("title", "Save ⌘S");
  const find = screen.getByRole("button", { name: "Find ⌘F" });
  expect(find).toHaveAttribute("aria-pressed", "false");
  await userEvent.click(find);
  expect(find).toHaveAttribute("aria-pressed", "true");
  const field = screen.getByRole("textbox", { name: "Find in file" });
  await userEvent.type(field, "next");
  expect(screen.getByText("1 of 2")).toBeInTheDocument();
  await userEvent.keyboard("{Enter}");
  expect(screen.getByText("2 of 2")).toBeInTheDocument();
  await userEvent.keyboard("{Shift>}{Enter}{/Shift}");
  expect(screen.getByText("1 of 2")).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Next match" }));
  expect(screen.getByText("2 of 2")).toBeInTheDocument();
  await userEvent.clear(field);
  await userEvent.type(field, "zzz");
  expect(screen.getByText("No matches")).toBeInTheDocument();
  expect(field).toHaveValue("zzz");
  await userEvent.keyboard("{Escape}");
  expect(screen.queryByRole("search")).toBeNull();
  expect(find).toHaveAttribute("aria-pressed", "false");
});

it("opens Find with Ctrl+F in this test window (⌘F on a Mac) from the code", async () => {
  serve();
  open();
  const box = await editor();
  fireEvent.keyDown(box, { key: "f", ctrlKey: true });
  expect(await screen.findByRole("textbox", { name: "Find in file" })).toBeInTheDocument();
});

it("editor-goto: goes to a line, says how many there are, and clamps a number outside them", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
  serve();
  open();
  const box = await editor();
  const goto = screen.getByRole("button", { name: "Go to line ⌘G" });
  await userEvent.click(goto);
  expect(goto).toHaveAttribute("aria-pressed", "true");
  expect(screen.getByText("1 to 6")).toBeInTheDocument();
  const field = screen.getByRole("textbox", { name: "Line number" });
  await userEvent.clear(field);
  await userEvent.type(field, "4{Enter}");
  expect(screen.getByText("Ln 4, Col 1")).toBeInTheDocument();
  await userEvent.click(goto);
  await userEvent.click(goto);
  await userEvent.clear(screen.getByRole("textbox", { name: "Line number" }));
  await userEvent.type(screen.getByRole("textbox", { name: "Line number" }), "999{Enter}");
  expect(screen.getByRole("textbox", { name: "Line number" })).toHaveValue("6");
  expect(screen.getByText("Ln 6, Col 1")).toBeInTheDocument();
  expect(box).toBeInTheDocument();
});

it("editor-loading: shows the wait as grey lines only once it passes 400 ms", async () => {
  vi.useFakeTimers();
  vi.stubGlobal("fetch", vi.fn(() => new Promise(() => undefined)));
  const view = open();
  expect(screen.getByText("Loading file")).toBeInTheDocument();
  expect(view.container.querySelectorAll(".ed-skel i")).toHaveLength(0);
  expect(screen.getByText("Opening…")).toBeInTheDocument();
  await act(async () => vi.advanceTimersByTime(450));
  expect(view.container.querySelectorAll(".ed-skel i")).toHaveLength(10);
  vi.useRealTimers();
});

it("keeps unsaved text when the tab is left and shown again, and drops a clean one", async () => {
  serve();
  const first = open();
  await userEvent.type(await editor(), "kept");
  first.unmount();
  expect(useEditorSessions.getState().sessions[KEY]?.text).toBe(`${TEXT}kept`);
  const second = open();
  expect(await editor()).toHaveValue(`${TEXT}kept`);
  second.unmount();

  useEditorSessions.setState({ sessions: {} });
  const third = open();
  await editor();
  third.unmount();
  expect(useEditorSessions.getState().sessions[KEY]).toBeUndefined();
});

it("editor-close-confirm: asks Save, Don’t save or Cancel, with Save as the default", async () => {
  const onSave = vi.fn();
  const onDiscard = vi.fn();
  const onCancel = vi.fn();
  render(<SaveChangesDialog path="auth/redirect.ts" onSave={onSave} onDiscard={onDiscard} onCancel={onCancel} />);
  expect(screen.getByRole("dialog", { name: "Save changes to redirect.ts?" })).toBeInTheDocument();
  expect(screen.getByText("Your changes to auth/redirect.ts will be lost if you don’t save them.")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Save" })).toHaveFocus();
  fireEvent.keyDown(document, { key: "Enter", metaKey: true });
  expect(onSave).toHaveBeenCalledTimes(1);
  await userEvent.click(screen.getByRole("button", { name: "Don’t save" }));
  expect(onDiscard).toHaveBeenCalledTimes(1);
  await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
  expect(onCancel).toHaveBeenCalledTimes(1);
});

/** Moves the pointer over the gutter at a line (19 px rows under 4 px of padding). */
const pointAt = (container: HTMLElement, line: number) => fireEvent.mouseMove(container.querySelector(".ed-gutw")!, { clientY: 4 + (line - 1) * 19 + 5 });

it("editor-comment: comments on a line from the gutter's +, as a chip for the next message with the file and line (D19)", async () => {
  serve();
  const view = open();
  await editor();
  expect(screen.queryByRole("button", { name: /^Comment on line/ })).toBeNull();
  pointAt(view.container, 3);
  await userEvent.click(screen.getByRole("button", { name: "Comment on line 3" }));
  await userEvent.type(screen.getByRole("textbox", { name: "File comment" }), "Why 25?");
  expect(screen.getByText((_, element) => element?.tagName === "LABEL" && element.textContent?.startsWith("Comment on auth/redirect.ts:3") === true)).toBeInTheDocument();
  await userEvent.click(screen.getByRole("button", { name: "Add comment" }));
  expect(useComposerChips.getState().chips["t"]).toEqual([
    expect.objectContaining({ kind: "review", path: "auth/redirect.ts", line: 3, comment: "Why 25?", excerpt: "export const LIMIT = 25", sourceRevision: "r1", sourceCwd: "/repo" }),
  ]);
  expect(useUi.getState().toasts.at(-1)?.text).toBe("Review comment added to your message");
  // The line wears a dot, and the comment is listed and can be removed before sending.
  expect(view.container.querySelectorAll(".ed-dot")).toHaveLength(1);
  expect(screen.getByRole("list", { name: "File comments" })).toHaveTextContent("Why 25?");
  await userEvent.click(screen.getByRole("button", { name: "Remove comment" }));
  expect(useComposerChips.getState().chips["t"]).toEqual([]);
});

it("takes a range with Shift and refuses an empty comment", async () => {
  serve();
  const view = open();
  await editor();
  pointAt(view.container, 4);
  await userEvent.click(screen.getByRole("button", { name: "Comment on line 4" }));
  pointAt(view.container, 2);
  fireEvent.click(screen.getByRole("button", { name: "Comment on line 2" }), { shiftKey: true });
  expect(screen.getByText((_, element) => element?.tagName === "LABEL" && element.textContent?.startsWith("Comment on auth/redirect.ts:2–4") === true)).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Add comment" })).toBeDisabled();
  await userEvent.type(screen.getByRole("textbox", { name: "File comment" }), "range");
  await userEvent.click(screen.getByRole("button", { name: "Add comment" }));
  expect(useComposerChips.getState().chips["t"]?.[0]).toMatchObject({ line: 2, endLine: 4, comment: "range" });
  await userEvent.click(screen.getByRole("button", { name: "Remove comment" }));
});

it("reaches the + from the keyboard: it stays while focus is anywhere in the editor, and Enter opens the box", async () => {
  serve();
  open();
  const box = await editor();
  act(() => box.focus());
  expect(screen.getByRole("button", { name: "Comment on line 1" })).toBeInTheDocument();
  await userEvent.tab({ shift: true });
  const plus = screen.getByRole("button", { name: "Comment on line 1" });
  expect(plus).toHaveFocus();
  await userEvent.keyboard("{Enter}");
  expect(screen.getByRole("textbox", { name: "File comment" })).toBeInTheDocument();
});

it("does not comment on a file with unsaved edits: the + is off with a hint, no dots, and no chip can name a line of other text", async () => {
  serve();
  const view = open();
  const box = await editor();
  pointAt(view.container, 2);
  await userEvent.click(screen.getByRole("button", { name: "Comment on line 2" }));
  await userEvent.type(screen.getByRole("textbox", { name: "File comment" }), "x");
  await userEvent.click(screen.getByRole("button", { name: "Add comment" }));
  expect(view.container.querySelectorAll(".ed-dot")).toHaveLength(1);
  // An edit that shifts every line below it.
  await userEvent.type(box, "\n");
  pointAt(view.container, 2);
  // The line now wears a dot too; the + is found by its own class.
  const plusButton = () => {
    const button = view.container.querySelector<HTMLButtonElement>(".ed-plus");
    if (!button) throw new Error("No + button");
    return button;
  };
  expect(plusButton()).toBeDisabled();
  expect(plusButton()).toHaveAttribute("title", "Save to comment");
  expect(view.container.querySelectorAll(".ed-dot")).toHaveLength(0);
  expect(screen.queryByRole("textbox", { name: "File comment" })).toBeNull();
  expect(useComposerChips.getState().chips["t"]).toHaveLength(1);
  // Saved, it comments again.
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.getByText("Saved")).toBeInTheDocument());
  pointAt(view.container, 2);
  expect(plusButton()).toBeEnabled();
});

it("asks before writing a file that mixes line endings, and then writes them all as its commonest (editor-default status)", async () => {
  const served = serve({ content: "a\r\nb\r\nc\n" });
  open();
  const box = await editor();
  expect(screen.getByText("TypeScript · UTF-8 · CRLF (mixed) · 2 spaces")).toBeInTheDocument();
  await userEvent.type(box, "x");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("This file mixes line endings. Saving writes them all as CRLF.");
  expect(served.puts).toHaveLength(0);
  await userEvent.click(screen.getByRole("button", { name: "Save anyway" }));
  await waitFor(() => expect(served.puts).toHaveLength(1));
  expect(served.puts[0]?.content).toBe("a\r\nb\r\nc\r\nx");
  expect(screen.getByText("TypeScript · UTF-8 · CRLF · 2 spaces")).toBeInTheDocument();
});

it("keeps a CR-only file CR-only, with no question", async () => {
  const served = serve({ content: "a\rb\r" });
  open();
  const box = await editor();
  expect(screen.getByText("TypeScript · UTF-8 · CR · 2 spaces")).toBeInTheDocument();
  await userEvent.type(box, "x");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(served.puts).toHaveLength(1));
  expect(served.puts[0]?.content).toBe("a\rb\rx");
});

it("refuses to save into a worktree found locked after the edit began, from the header and from a close question", async () => {
  const served = serve();
  open();
  await userEvent.type(await editor(), "x");
  act(() => useEditorSessions.getState().lock("t", "tab", true));
  expect(await saveSession(KEY)).toBe(false);
  expect(served.puts).toHaveLength(0);
  expect(useEditorSessions.getState().sessions[KEY]?.trouble).toEqual({ kind: "error", reason: "The worktree is locked." });
  // The header offers no Save for it.
  expect(screen.queryByRole("button", { name: "Save" })).toBeNull();
  expect(screen.getByText("Read-only", { selector: ".ed-pill" })).toBeInTheDocument();
});

const TAB = fileTabId({ kind: "thread", path: "auth/redirect.ts" });
function Menu() {
  const items = useFileTabMenu("t", TAB, () => undefined);
  return <>{items?.map((item) => <button key={item.label} onClick={item.onSelect}>{item.label}</button>)}</>;
}

it("keeps Copy contents and Add file to message in the tab menu for a file open in the editor", async () => {
  serve();
  const writeText = vi.fn(async (_text: string) => undefined);
  Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
  render(<><Viewer threadId="t" tabId={TAB} path="auth/redirect.ts" line={null} /><Menu /></>);
  const box = await editor();
  await userEvent.type(box, "!");
  await userEvent.click(screen.getByRole("button", { name: "Copy contents" }));
  // What is on disk, not the edit in progress.
  expect(writeText).toHaveBeenCalledWith(TEXT);
  await waitFor(() => expect(useUi.getState().toasts.at(-1)?.text).toBe("Contents copied"));
  await userEvent.click(screen.getByRole("button", { name: "Add file to message" }));
  expect(useComposerChips.getState().chips["t"]).toEqual([expect.objectContaining({ kind: "file", path: "auth/redirect.ts", line: null, language: "typescript" })]);
  Object.defineProperty(navigator, "clipboard", { value: undefined, configurable: true });
});

it("offers the tab menu's file actions in the design's order and no Reveal in the left bar", async () => {
  serve();
  render(<><Viewer threadId="t" tabId={TAB} path="auth/redirect.ts" line={null} /><Menu /></>);
  await editor();
  const labels = screen.getAllByRole("button").map((button) => button.textContent);
  const menu = labels.slice(labels.indexOf("Copy path"));
  expect(menu.slice(0, 4)).toEqual(["Copy path", "Copy relative path", "Copy contents", "Add file to message"]);
  expect(menu.at(-1)).toBe("Close tab");
  expect(menu.some((label) => /reveal/i.test(label ?? ""))).toBe(false);
});

it("copies the thread's own file path and adds it with no repository, as before", async () => {
  serve();
  const written: string[] = [];
  Object.defineProperty(navigator, "clipboard", { value: { writeText: async (text: string) => { written.push(text); } }, configurable: true });
  render(<><Viewer threadId="t" tabId={TAB} path="auth/redirect.ts" line={null} /><Menu /></>);
  await editor();
  await userEvent.click(screen.getByRole("button", { name: "Copy path" }));
  expect(written).toContain("/repo/auth/redirect.ts");
  await userEvent.click(screen.getByRole("button", { name: "Copy relative path" }));
  expect(written).toContain("auth/redirect.ts");
  await userEvent.click(screen.getByRole("button", { name: "Add file to message" }));
  const chip = useComposerChips.getState().chips["t"]![0]!;
  expect(chip).toMatchObject({ kind: "file", path: "auth/redirect.ts", line: null, language: "typescript" });
  expect(chip).not.toHaveProperty("repoId");
  expect(chip).not.toHaveProperty("repoName");
  Object.defineProperty(navigator, "clipboard", { value: undefined, configurable: true });
});

it("never shows or saves one thread's unsaved text in another thread's file", async () => {
  const puts: string[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string, init?: RequestInit) => {
      const url = String(input);
      if (url.includes("/api/editors")) return new Response("[]");
      if (init?.method === "PUT") {
        puts.push(url);
        return new Response(JSON.stringify({ path: "auth/redirect.ts", revision: "w", content: "", size: 0, binary: false, truncated: false }));
      }
      const thread = /threads\/([^/]+)\//.exec(url)?.[1] ?? "?";
      return new Response(JSON.stringify({ path: "auth/redirect.ts", revision: `r-${thread}`, content: `file of ${thread}\n`, size: 10, binary: false, truncated: false }));
    }),
  );
  useWorkspace.setState({ threads: { A: { id: "A", cwd: "/a" } as never, B: { id: "B", cwd: "/b" } as never } });
  // The same tab id names the same path in both threads.
  const first = render(<Viewer threadId="A" tabId="tab" path="auth/redirect.ts" line={null} />);
  await userEvent.type(await editor(), "x");
  first.unmount();
  const keyA = fileKey("A", "/a", "auth/redirect.ts");
  expect(useEditorSessions.getState().sessions[keyA]?.text).toBe("file of A\nx");

  render(
    <>
      <EditorTitleExtras threadId="B" tabId="tab" onSave={() => undefined} />
      <Viewer threadId="B" tabId="tab" path="auth/redirect.ts" line={null} />
    </>,
  );
  expect(await editor()).toHaveValue("file of B\n");
  // B's header sees no unsaved text, and A's session is untouched and still A's.
  expect(screen.getByRole("button", { name: "Save" })).toBeDisabled();
  expect(screen.queryByText("Unsaved", { selector: ".ed-unsaved" })).toBeNull();
  expect(useEditorSessions.getState().sessions[keyA]?.text).toBe("file of A\nx");
  // Saving A's session writes into A, whatever thread is showing.
  await saveSession(keyA);
  expect(puts).toEqual([expect.stringContaining("/threads/A/")]);
});

it("keeps a CRLF file's line ending: no false unsaved mark, and the save writes CRLF (editor-default status)", async () => {
  const served = serve({ content: "one\r\ntwo\r\n" });
  open();
  const box = await editor();
  expect(screen.getByText("TypeScript · UTF-8 · CRLF · 2 spaces")).toBeInTheDocument();
  expect(screen.getByText("Saved")).toBeInTheDocument();
  await userEvent.type(box, "x");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(served.puts).toHaveLength(1));
  expect(served.puts[0]?.content).toBe("one\r\ntwo\r\nx");
});

it("x-files-readonly: writes nothing for a locked worktree: the file reads, says Read-only and has no Save", async () => {
  serve();
  render(
    <>
      <EditorTitleExtras threadId="t" tabId="tab" onSave={() => undefined} />
      <Viewer threadId="t" tabId="tab" path="auth/redirect.ts" line={null} locked />
    </>,
  );
  const box = await screen.findByRole("textbox", { name: "Read auth/redirect.ts" });
  expect(box).toHaveAttribute("readonly");
  expect(screen.getByText("This worktree is locked. Files open read-only.")).toBeInTheDocument();
  expect(await screen.findByText("Read-only", { selector: ".ed-pill" })).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Save" })).toBeNull();
  expect(useEditorSessions.getState().sessions).toEqual({});
});

it("has no Save with no thread open", () => {
  render(<EditorTitleExtras threadId={null} tabId="tab" onSave={() => undefined} />);
  expect(screen.queryByRole("button", { name: "Save" })).toBeNull();
});

it("asks the browser before the page is left with unsaved text, and not otherwise", async () => {
  serve();
  open();
  const box = await editor();
  const leave = () => {
    const event = new Event("beforeunload", { cancelable: true });
    window.dispatchEvent(event);
    return event.defaultPrevented;
  };
  expect(leave()).toBe(false);
  await userEvent.type(box, "x");
  expect(leave()).toBe(true);
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(leave()).toBe(false));
});

const comment = (over: object = {}) => ({ id: "c1", kind: "review" as const, path: "auth/redirect.ts", line: 3, endLine: 3,
  comment: "why 25", excerpt: "export const LIMIT = 25", sourceRevision: "r1", sourceCwd: "/repo", ...over });

it("moves a file comment with its line when the file is saved with an insert above it", async () => {
  serve();
  open();
  await editor();
  useComposerChips.getState().add("t", comment());
  useEditorSessions.getState().patch(KEY, { text: `// header\n${TEXT}` });
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.getByText("Saved")).toBeInTheDocument());
  expect(useComposerChips.getState().chips["t"]?.[0]).toMatchObject({ line: 4, endLine: 4, sourceRevision: "r2", comment: "why 25" });
});

it("marks a file comment out of date when its text is edited, and never re-points it", async () => {
  serve();
  open();
  await editor();
  useComposerChips.getState().add("t", comment());
  useEditorSessions.getState().patch(KEY, { text: TEXT.replace("LIMIT = 25", "LIMIT = 30") });
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(screen.getByText("Saved")).toBeInTheDocument());
  expect(useComposerChips.getState().chips["t"]?.[0]).toMatchObject({ stale: true, line: 3, sourceRevision: "r2", excerpt: "export const LIMIT = 25" });
});

const dotAt = (container: HTMLElement, line: number): HTMLButtonElement => {
  const dot = container.querySelector<HTMLButtonElement>(`.ed-dot[data-line="${line}"]`);
  if (!dot) throw new Error(`No comment dot on line ${line}`);
  return dot;
};

it("opens a comment peek card from the line's dot, with the author, text and one Remove (D19)", async () => {
  serve();
  const view = open();
  const box = await editor();
  act(() => useComposerChips.getState().add("t", comment()));
  const dot = dotAt(view.container, 3);
  expect(dot).toHaveAttribute("aria-expanded", "false");
  await userEvent.click(dot);
  const card = screen.getByRole("dialog", { name: "Comment on line 3" });
  expect(card).toHaveFocus();
  expect(card).not.toHaveAttribute("aria-modal");
  expect(dot).toHaveAttribute("aria-expanded", "true");
  expect(within(card).getByText("You")).toBeInTheDocument();
  expect(within(card).getByText("why 25")).toBeInTheDocument();
  expect(within(card).getAllByRole("button")).toHaveLength(1);
  // The list under the editor still shows the same comment while the card is open.
  expect(screen.getByRole("list", { name: "File comments" })).toHaveTextContent("why 25");
  await userEvent.click(within(card).getByRole("button", { name: "Remove comment" }));
  expect(useComposerChips.getState().chips["t"]).toEqual([]);
  expect(screen.queryByRole("dialog", { name: "Comment on line 3" })).toBeNull();
  expect(box).toHaveFocus();
});

it("opens the peek card from its dot with Enter and with Space, and Esc returns to the dot", async () => {
  serve();
  const view = open();
  await editor();
  act(() => useComposerChips.getState().add("t", comment()));
  const dot = dotAt(view.container, 3);
  act(() => dot.focus());
  await userEvent.keyboard("{Enter}");
  expect(screen.getByRole("dialog", { name: "Comment on line 3" })).toHaveFocus();
  await userEvent.keyboard("{Escape}");
  expect(screen.queryByRole("dialog", { name: "Comment on line 3" })).toBeNull();
  expect(dot).toHaveFocus();
  await userEvent.keyboard(" ");
  expect(screen.getByRole("dialog", { name: "Comment on line 3" })).toBeInTheDocument();
});

it("keeps one peek card open at a time, and a line with several comments stacks them", async () => {
  serve();
  const view = open();
  await editor();
  act(() => {
    useComposerChips.getState().add("t", comment({ id: "c1" }));
    useComposerChips.getState().add("t", comment({ id: "c2", comment: "and why 30?" }));
    useComposerChips.getState().add("t", comment({ id: "c3", line: 4, endLine: 4, comment: "next" }));
  });
  const first = dotAt(view.container, 3);
  const second = dotAt(view.container, 4);
  await userEvent.click(first);
  const stacked = screen.getByRole("dialog", { name: "Comment on line 3" });
  expect(within(stacked).getAllByText("You")).toHaveLength(2);
  expect(within(stacked).getByText("why 25")).toBeInTheDocument();
  expect(within(stacked).getByText("and why 30?")).toBeInTheDocument();
  await userEvent.click(second);
  expect(screen.getAllByRole("dialog")).toHaveLength(1);
  expect(screen.getByRole("dialog", { name: "Comment on line 4" })).toBeInTheDocument();
  expect(first).toHaveAttribute("aria-expanded", "false");
  expect(second).toHaveAttribute("aria-expanded", "true");
});

it("does not trap Tab in the peek card, and closes on an outside click", async () => {
  serve();
  const view = open();
  await editor();
  act(() => useComposerChips.getState().add("t", comment()));
  const dot = dotAt(view.container, 3);
  await userEvent.click(dot);
  const card = screen.getByRole("dialog", { name: "Comment on line 3" });
  const remove = within(card).getByRole("button", { name: "Remove comment" });
  expect(card).toHaveFocus();
  await userEvent.tab();
  expect(remove).toHaveFocus();
  await userEvent.tab();
  expect(document.activeElement).not.toBe(remove);
  expect(card.contains(document.activeElement)).toBe(false);
  remove.focus();
  await userEvent.tab({ shift: true });
  expect(document.activeElement).not.toBe(remove);
  expect(card.contains(document.activeElement)).toBe(false);
  fireEvent.click(document.body);
  expect(screen.queryByRole("dialog", { name: "Comment on line 3" })).toBeNull();
  expect(dot).toHaveAttribute("aria-expanded", "false");
});

it("editor-comment-out-of-date: shows a stale comment on its original line with Out of date and Was, and only Remove as its act", async () => {
  serve();
  const view = open();
  await editor();
  act(() => useComposerChips.getState().add("t", comment()));
  useEditorSessions.getState().patch(KEY, { text: TEXT.replace("LIMIT = 25", "LIMIT = 30") });
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(useComposerChips.getState().chips["t"]?.[0]).toMatchObject({ stale: true }));
  const chip = useComposerChips.getState().chips["t"]?.[0];
  const dot = dotAt(view.container, 3);
  expect(chip).toMatchObject({ line: 3, excerpt: "export const LIMIT = 25" });
  await userEvent.click(dot);
  const card = screen.getByRole("dialog", { name: "Comment on line 3" });
  expect(within(card).getByText("Out of date: the file was edited")).toBeInTheDocument();
  expect(within(card).getByText("Was: export const LIMIT = 25")).toBeInTheDocument();
  expect(within(card).getByText("Was: export const LIMIT = 25")).toHaveClass("ed-peek-was");
  expect(within(card).getAllByRole("button")).toHaveLength(1);
  expect(within(card).getByRole("button", { name: "Remove comment" })).toBeInTheDocument();
  expect(within(card).queryByText("Resolve")).toBeNull();
  await userEvent.click(within(card).getByRole("button", { name: "Remove comment" }));
  expect(useComposerChips.getState().chips["t"]).toEqual([]);
  expect(screen.queryByRole("dialog", { name: "Comment on line 3" })).toBeNull();
});

it("editor-narrow: in a narrow panel Save becomes a check icon, crumb drops folders and truncates the name, and the status bar drops metadata to keep cursor and saved state", async () => {
  serve();
  const { container } = render(
    <div style={{ width: "320px" }}>
      <div className="ctx-title">
        <b>redirect.ts</b>
        <EditorTitleExtras threadId="t" tabId="tab" onSave={() => void saveSession(KEY)} />
      </div>
      <Viewer threadId="t" tabId="tab" path="auth/redirect.ts" line={null} />
    </div>,
  );
  const box = await editor();
  expect(container.querySelector(".files-viewer")).toHaveAttribute("data-editor", "true");

  const save = screen.getByRole("button", { name: "Save" });
  expect(save.querySelector(".ed-save-text")).toHaveTextContent("Save");
  expect(save.querySelector(".ed-save-check")).not.toBeNull();

  const crumb = container.querySelector<HTMLElement>(".ed-crumb")!;
  expect(crumb.querySelector(".ed-part")).toHaveTextContent("auth");
  expect(crumb.querySelector("b")).toHaveTextContent("redirect.ts");
  expect(crumb.querySelector("b")).toHaveAttribute("title", "auth/redirect.ts");
  expect(within(crumb).getByRole("button", { name: /^Find/ })).toBeInTheDocument();
  expect(within(crumb).getByRole("button", { name: /^Go to line/ })).toBeInTheDocument();

  const status = container.querySelector<HTMLElement>(".ed-status")!;
  expect(within(status).getByText("Ln 1, Col 1")).toBeInTheDocument();
  expect(status.querySelector(".ed-meta")).toHaveTextContent("TypeScript · UTF-8 · LF · 2 spaces");
  expect(status.querySelector(".ed-end")).toHaveTextContent("Saved");
  await userEvent.type(box, "!");
  expect(status.querySelector(".ed-end")).toHaveTextContent("Unsaved");

  // jsdom cannot evaluate @container queries or layout ellipsis; verify the shipped CSS rules directly.
  // Note: code lines in .ed-hl / .ed-ta scroll horizontally rather than truncating with text-overflow: ellipsis;
  // .ed-crumb b truncates the file name with ellipsis.
  const css = readFileSync(join(process.cwd(), "src/styles/editor.css"), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
  expect(css).toMatch(/\.files-viewer\[data-editor\],\s*\.explorer-file \{\s*container:\s*ed \/ inline-size;\s*\}/);
  expect(css).toMatch(/\.ctx-title \{\s*container:\s*ctx-title \/ inline-size;\s*\}/);
  expect(css).toMatch(/\.ed-crumb b \{[^}]*overflow:\s*hidden;[^}]*text-overflow:\s*ellipsis;\s*white-space:\s*nowrap;/);

  const edNarrow = /@container ed \(max-width: 380px\) \{([\s\S]*?)\n\}/.exec(css)?.[1] ?? "";
  expect(edNarrow).toMatch(/\.ed-part \{\s*display:\s*none;\s*\}/);
  expect(edNarrow).toMatch(/\.ed-crumb > svg:first-child \{\s*display:\s*none;\s*\}/);
  expect(edNarrow).toMatch(/\.ed-meta \{\s*display:\s*none;\s*\}/);

  const titleNarrow = /@container ctx-title \(max-width: 380px\) \{([\s\S]*?)\n\}/.exec(css)?.[1] ?? "";
  expect(titleNarrow).toMatch(/\.ed-save-text \{\s*display:\s*none;\s*\}/);
  expect(titleNarrow).toMatch(/\.ed-save-check \{\s*display:\s*block;\s*\}/);
});
