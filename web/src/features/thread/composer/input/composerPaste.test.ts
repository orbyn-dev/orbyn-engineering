import type { ClipboardEvent, MutableRefObject } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CHIP_ATTRIBUTE, CHIP_MIME, chipsClipboard, type ComposerChip, type FileChip } from "../../../../product/composer/composerContext";
import { LARGE_PASTE_BYTES } from "./composerInput";
import { handleComposerPaste } from "./composerPaste";

// A pasted chip can name another repository of the thread: its text is that repository's file, never the thread's own copy.

const carried = (chips: unknown[]) => JSON.stringify({ version: 1, chips });

function paste(payload: string) {
  const addChips = vi.fn();
  const prevented = vi.fn();
  handleComposerPaste(
    { clipboardData: { getData: (type: string) => (type === CHIP_MIME ? payload : "") }, preventDefault: prevented } as unknown as ClipboardEvent<HTMLTextAreaElement>,
    { thread: { id: "t" }, shiftPaste: { current: false }, addChips, upload: vi.fn(), setError: vi.fn() },
  );
  return { addChips, prevented };
}

/** The content route: every URL asked, and the file it answers. */
function serve(content: string) {
  const asked: string[] = [];
  vi.stubGlobal("fetch", vi.fn(async (input: string) => {
    asked.push(String(input));
    return new Response(JSON.stringify({ path: "notes.txt", revision: "r1", content, size: content.length, binary: false, truncated: false }));
  }));
  return asked;
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

it("reads a pasted foreign file from its own repository", async () => {
  const asked = serve("planner notes\n");
  const { addChips, prevented } = paste(carried([
    { id: "f", kind: "file", path: "notes.txt", line: null, excerpt: null, language: null, repoId: "planner", repoName: "orbyn-planner" },
  ]));
  expect(prevented).toHaveBeenCalled();
  await vi.waitFor(() => expect(addChips).toHaveBeenCalled());
  expect(asked).toHaveLength(1);
  const query = new URL(asked[0]!, "http://x").searchParams;
  expect(query.get("path")).toBe("notes.txt");
  expect(query.get("repo_id")).toBe("planner");
  expect(addChips.mock.calls[0]![0]).toBe("t");
  expect(addChips.mock.calls[0]![1][0]).toMatchObject({ path: "notes.txt", excerpt: "planner notes\n", repoId: "planner", repoName: "orbyn-planner" });
});

it("reads a pasted file of the thread's own checkout with no repo_id, as before", async () => {
  const asked = serve("mine\n");
  const { addChips } = paste(carried([{ id: "f", kind: "file", path: "notes.txt", line: null, excerpt: null, language: null }]));
  await vi.waitFor(() => expect(addChips).toHaveBeenCalled());
  expect(new URL(asked[0]!, "http://x").searchParams.has("repo_id")).toBe(false);
  expect(addChips.mock.calls[0]![1][0]).toMatchObject({ path: "notes.txt", excerpt: "mine\n" });
});

/* Paste that reads no file: the HTML form of a chip copy, a payload that is no chip, files, and long or short text. */
type PasteData = { json?: string; html?: string; text?: string; files?: File[]; items?: Partial<DataTransferItem>[] };

function pasteOf(data: PasteData, shift = false) {
  const preventDefault = vi.fn<() => void>();
  const values: Record<string, string> = { [CHIP_MIME]: data.json ?? "", "text/html": data.html ?? "", "text/plain": data.text ?? "" };
  const event = {
    preventDefault,
    clipboardData: { getData: (type: string) => values[type] ?? "", files: data.files ?? [], items: data.items },
  } as unknown as ClipboardEvent<HTMLTextAreaElement>;
  const addChips = vi.fn<(threadId: string, chips: ComposerChip[]) => void>();
  const upload = vi.fn<(files: FileList | File[] | null) => void>();
  const shiftPaste: MutableRefObject<boolean> = { current: shift };
  const setError = vi.fn();
  handleComposerPaste(event, { thread: { id: "t" }, shiftPaste, addChips, upload, setError });
  return { preventDefault, addChips, upload, shiftPaste, setError };
}

const textChip = (excerpt: string): FileChip => ({ id: "c1", kind: "file", path: "src/app.ts", line: null, excerpt, language: null });

describe("paste that reads no file", () => {
  it("restores chips from the HTML form when the clipboard type is missing", async () => {
    const copy = chipsClipboard([textChip("text")]);
    expect(copy?.html).toContain(CHIP_ATTRIBUTE);
    const one = pasteOf({ html: copy?.html ?? "" });
    expect(one.preventDefault).toHaveBeenCalled();
    await vi.waitFor(() => expect(one.addChips).toHaveBeenCalled());
    expect(one.addChips.mock.calls[0]?.[1]).toMatchObject([{ kind: "file", path: "src/app.ts", excerpt: "text" }]);
  });

  it("treats a payload that holds no valid chip as plain paste", () => {
    const one = pasteOf({ json: JSON.stringify({ version: 2, chips: [] }), text: "hello" });
    expect(one.preventDefault).not.toHaveBeenCalled();
    expect(one.addChips).not.toHaveBeenCalled();
    expect(one.upload).not.toHaveBeenCalled();
  });

  it("keeps a chip whose file cannot be read, and reads nothing for a chip that carries its text", async () => {
    const asked = vi.fn(async () => new Response(JSON.stringify({ code: "not_found", message: "gone" }), { status: 404 }));
    vi.stubGlobal("fetch", asked);
    const unread: FileChip = { id: "c1", kind: "file", path: "src/app.ts", line: null, excerpt: null, language: null };
    const carriedText: FileChip = { ...textChip("let b;"), id: "c2", path: "b.ts" };
    const one = pasteOf({ json: JSON.stringify({ version: 1, chips: [unread, carriedText] }) });
    await vi.waitFor(() => expect(one.addChips).toHaveBeenCalled());
    expect(asked).toHaveBeenCalledTimes(1);
    expect(one.addChips.mock.calls[0]?.[1]).toMatchObject([{ path: "src/app.ts", excerpt: null }, { path: "b.ts", excerpt: "let b;" }]);
  });
});

describe("paste of files and text", () => {
  it("uses image items when files are empty and never reads both representations", () => {
    const image = new File(["x"], "shot.png", { type: "image/png" });
    const item = { kind: "file", type: image.type, getAsFile: vi.fn(() => image) };
    const both = pasteOf({ files: [image], items: [item] });
    expect(item.getAsFile).not.toHaveBeenCalled();
    expect(both.upload).toHaveBeenCalledExactlyOnceWith([image]);
    const fallback = pasteOf({ items: [item, { kind: "string", type: "text/plain" }] });
    expect(fallback.preventDefault).toHaveBeenCalled();
    expect(fallback.upload).toHaveBeenCalledExactlyOnceWith([image]);
  });

  it("reports an unreadable image without swallowing plain text", () => {
    const item = { kind: "file", type: "image/png", getAsFile: () => { throw new Error("unavailable"); } };
    const one = pasteOf({ items: [item], text: "keep me" });
    expect(one.preventDefault).not.toHaveBeenCalled();
    expect(one.upload).not.toHaveBeenCalled();
    expect(one.setError).toHaveBeenCalledWith(expect.stringMatching(/couldn’t read the pasted image/i));
  });

  it("uploads pasted files and keeps the paste from the field", () => {
    const image = new File(["x"], "shot.png", { type: "image/png" });
    const one = pasteOf({ files: [image], text: "ignored" });
    expect(one.preventDefault).toHaveBeenCalled();
    expect(one.upload).toHaveBeenCalledWith([image]);
  });

  it("keeps a long text as an attachment", async () => {
    const long = "a".repeat(LARGE_PASTE_BYTES);
    const one = pasteOf({ text: long });
    expect(one.preventDefault).toHaveBeenCalled();
    const files = one.upload.mock.calls[0]?.[0] as File[];
    expect(files).toHaveLength(1);
    expect(files[0]?.name).toBe("pasted-text.txt");
    expect(files[0]?.type).toBe("text/plain");
    expect(await files[0]?.text()).toBe(long);
    expect(one.shiftPaste.current).toBe(false);
  });

  it("pastes a long text as text when Shift was held, then forgets the Shift", () => {
    const one = pasteOf({ text: "a".repeat(LARGE_PASTE_BYTES + 1) }, true);
    expect(one.preventDefault).not.toHaveBeenCalled();
    expect(one.upload).not.toHaveBeenCalled();
    expect(one.shiftPaste.current).toBe(false);
  });

  it("leaves a short text to the field", () => {
    const one = pasteOf({ text: "a".repeat(LARGE_PASTE_BYTES - 1) });
    expect(one.preventDefault).not.toHaveBeenCalled();
    expect(one.upload).not.toHaveBeenCalled();
  });
});
