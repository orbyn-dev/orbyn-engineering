import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Profiler } from "react";
import { afterEach, expect, it, vi } from "vitest";
import { FileBody, Viewer } from "./FileViewer";
import { useUi } from "../../../product/state/ui";
import { buildZipArchive } from "../../../product/filePreview/zipArchive.test-support";
import { buildDocx, buildXlsx, docxParagraph, stubWorker, worksheet } from "../../../product/filePreview/office.test-support";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { FileComments } from "./FileComments";
import { useWorkspace } from "../../../product/state/workspace";
import { formatBytes } from "../../../lib/format";
import { isLocked, useEditorSessions } from "../editor/editorSessions";

/** The toast the last action raised. */
const lastToast = () => useUi.getState().toasts.at(-1)?.text;

function setClipboard(writeText: (text: string) => Promise<void>) {
  Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
}

afterEach(() => {
  useComposerChips.setState({ chips: {} });
  vi.restoreAllMocks();
  Object.defineProperty(navigator, "clipboard", { value: undefined, configurable: true });
});

it("shows only the new checkout's text after a thread moves, and waits for its delayed read", async () => {
  useWorkspace.setState({ threads: { t: { id: "t", cwd: "/old" } as never } });
  let finish!: (value: Response) => void;
  const second = new Promise<Response>((done) => { finish = done; });
  let reads = 0;
  vi.stubGlobal("fetch", vi.fn(async () => {
    reads += 1;
    return reads === 1 ? new Response(JSON.stringify({ path: "a.txt", revision: "old", content: "OLD_CHECKOUT", size: 12, binary: false, truncated: false })) : second;
  }));
  render(<Viewer threadId="t" tabId="tab-a" path="a.txt" line={null} onBack={() => undefined} />);
  expect(await screen.findByRole("textbox", { name: "Edit a.txt" })).toHaveValue("OLD_CHECKOUT");
  act(() => useWorkspace.setState({ threads: { t: { id: "t", cwd: "/new" } as never } }));
  await waitFor(() => expect(reads).toBe(2));
  expect(screen.queryByRole("textbox", { name: "Edit a.txt" })).not.toBeInTheDocument();
  await act(async () => finish(new Response(JSON.stringify({ path: "a.txt", revision: "new", content: "NEW_CHECKOUT", size: 12, binary: false, truncated: false }))));
  expect(await screen.findByRole("textbox", { name: "Edit a.txt" })).toHaveValue("NEW_CHECKOUT");
});

it("says a file is missing from the checkout a moved thread now reads", async () => {
  useWorkspace.setState({ threads: { t: { id: "t", cwd: "/old" } as never } });
  let reads = 0;
  vi.stubGlobal("fetch", vi.fn(async () => {
    reads += 1;
    return reads === 1
      ? new Response(JSON.stringify({ path: "notes.txt", revision: "old", content: "OLD_CHECKOUT", size: 12, binary: false, truncated: false }))
      : new Response(JSON.stringify({ code: "not_found", message: "file not found" }), { status: 404 });
  }));
  render(<Viewer threadId="t" tabId="tab-a" path="notes.txt" line={null} onBack={() => undefined} />);
  await screen.findByRole("textbox", { name: "Edit notes.txt" });
  act(() => useWorkspace.setState({ threads: { t: { id: "t", cwd: "/new" } as never } }));
  expect(await screen.findByText("This file isn't in this checkout.")).toBeInTheDocument();
  expect(screen.queryByDisplayValue("OLD_CHECKOUT")).not.toBeInTheDocument();
});

it("captures a reversed source range as one comment and removes the paired chip", async () => {
  render(<FileComments threadId="t" cwd="/repo" path="src/a.ts" revision="r1" text={"one\n<script>\nthree"} revealedLine={null} />);
  await userEvent.click(screen.getByRole("button", { name: "Comment on line 3" }));
  fireEvent.click(screen.getByRole("button", { name: "Comment on line 1" }), { shiftKey: true });
  await userEvent.type(screen.getByRole("textbox", { name: "File comment" }), "check this");
  await userEvent.click(screen.getByRole("button", { name: "Add comment" }));
  expect(useComposerChips.getState().chips.t).toEqual([expect.objectContaining({
    kind: "review", path: "src/a.ts", line: 1, endLine: 3, comment: "check this",
    excerpt: "one\n<script>\nthree", sourceRevision: "r1", sourceCwd: "/repo",
  })]);
  expect(screen.getByRole("list", { name: "File comments" })).toHaveTextContent("check this");
  await userEvent.click(screen.getByRole("button", { name: "Remove comment" }));
  expect(useComposerChips.getState().chips.t).toEqual([]);
});

it("scrolls to the revealed line once, not on each selection or keystroke", async () => {
  const scroll = vi.fn();
  Object.defineProperty(HTMLElement.prototype, "scrollIntoView", { value: scroll, configurable: true, writable: true });
  render(<FileComments threadId="t" cwd="/repo" path="a.ts" revision="r1" text={"one\ntwo\nthree"} revealedLine={2} />);
  expect(scroll).toHaveBeenCalledTimes(1);
  await userEvent.click(screen.getByRole("button", { name: "Comment on line 3" }));
  await userEvent.type(screen.getByRole("textbox", { name: "File comment" }), "abc");
  expect(scroll).toHaveBeenCalledTimes(1);
});

it("cancel leaves no chip and another revision never inherits stale annotation positions", async () => {
  const view = render(<FileComments threadId="t" cwd="/repo" path="a.ts" revision="r1" text="one" revealedLine={null} />);
  await userEvent.click(screen.getByRole("button", { name: "Comment on line 1" }));
  await userEvent.type(screen.getByRole("textbox", { name: "File comment" }), "draft");
  await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
  expect(useComposerChips.getState().chips.t).toBeUndefined();
  act(() => useComposerChips.getState().add("t", { id: "c", kind: "review", path: "a.ts", line: 1, comment: "old", excerpt: "one", sourceRevision: "r1", sourceCwd: "/repo" }));
  view.rerender(<FileComments key="r2" threadId="t" cwd="/repo" path="a.ts" revision="r2" text="new" revealedLine={null} />);
  expect(screen.queryByRole("list", { name: "File comments" })).not.toBeInTheDocument();
  expect(useComposerChips.getState().chips.t?.[0]).toMatchObject({ comment: "old", excerpt: "one" });
});

const staleChip = (over: object = {}) => ({ id: "s", kind: "review" as const, path: "a.ts", line: 2, endLine: 2, comment: "Also allow <b>relative</b> paths", excerpt: "return inside(next) ? next : \"/\"\nsecond", sourceRevision: "r2", sourceCwd: "/repo", stale: true, ...over });

it("editor-comment-out-of-date: draws an out-of-date comment as the frame does: its text, the reason, the line it was written on, and Remove comment as the one act", async () => {
  act(() => useComposerChips.getState().add("t", staleChip()));
  render(<FileComments threadId="t" cwd="/repo" path="a.ts" revision="r2" text={"one\ntwo\nthree"} revealedLine={null} />);
  const card = screen.getByRole("listitem");
  expect(within(card).getByText("Out of date: the file was edited")).toBeVisible();
  expect(within(card).getByText("Also allow <b>relative</b> paths")).toBeVisible();
  expect(card.querySelector("b")).toBeNull();
  // The text it pointed at, as first captured (its first line), and never re-pointed.
  expect(within(card).getByText("Was: return inside(next) ? next : \"/\"")).toBeVisible();
  expect(within(card).getAllByRole("button").map((button) => button.textContent)).toEqual(["Remove comment"]);
  await userEvent.click(within(card).getByRole("button", { name: "Remove comment" }));
  expect(useComposerChips.getState().chips.t ?? []).toEqual([]);
});

it("draws a current comment with no out-of-date lines", () => {
  act(() => useComposerChips.getState().add("t", staleChip({ stale: undefined })));
  render(<FileComments threadId="t" cwd="/repo" path="a.ts" revision="r2" text={"one\ntwo\nthree"} revealedLine={null} />);
  expect(screen.queryByText(/Out of date/)).toBeNull();
  expect(screen.queryByText(/^Was:/)).toBeNull();
});

interface ServedFile {
  content: string;
  binary: boolean;
  truncated: boolean;
  size: number;
  max_bytes?: number;
  read_only?: boolean;
}

/**
 * Answers the content route with a file record and the raw route with bytes,
 * which is the pair the viewer reads.
 */
function serve(file: ServedFile, raw?: Uint8Array<ArrayBuffer>) {
  const fetch = vi.fn(async (input: string) => {
    if (String(input).includes("/files/raw") && raw) return new Response(raw.slice().buffer);
    if (String(input).includes("/api/editors")) return new Response("[]");
    return new Response(
      JSON.stringify({ path: "bundle.zip", revision: "r", ...file }),
      { status: 200 },
    );
  });
  vi.stubGlobal("fetch", fetch);
  return fetch;
}

it("opens a zip as a folder list with the archive's own size in the bar", async () => {
  const archive = buildZipArchive([
    { name: "notes.txt", data: Buffer.from("hello\n") },
    { name: "src/main.ts", data: Buffer.from("export const main = 1;\n") },
  ]);
  serve({ content: "", binary: true, truncated: false, size: archive.byteLength }, archive);
  render(<Viewer threadId="t" tabId="tab" path="bundle.zip" line={null} onBack={() => undefined} />);

  expect(await screen.findByRole("button", { name: /notes\.txt/ })).toBeInTheDocument();
  expect(screen.getByRole("button", { name: /src/ })).toBeInTheDocument();
  // The bar carries the archive's size where a text file would have none.
  expect(screen.getByText(formatBytes(archive.byteLength))).toBeInTheDocument();
  // A zip never reaches the hex view it used to land in.
  expect(screen.queryByLabelText("Bytes")).toBeNull();
  expect(screen.getByLabelText("Save file")).toHaveAttribute("href", expect.stringContaining("/files/raw?"));
});

it("copies the text the viewer shows", async () => {
  const user = userEvent.setup();
  const writeText = vi.fn(async (_text: string) => undefined);
  setClipboard(writeText);
  serve({ content: "alpha\nbeta\n", binary: false, truncated: false, size: 11 });
  render(<Viewer threadId="t" tabId="tab" path="notes.md" line={null} onBack={() => undefined} />);

  const copy = await screen.findByRole("button", { name: "Copy contents" });
  expect(copy).toBeEnabled();
  await user.click(copy);
  expect(writeText).toHaveBeenCalledWith("alpha\nbeta\n");
  await waitFor(() => expect(lastToast()).toBe("Contents copied"));

  // The controls this row already had are still here beside it.
  expect(screen.getByLabelText("Save file")).toBeInTheDocument();
  expect(screen.getByRole("radio", { name: "Source" })).toBeInTheDocument();
  expect(screen.getByRole("radio", { name: "Edit" })).toBeInTheDocument();
});

it("raises a Download started toast when Save file is pressed, and keeps the link that downloads", async () => {
  const user = userEvent.setup();
  serve({ content: "alpha\n", binary: false, truncated: false, size: 6 });
  render(<Viewer threadId="t" tabId="tab" path="notes.md" line={null} onBack={() => undefined} />);

  const save = await screen.findByRole("link", { name: "Save file" });
  expect(save).toHaveAttribute("download");
  expect(lastToast()).not.toBe("Download started");
  // A click on a download link navigates nowhere in the test browser; the toast is the part under test.
  save.addEventListener("click", (event) => event.preventDefault());
  await user.click(save);
  await waitFor(() => expect(lastToast()).toBe("Download started"));
});

it("reports a clipboard failure", async () => {
  const user = userEvent.setup();
  setClipboard(vi.fn(async () => Promise.reject(new Error("Clipboard is blocked."))));
  serve({ content: "alpha\n", binary: false, truncated: false, size: 6 });
  render(<Viewer threadId="t" tabId="tab" path="notes.md" line={null} onBack={() => undefined} />);

  await user.click(await screen.findByRole("button", { name: "Copy contents" }));
  await waitFor(() => expect(lastToast()).toBe("Couldn't copy. Clipboard is blocked."));
});

it("editor-binary: says a binary file has no text to show, with its size, and leaves the editor tools off", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("MacIntel");
  serve({ content: "", binary: true, truncated: false, size: 64 }, new Uint8Array([0x00, 0x01, 0x02]));
  render(<Viewer threadId="t" tabId="tab" path="assets/image.bin" line={null} onBack={() => undefined} />);
  expect(await screen.findByText("Can’t show this file")).toBeInTheDocument();
  expect(screen.getByText(/image\.bin is a binary file \(64 B\)/)).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Open in External Editor" })).toBeInTheDocument();
  expect(screen.getByRole("link", { name: "Save file" })).toHaveAttribute("href", expect.stringContaining("/files/raw?"));
  expect(screen.getByRole("button", { name: "Find ⌘F" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Go to line ⌘G" })).toBeDisabled();
  await waitFor(() => expect(isLocked(useEditorSessions.getState().locked, "t", "tab")).toBe(true));
});

it("labels the disabled editor tools of a binary file for a Windows client", async () => {
  vi.spyOn(navigator, "platform", "get").mockReturnValue("Win32");
  serve({ content: "", binary: true, truncated: false, size: 64 }, new Uint8Array([0x00, 0x01, 0x02]));
  render(<Viewer threadId="t" tabId="tab" path="assets/image.bin" line={null} onBack={() => undefined} />);
  expect(await screen.findByText("Can’t show this file")).toBeInTheDocument();
  expect(screen.getByRole("button", { name: "Find Ctrl+F" })).toBeDisabled();
  expect(screen.getByRole("button", { name: "Go to line Ctrl+G" })).toBeDisabled();
});

it("leaves Copy contents disabled for a media file", async () => {
  serve({ content: "", binary: true, truncated: false, size: 64 });
  render(<Viewer threadId="t" tabId="tab" path="logo.png" line={null} onBack={() => undefined} />);
  expect(await screen.findByRole("button", { name: "Copy contents" })).toBeDisabled();
  expect(screen.getByRole("img")).toBeInTheDocument();
});

it("keeps the bar, with Copy contents disabled, while a preview file is still being read", async () => {
  vi.stubGlobal("fetch", vi.fn(() => new Promise<Response>(() => undefined)));
  render(<Viewer threadId="t" tabId="tab" path="huge.md" line={null} onBack={() => undefined} />);
  expect(await screen.findByRole("button", { name: "Copy contents" })).toBeDisabled();
});

it("editor-large: a paused file has nothing to copy, so the bar is gone once the read answers", async () => {
  serve({ content: "", binary: false, truncated: true, size: 12 * 1024 * 1024, max_bytes: 4 * 1024 * 1024, read_only: false });
  render(<Viewer threadId="t" tabId="tab" path="huge.md" line={null} onBack={() => undefined} />);
  expect(await screen.findByText(/Not opened · 12 MiB\./)).toBeInTheDocument();
  expect(screen.queryByRole("button", { name: "Copy contents" })).not.toBeInTheDocument();
});

it("opens a Word document in the document viewer rather than the hex view", async () => {
  stubWorker();
  const document = buildDocx(
    `<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Plan</w:t></w:r></w:p>${docxParagraph("Hello from Word")}`,
  );
  serve({ content: "", binary: true, truncated: false, size: document.byteLength }, document);
  render(<Viewer threadId="t" tabId="tab" path="plan.docx" line={null} onBack={() => undefined} />);

  expect(await screen.findByRole("heading", { name: "Plan" })).toBeInTheDocument();
  expect(screen.getByText("Hello from Word")).toBeInTheDocument();
  expect(screen.queryByLabelText("Bytes")).toBeNull();
  // The bar carries the document's size where a text file would have none.
  expect(screen.getByText(formatBytes(document.byteLength))).toBeInTheDocument();
});

it("opens a spreadsheet in the document viewer rather than the hex view", async () => {
  stubWorker();
  const book = buildXlsx([
    { name: "Sheet", xml: worksheet(`<row r="1"><c r="A1" t="inlineStr"><is><t>Cell</t></is></c></row>`) },
  ]);
  serve({ content: "", binary: true, truncated: false, size: book.byteLength }, book);
  render(<Viewer threadId="t" tabId="tab" path="book.xlsx" line={null} onBack={() => undefined} />);

  expect(await screen.findByRole("tab", { name: "Sheet" })).toBeInTheDocument();
  expect(await screen.findByRole("cell", { name: "Cell" })).toBeInTheDocument();
  expect(screen.queryByLabelText("Bytes")).toBeNull();
});

it("derives clean FileBody updates in a single render and preserves dirty drafts and post-save revisions", async () => {
  const user = userEvent.setup();
  const puts: Array<{ path: string; content: string; base_revision: string | null }> = [];
  let nextRevision = "r2";
  vi.stubGlobal("fetch", vi.fn(async (_input: string, init?: RequestInit) => {
    const body = JSON.parse(String(init?.body ?? "{}"));
    puts.push(body);
    return new Response(JSON.stringify({ path: body.path, revision: nextRevision, content: body.content, size: body.content.length, binary: false, truncated: false }));
  }));

  const makeFile = (content: string, revision: string) => ({
    path: "notes.md", content, revision, size: content.length, max_bytes: 1024, binary: false, truncated: false, read_only: false,
  });
  const onRender = vi.fn();
  const onSaved = vi.fn();
  const view = render(
    <Profiler id="file-body" onRender={onRender}>
      <FileBody threadId="t" cwd="/repo" path="notes.md" file={makeFile("# V1\n", "r1")} line={null} onSaved={onSaved} />
    </Profiler>,
  );
  expect(screen.getByRole("heading", { name: "V1" })).toBeInTheDocument();
  const afterMount = onRender.mock.calls.length;

  // Clean FileBody reflects a newer file prop on the exact same render pass (no render-phase setState double-render).
  view.rerender(
    <Profiler id="file-body" onRender={onRender}>
      <FileBody threadId="t" cwd="/repo" path="notes.md" file={makeFile("# V2\n", "r2")} line={null} onSaved={onSaved} />
    </Profiler>,
  );
  expect(screen.getByRole("heading", { name: "V2" })).toBeInTheDocument();
  expect(onRender.mock.calls.length).toBe(afterMount + 1);

  // Dirty draft keeps its own text and original base revision (r2) even when disk updates to r3.
  await user.click(screen.getByRole("radio", { name: "Edit" }));
  await user.type(screen.getByRole("textbox", { name: "Edit notes.md" }), "draft");
  view.rerender(
    <Profiler id="file-body" onRender={onRender}>
      <FileBody threadId="t" cwd="/repo" path="notes.md" file={makeFile("# V3\n", "r3")} line={null} onSaved={onSaved} />
    </Profiler>,
  );
  expect(screen.getByRole("textbox", { name: "Edit notes.md" })).toHaveValue("# V2\ndraft");
  expect(screen.getByText("Unsaved changes")).toBeVisible();

  // Save sends original base_revision r2 and immediately reflects saved text + revision r4 before onSaved() delivers refreshed file.
  nextRevision = "r4";
  await user.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(puts).toEqual([{ path: "notes.md", content: "# V2\ndraft", base_revision: "r2" }]));
  expect(onSaved).toHaveBeenCalledTimes(1);
  expect(screen.queryByText("Unsaved changes")).toBeNull();

  // Editing again before onSaved() delivers refreshed file uses r4 as base_revision.
  await user.click(screen.getByRole("radio", { name: "Edit" }));
  await user.type(screen.getByRole("textbox", { name: "Edit notes.md" }), "!");
  nextRevision = "r5";
  await user.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() => expect(puts[1]).toEqual({ path: "notes.md", content: "# V2\ndraft!", base_revision: "r4" }));

  // Reverting back to the stale pre-save file.content while file prop has not yet reloaded keeps Save enabled.
  await user.click(screen.getByRole("radio", { name: "Edit" }));
  const box = screen.getByRole("textbox", { name: "Edit notes.md" });
  await user.clear(box);
  await user.type(box, "# V3\n");
  expect(screen.getByRole("button", { name: "Save" })).toBeEnabled();
});
