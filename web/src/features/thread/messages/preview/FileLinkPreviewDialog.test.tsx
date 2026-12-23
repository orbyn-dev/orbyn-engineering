import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { FileContent, Thread } from "../../../../api/types";
import { useWorkspace } from "../../../../product/state/workspace";
import { Markdown } from "../../../content";
import { useIdeMode } from "../../../ide";
import * as threadApi from "../../api";
import { ChatSourceLinks } from "../ChatSourceLinks";
import { parseLineRange } from "./FileLinkPreviewDialog";

const thread: Thread = {
  id: "t1",
  project_id: "p1",
  title: "Thread",
  engine: "codex",
  model: null,
  cwd: "/repo",
  worktree: null,
  skill_profile: null,
  scratch: false,
  active_run: null,
  last_run_state: null,
  created_at: "",
  updated_at: "",
};

const sampleFile = [
  "export function alpha() {",
  "  return 1;",
  "}",
  "export function beta() {",
  "  return 2;",
  "}",
].join("\n");

const fileContent = (over: Partial<FileContent> = {}): FileContent => ({
  path: "src/demo.ts",
  content: sampleFile,
  revision: "r1",
  size: sampleFile.length,
  binary: false,
  truncated: false,
  max_bytes: 1_048_576,
  read_only: false,
  ...over,
});

beforeEach(() => {
  window.location.hash = "#/threads/t1";
  useWorkspace.setState({ threads: { t1: thread } });
  vi.spyOn(threadApi.api, "resolveThreadPath").mockImplementation(async (_, { cwd, path }) => ({
    cwd,
    checkout_path: path,
    repository_path: path,
  }));
});

afterEach(() => vi.restoreAllMocks());

describe("parseLineRange", () => {
  it("parses #L start/end ranges, single lines, and colon ranges", () => {
    expect(parseLineRange("src/a.ts#L10-L25", 10)).toEqual({ startLine: 10, endLine: 25 });
    expect(parseLineRange("src/a.ts#L28C4", 28)).toEqual({ startLine: 28, endLine: null });
    expect(parseLineRange("src/a.ts:4-6", 4)).toEqual({ startLine: 4, endLine: 6 });
    expect(parseLineRange("src/a.ts", null)).toEqual({ startLine: null, endLine: null });
  });
});

describe("FileLinkPreviewDialog", () => {
  it("opens on file-link click, shows path, line range, and preview content, and closes on Escape without losing scroll position", async () => {
    const readSpy = vi.spyOn(threadApi, "readThreadFile").mockResolvedValue(fileContent());
    const openIdeSpy = vi.spyOn(useIdeMode.getState(), "openInIde").mockResolvedValue(undefined);

    const { container } = render(
      <div className="transcript" data-testid="transcript" style={{ overflowY: "auto", height: "200px" }}>
        <ChatSourceLinks threadId="t1">
          <Markdown text="[Inspect beta](src/demo.ts#L4-L6)" />
        </ChatSourceLinks>
      </div>,
    );

    const transcript = container.querySelector<HTMLElement>('[data-testid="transcript"]')!;
    transcript.scrollTop = 340;

    await userEvent.click(screen.getByRole("button", { name: "Inspect beta" }));

    const dialog = await screen.findByRole("dialog", { name: /File preview/ });
    expect(readSpy).toHaveBeenCalledWith("t1", "src/demo.ts", expect.any(AbortSignal), undefined);
    expect(within(dialog).getByText("src/demo.ts")).toBeInTheDocument();
    expect(within(dialog).getByText("Lines 4–6")).toBeInTheDocument();
    expect(await within(dialog).findByText("export function beta() {")).toBeInTheDocument();
    expect(openIdeSpy).not.toHaveBeenCalled();
    expect(window.location.hash).toBe("#/threads/t1");
    expect(transcript.scrollTop).toBe(340);

    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: /File preview/ })).toBeNull();
    expect(transcript.scrollTop).toBe(340);
    expect(window.location.hash).toBe("#/threads/t1");
  });

  it("preserves the start line for :start-end inline code links when opening in editor", async () => {
    vi.spyOn(threadApi, "readThreadFile").mockResolvedValue(fileContent());
    const openIdeSpy = vi.spyOn(useIdeMode.getState(), "openInIde").mockResolvedValue(undefined);

    render(
      <ChatSourceLinks threadId="t1">
        <Markdown text="See `src/demo.ts:4-6` for details." />
      </ChatSourceLinks>,
    );

    await userEvent.click(screen.getByRole("button", { name: "src/demo.ts:4-6" }));
    const dialog = await screen.findByRole("dialog", { name: /File preview/ });
    expect(within(dialog).getByText("Lines 4–6")).toBeInTheDocument();
    await within(dialog).findByText("export function beta() {");

    await userEvent.click(within(dialog).getByRole("button", { name: "Open in editor" }));
    expect(screen.queryByRole("dialog", { name: /File preview/ })).toBeNull();
    expect(openIdeSpy).toHaveBeenCalledExactlyOnceWith({
      project_id: "p1",
      path: "src/demo.ts",
      line: 4,
      column: null,
      switch_to_ide: true,
      worktreePath: "/repo",
    });
  });

  it("shows an explicit notice for binary files and still offers Open in editor", async () => {
    vi.spyOn(threadApi, "readThreadFile").mockResolvedValue(
      fileContent({ path: "assets/logo.png", content: "", binary: true, size: 4096 }),
    );
    const openIdeSpy = vi.spyOn(useIdeMode.getState(), "openInIde").mockResolvedValue(undefined);

    render(
      <ChatSourceLinks threadId="t1">
        <Markdown text="[Logo](assets/logo.png)" />
      </ChatSourceLinks>,
    );

    await userEvent.click(screen.getByRole("button", { name: "Logo" }));
    const dialog = await screen.findByRole("dialog", { name: /File preview/ });
    expect(await within(dialog).findByRole("status")).toHaveTextContent(/Binary file .* cannot be previewed inline/i);

    await userEvent.click(within(dialog).getByRole("button", { name: "Open in editor" }));
    expect(openIdeSpy).toHaveBeenCalledExactlyOnceWith({
      project_id: "p1",
      path: "assets/logo.png",
      line: null,
      column: null,
      switch_to_ide: true,
      worktreePath: "/repo",
    });
  });

  it("shows an explicit notice for truncated large files", async () => {
    vi.spyOn(threadApi, "readThreadFile").mockResolvedValue(
      fileContent({ path: "data/huge.log", content: "", truncated: true, size: 3_145_728, max_bytes: 1_048_576 }),
    );

    render(
      <ChatSourceLinks threadId="t1">
        <Markdown text="[Huge](data/huge.log)" />
      </ChatSourceLinks>,
    );

    await userEvent.click(screen.getByRole("button", { name: "Huge" }));
    const dialog = await screen.findByRole("dialog", { name: /File preview/ });
    expect(await within(dialog).findByRole("status")).toHaveTextContent(/too large for quick preview/i);
  });

  it("shows a notice when the requested line is past EOF", async () => {
    vi.spyOn(threadApi, "readThreadFile").mockResolvedValue(fileContent());

    render(
      <ChatSourceLinks threadId="t1">
        <Markdown text="[Beyond EOF](src/demo.ts#L99)" />
      </ChatSourceLinks>,
    );

    await userEvent.click(screen.getByRole("button", { name: "Beyond EOF" }));
    const dialog = await screen.findByRole("dialog", { name: /File preview/ });
    expect(await within(dialog).findByRole("status")).toHaveTextContent(/Line 99 is past the end of this file \(6 lines\)/i);
  });

  it("shows an error alert when the file preview cannot be read", async () => {
    vi.spyOn(threadApi, "readThreadFile").mockRejectedValue(new Error("file not found"));

    render(
      <ChatSourceLinks threadId="t1">
        <Markdown text="[Missing](src/missing.ts)" />
      </ChatSourceLinks>,
    );

    await userEvent.click(screen.getByRole("button", { name: "Missing" }));
    const dialog = await screen.findByRole("dialog", { name: /File preview/ });
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(/Couldn't read file preview\./);
  });
});
