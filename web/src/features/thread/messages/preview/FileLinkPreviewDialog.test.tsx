import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { FileContent, Thread } from "../../../../api/types";
import { parseFileLocation } from "../../../../product/state/navigation/codeNavigation";
import { useWorkspace } from "../../../../product/state/workspace";
import { Markdown } from "../../../content";
import * as contentModule from "../../../content";
import { useIdeMode } from "../../../ide";
import { reposApi } from "../../../repos";
import * as threadApi from "../../api";
import { ChatSourceLinks } from "../ChatSourceLinks";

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
  Element.prototype.scrollIntoView = vi.fn();
  vi.spyOn(threadApi.api, "resolveThreadPath").mockImplementation(async (_, { cwd, path }) => ({
    cwd,
    checkout_path: path,
    repository_path: path,
  }));
});

afterEach(() => vi.restoreAllMocks());

describe("parseFileLocation", () => {
  it("parses #L start/end ranges, single lines, and colon ranges", () => {
    expect(parseFileLocation("src/a.ts#L10-L25", 10)).toMatchObject({ line: 10, endLine: 25 });
    expect(parseFileLocation("src/a.ts#L28C4", 28)).toMatchObject({ line: 28, endLine: null });
    expect(parseFileLocation("src/a.ts:4-6", 4)).toMatchObject({ line: 4, endLine: 6 });
    expect(parseFileLocation("src/a.ts", null)).toMatchObject({ line: null, endLine: null });
  });
});

describe("FileLinkPreviewDialog", () => {
  it("opens Code directly on 1-click with #L start-end range without opening Quick Peek", async () => {
    const readSpy = vi.spyOn(threadApi, "readThreadFile").mockResolvedValue(fileContent());
    const openIdeSpy = vi.spyOn(useIdeMode.getState(), "openInIde").mockResolvedValue(undefined);

    render(
      <ChatSourceLinks threadId="t1">
        <Markdown text="[Inspect beta](src/demo.ts#L4-L6)" />
      </ChatSourceLinks>,
    );

    await userEvent.click(screen.getByRole("button", { name: "Inspect beta" }));
    await waitFor(() =>
      expect(openIdeSpy).toHaveBeenCalledExactlyOnceWith({
        project_id: "p1",
        path: "src/demo.ts",
        line: 4,
        endLine: 6,
        column: null,
        switch_to_ide: true,
        worktreePath: "/repo",
      }),
    );
    expect(screen.queryByRole("dialog", { name: /File preview/ })).toBeNull();
    expect(readSpy).not.toHaveBeenCalled();
  });

  it("opens Quick Peek on Alt+Click with syntax highlighting, scrolls to range, and closes on Escape without losing scroll", async () => {
    const readSpy = vi.spyOn(threadApi, "readThreadFile").mockResolvedValue(fileContent());
    const openIdeSpy = vi.spyOn(useIdeMode.getState(), "openInIde").mockResolvedValue(undefined);
    vi.spyOn(contentModule, "highlight").mockResolvedValue(
      sampleFile.split("\n").map((line) => [{ content: line, color: "rgb(10, 20, 30)" }]),
    );

    const { container } = render(
      <div className="transcript" data-testid="transcript" style={{ overflowY: "auto", height: "200px" }}>
        <ChatSourceLinks threadId="t1">
          <Markdown text="[Inspect beta](src/demo.ts#L4-L6)" />
        </ChatSourceLinks>
      </div>,
    );

    const transcript = container.querySelector<HTMLElement>('[data-testid="transcript"]')!;
    transcript.scrollTop = 340;

    fireEvent.click(screen.getByRole("button", { name: "Inspect beta" }), { altKey: true });

    const dialog = await screen.findByRole("dialog", { name: /File preview/ });
    expect(readSpy).toHaveBeenCalledTimes(1);
    expect(readSpy).toHaveBeenCalledWith("t1", "src/demo.ts", expect.any(AbortSignal), undefined);
    expect(within(dialog).getByText("src/demo.ts")).toBeInTheDocument();
    expect(within(dialog).getByText("Lines 4–6")).toBeInTheDocument();
    expect(await within(dialog).findByText("export function beta() {")).toBeInTheDocument();
    await waitFor(() =>
      expect(dialog.querySelectorAll('.file-link-preview-line[data-highlighted="true"]')).toHaveLength(3),
    );
    expect(dialog.querySelector(".file-link-preview-text span[style]")).not.toBeNull();
    expect(Element.prototype.scrollIntoView).toHaveBeenCalled();
    expect(openIdeSpy).not.toHaveBeenCalled();
    expect(window.location.hash).toBe("#/threads/t1");
    expect(transcript.scrollTop).toBe(340);

    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: /File preview/ })).toBeNull();
    expect(transcript.scrollTop).toBe(340);
    expect(window.location.hash).toBe("#/threads/t1");
  });

  it("avoids double-fetch and preserves line range for :start-end links when clicking Open in Code", async () => {
    const readSpy = vi.spyOn(threadApi, "readThreadFile").mockResolvedValue(fileContent());
    const openIdeSpy = vi.spyOn(useIdeMode.getState(), "openInIde").mockResolvedValue(undefined);

    render(
      <ChatSourceLinks threadId="t1">
        <Markdown text="See `src/demo.ts:4-6` for details." />
      </ChatSourceLinks>,
    );

    fireEvent.click(screen.getByRole("button", { name: "src/demo.ts:4-6" }), { altKey: true });
    const dialog = await screen.findByRole("dialog", { name: /File preview/ });
    expect(within(dialog).getByText("Lines 4–6")).toBeInTheDocument();
    await within(dialog).findByText("export function beta() {");

    await userEvent.click(within(dialog).getByRole("button", { name: "Open in Code" }));
    expect(screen.queryByRole("dialog", { name: /File preview/ })).toBeNull();
    expect(threadApi.api.resolveThreadPath).toHaveBeenCalledTimes(1);
    expect(readSpy).toHaveBeenCalledTimes(1);
    expect(openIdeSpy).toHaveBeenCalledExactlyOnceWith({
      project_id: "p1",
      path: "src/demo.ts",
      line: 4,
      endLine: 6,
      column: null,
      switch_to_ide: true,
      worktreePath: "/repo",
    });
  });

  it("supports Copy, Reveal in Finder/Explorer, and Open in External Editor actions", async () => {
    vi.spyOn(threadApi, "readThreadFile").mockResolvedValue(fileContent());
    const copied: string[] = [];
    Object.defineProperty(navigator, "clipboard", {
      value: { writeText: async (text: string) => { copied.push(text); } },
      configurable: true,
    });
    vi.spyOn(threadApi.api, "editors").mockResolvedValue([
      { id: "vscode", name: "VS Code", launch_style: "goto", file_manager: false },
      { id: "finder", name: "Finder", launch_style: "reveal", file_manager: true },
    ] as never);
    const openOutside = vi.spyOn(threadApi.api, "openInEditor").mockResolvedValue(undefined as never);

    render(
      <ChatSourceLinks threadId="t1">
        <Markdown text="[Inspect beta](src/demo.ts#L4-L6)" />
      </ChatSourceLinks>,
    );

    fireEvent.click(screen.getByRole("button", { name: "Inspect beta" }), { altKey: true });
    const dialog = await screen.findByRole("dialog", { name: /File preview/ });
    await within(dialog).findByText("export function beta() {");

    await userEvent.click(within(dialog).getByRole("button", { name: "Copy" }));
    expect(copied).toEqual(["export function beta() {\n  return 2;\n}"]);

    await userEvent.click(within(dialog).getByRole("button", { name: /Reveal in (Finder|Explorer)/ }));
    await waitFor(() => expect(openOutside).toHaveBeenCalledWith("t1", { path: "src/demo.ts", editor: "finder" }));

    await userEvent.click(within(dialog).getByRole("button", { name: "Open in External Editor" }));
    await waitFor(() =>
      expect(openOutside).toHaveBeenLastCalledWith("t1", { path: "src/demo.ts", editor: "vscode", line: 4 }),
    );
    Object.defineProperty(navigator, "clipboard", { value: undefined, configurable: true });
  });

  it("shows an explicit notice for binary files and still offers Open in Code", async () => {
    vi.spyOn(threadApi, "readThreadFile").mockResolvedValue(
      fileContent({ path: "assets/logo.png", content: "", binary: true, size: 4096 }),
    );
    const openIdeSpy = vi.spyOn(useIdeMode.getState(), "openInIde").mockResolvedValue(undefined);

    render(
      <ChatSourceLinks threadId="t1">
        <Markdown text="[Logo](assets/logo.png)" />
      </ChatSourceLinks>,
    );

    fireEvent.click(screen.getByRole("button", { name: "Logo" }), { altKey: true });
    const dialog = await screen.findByRole("dialog", { name: /File preview/ });
    expect(await within(dialog).findByRole("status")).toHaveTextContent(/Binary file .* cannot be previewed inline/i);

    await userEvent.click(within(dialog).getByRole("button", { name: "Open in Code" }));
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

    fireEvent.click(screen.getByRole("button", { name: "Huge" }), { altKey: true });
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

    fireEvent.click(screen.getByRole("button", { name: "Beyond EOF" }), { altKey: true });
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

    fireEvent.click(screen.getByRole("button", { name: "Missing" }), { altKey: true });
    const dialog = await screen.findByRole("dialog", { name: /File preview/ });
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(/Couldn't read file preview\./);
  });

  it("fails honestly instead of falling back to thread.cwd when a secondary-repo checkout cannot be resolved", async () => {
    vi.spyOn(threadApi.api, "resolveThreadPath").mockResolvedValueOnce({
      cwd: "/repo",
      checkout_path: "src/sub.ts",
      repository_path: "src/sub.ts",
      repo_id: "secondary",
    });
    vi.spyOn(reposApi(), "taskFolder").mockResolvedValueOnce(null);
    const readSpy = vi.spyOn(threadApi, "readThreadFile").mockResolvedValue(fileContent());

    render(
      <ChatSourceLinks threadId="t1">
        <Markdown text="[Sub](client/src/sub.ts)" />
      </ChatSourceLinks>,
    );

    fireEvent.click(screen.getByRole("button", { name: "Sub" }), { altKey: true });
    const dialog = await screen.findByRole("dialog", { name: /File preview/ });
    expect(await within(dialog).findByRole("alert")).toHaveTextContent("This file's checkout is unavailable.");
    expect(readSpy).not.toHaveBeenCalled();
  });
});
