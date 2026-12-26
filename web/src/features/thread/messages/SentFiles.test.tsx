import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Thread } from "../../../api/types";
import type { SentAttachment } from "../../../product/timeline/types";
import { fileTabId, useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { TimelineThread } from "../timeline/timelineThread";
import { Markdown } from "../../content";
import { useIdeMode } from "../../ide";
import { reposApi } from "../../repos";
import { api } from "../api";
import * as threadApi from "../api";
import { ChatSourceLinks, openChatSource } from "./ChatSourceLinks";
import { SentFiles, sentPaths } from "./SentFiles";

const thread: Thread = { id: "t", project_id: "p", title: "Thread", engine: "codex", model: null,
  cwd: "/repo", worktree: null, skill_profile: null, scratch: false, active_run: null,
  last_run_state: null, created_at: "", updated_at: "" };

const answer = (body: Blob) => vi.fn(async () => ({ ok: true, status: 200, blob: async () => body }));
const view = (text: string, attachments: readonly SentAttachment[] = [{ id: "a1", name: "notes.txt", mime: "text/plain", size: 5 }]) =>
  render(
    <TimelineThread value="t">
      <SentFiles text={text} attachments={attachments} />
    </TimelineThread>,
  );

beforeEach(() => {
  vi.spyOn(api, "resolveThreadPath").mockImplementation(async (_, { cwd, path }) => ({ cwd, checkout_path: path, repository_path: path }));
  useWorkspace.setState({ threads: { t: thread } });
  useUi.setState({ panelOpen: false, panelTab: null, panelTabOrder: [] });
});
afterEach(() => vi.restoreAllMocks());

it("reads typed mentions as paths, not email addresses", () => {
  expect(sentPaths("look at @src/lib/a.ts and @README.md, then a@b.com and @plain")).toEqual([
    "src/lib/a.ts",
    "README.md",
  ]);
  expect(sentPaths("@src/lib/a.ts again @src/lib/a.ts")).toEqual(["src/lib/a.ts"]);
});

it("x-chat-attach: shows what the message carried with file-type icons and reveals a typed path", async () => {
  const user = userEvent.setup();
  const open = vi.spyOn(useIdeMode.getState(), "openInIde").mockResolvedValue(undefined);
  view("see @src/lib/a.ts");
  const chip = screen.getByRole("button", { name: "Open notes.txt" });
  expect(chip).toBeInTheDocument();
  expect(chip.querySelector("svg[data-file-kind='text']")).not.toBeNull();
  const pathChip = screen.getByRole("button", { name: "Show src/lib/a.ts" });
  expect(pathChip.querySelector("svg[data-file-kind='script']")).not.toBeNull();
  await user.click(pathChip);
  expect(open).toHaveBeenCalledExactlyOnceWith({
    project_id: "p", path: "src/lib/a.ts", line: null, column: null, switch_to_ide: true, worktreePath: "/repo",
  });
});

it("opens Markdown from the worker checkout directly in Code on click, and in Quick Peek on Alt+Click", async () => {
  const open = vi.spyOn(useIdeMode.getState(), "openInIde").mockResolvedValue(undefined);
  vi.spyOn(threadApi, "readThreadFile").mockResolvedValue({
    path: "src/lib.ts",
    content: "line 1\nline 2",
    revision: "r1",
    size: 13,
    binary: false,
    truncated: false,
    max_bytes: 1048576,
    read_only: false,
  });
  useWorkspace.setState({ threads: { t: thread, worker: { ...thread, id: "worker", cwd: "/feature",
    worktree: { path: "/feature", branch: "feature", base: "main" } } } });
  render(<ChatSourceLinks threadId="worker"><Markdown text="[View source](/feature/src/lib.ts#L28C4)" /></ChatSourceLinks>);
  await userEvent.click(screen.getByRole("button", { name: "View source" }));
  await waitFor(() => expect(open).toHaveBeenCalledExactlyOnceWith({
    project_id: "p", path: "src/lib.ts", line: 28, column: 4, switch_to_ide: true, worktreePath: "/feature",
  }));
  open.mockClear();
  fireEvent.click(screen.getByRole("button", { name: "View source" }), { altKey: true });
  const dialog = await screen.findByRole("dialog", { name: /File preview/ });
  expect(open).not.toHaveBeenCalled();
  await userEvent.click(within(dialog).getByRole("button", { name: "Open in Code" }));
  expect(open).toHaveBeenCalledExactlyOnceWith({
    project_id: "p", path: "src/lib.ts", line: 28, column: 4, switch_to_ide: true, worktreePath: "/feature",
  });
});

it("neither guesses a missing checkout nor opens an absolute path outside it", async () => {
  const open = vi.spyOn(useIdeMode.getState(), "openInIde").mockResolvedValue(undefined);
  view("see @/other/src/lib.ts and @src/main.ts:2:4");
  await userEvent.click(screen.getByRole("button", { name: "Show /other/src/lib.ts" }));
  useWorkspace.setState({ threads: {} });
  await userEvent.click(screen.getByRole("button", { name: "Show src/main.ts:2:4" }));
  expect(open).not.toHaveBeenCalled();
});

it("leaves the user in Chat if they start typing while the file link resolves", async () => {
  const open = vi.spyOn(useIdeMode.getState(), "openInIde").mockResolvedValue(undefined);
  render(<input aria-label="Draft" />);
  const pending = openChatSource("t", "notes.txt", 3);
  fireEvent.input(screen.getByLabelText("Draft"), { target: { value: "new draft" } });
  await pending;
  expect(open).not.toHaveBeenCalled();
});

it("opens only the latest resolved checkout path and preserves its position", async () => {
  const open = vi.spyOn(useIdeMode.getState(), "openInIde").mockResolvedValue(undefined);
  let release!: () => void;
  vi.mocked(api.resolveThreadPath).mockImplementationOnce(async () => {
    await new Promise<void>((resolve) => { release = resolve; });
    return { cwd: "/repo", checkout_path: "old.ts", repository_path: "old.ts" };
  }).mockResolvedValueOnce({ cwd: "/repo", checkout_path: "file.ts", repository_path: "web/file.ts" });
  const old = openChatSource("t", "old.ts", null);
  await openChatSource("t", "web/file.ts", 4, "web/file.ts:4:3");
  release();
  await old;
  expect(open).toHaveBeenCalledExactlyOnceWith({
    project_id: "p", path: "file.ts", line: 4, column: 3, switch_to_ide: true, worktreePath: "/repo",
  });
});

it("refuses missing, moved and mismatched checkout coordinates", async () => {
  const open = vi.spyOn(useIdeMode.getState(), "openInIde").mockResolvedValue(undefined);
  vi.mocked(api.resolveThreadPath)
    .mockResolvedValueOnce({ cwd: "/repo", checkout_path: null, repository_path: "file.ts" })
    .mockResolvedValueOnce({ cwd: "/other", checkout_path: "file.ts", repository_path: "file.ts" })
    .mockResolvedValueOnce({ cwd: "/repo", checkout_path: "file.ts", repository_path: "file.ts", repo_id: "other" })
    .mockRejectedValueOnce(new Error("unavailable"));
  await openChatSource("t", "file.ts", null);
  await openChatSource("t", "file.ts", null);
  await openChatSource("t", "file.ts", null, "file.ts", "expected");
  await openChatSource("t", "file.ts", null);
  await openChatSource("t", "../../README.md", null);
  expect(api.resolveThreadPath).toHaveBeenCalledTimes(4);
  expect(open).not.toHaveBeenCalled();
});

const taskRepo = { repo_id: "secondary", name: "client", branch: "task", trusted: true, added: 0, deleted: 0 };
const taskFolder = { root: "/repo", branch: "task", max_per_thread: 8, repos: [taskRepo] };
const resolvedRepoPath = { cwd: "/repo", checkout_path: "source.ts", repository_path: "source.ts", repo_id: "secondary" };

it.each(["p", "secondary"])("opens a task file in its own worktree for repository %s", async (repoId) => {
  const open = vi.spyOn(useIdeMode.getState(), "openInIde").mockResolvedValue(undefined);
  vi.mocked(api.resolveThreadPath).mockResolvedValueOnce({ ...resolvedRepoPath, repo_id: repoId });
  const read = vi.spyOn(reposApi(), "taskFolder").mockResolvedValue({ ...taskFolder, repos: [{ ...taskRepo, repo_id: repoId }] });
  await openChatSource("t", "client/source.ts", 5, "client/source.ts:5:2");
  expect(read).toHaveBeenCalledWith("t", expect.any(AbortSignal));
  expect(open).toHaveBeenCalledExactlyOnceWith({
    project_id: "p", path: "source.ts", line: 5, column: 2, switch_to_ide: true,
    worktreePath: "/repo/client", ...(repoId === "p" ? {} : { repoId }),
  });
});

it("never falls back to the default checkout when a task repository cannot be identified", async () => {
  const open = vi.spyOn(useIdeMode.getState(), "openInIde").mockResolvedValue(undefined);
  vi.mocked(api.resolveThreadPath).mockResolvedValue(resolvedRepoPath);
  const read = vi.spyOn(reposApi(), "taskFolder");
  for (const result of [null, { ...taskFolder, root: "/other" }, { ...taskFolder, repos: [] },
    { ...taskFolder, repos: [taskRepo, taskRepo] }, { ...taskFolder, repos: [{ ...taskRepo, trusted: false }] },
    { ...taskFolder, repos: [{ ...taskRepo, name: "../other" }] }]) {
    read.mockResolvedValueOnce(result);
    await openChatSource("t", "client/source.ts", null);
  }
  expect(open).not.toHaveBeenCalled();
});

it("ignores a late task folder after a newer ordinary file click", async () => {
  const open = vi.spyOn(useIdeMode.getState(), "openInIde").mockResolvedValue(undefined);
  vi.mocked(api.resolveThreadPath).mockResolvedValueOnce(resolvedRepoPath);
  let release!: () => void;
  const read = vi.spyOn(reposApi(), "taskFolder").mockImplementationOnce(async () => {
    await new Promise<void>((resolve) => { release = resolve; });
    return taskFolder;
  });
  const old = openChatSource("t", "client/source.ts", null);
  await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
  await openChatSource("t", "new.ts", null);
  release();
  await old;
  expect(read).toHaveBeenCalledTimes(1);
  expect(open).toHaveBeenCalledExactlyOnceWith({
    project_id: "p", path: "new.ts", line: null, column: null, switch_to_ide: true, worktreePath: "/repo",
  });
});

it("opens a non-image attachment in the right-side viewer tab", async () => {
  const user = userEvent.setup();
  view("read it");
  await user.click(screen.getByRole("button", { name: "Open notes.txt" }));
  const expectedTab = fileTabId({ kind: "attachment", id: "a1", name: "notes.txt", mime: "text/plain" });
  expect(useUi.getState().panelOpen).toBe(true);
  expect(useUi.getState().panelTab).toBe(expectedTab);
});

const png = () => answer(new Blob([new Uint8Array([1])], { type: "image/png" }));
const shots = [
  { id: "a2", name: "Phone screen", mime: "image/png", size: 1 },
  { id: "a3", name: "Network list", mime: "image/png", size: 1 },
  { id: "a4", name: "login-error.log", mime: "text/plain", size: 9 },
];

it("x-chat-attach: draws a sent image as a thumbnail in its message's gallery, opens it in the panel, and releases the object URL", async () => {
  const user = userEvent.setup();
  const revoke = vi.fn();
  let n = 0;
  URL.createObjectURL = vi.fn(() => `blob:shot${++n}`);
  URL.revokeObjectURL = revoke;
  vi.stubGlobal("fetch", png());
  const mounted = view("look", shots.slice(0, 1));
  const thumb = await screen.findByRole("button", { name: "Open Phone screen" });
  expect(within(thumb).getByRole("img", { name: "Phone screen" })).toHaveAttribute("src", "blob:shot1");
  await user.click(thumb);
  expect(useUi.getState().panelOpen).toBe(true);
  expect(useUi.getState().panelTab).toBe(fileTabId({ kind: "attachment", id: "a2", name: "Phone screen", mime: "image/png" }));
  mounted.unmount();
  await waitFor(() => expect(revoke).toHaveBeenCalledWith("blob:shot1"));
});

it("shows each sent Point and Chat source and expands it independently", async () => {
  URL.createObjectURL = vi.fn(() => "blob:snap");
  URL.revokeObjectURL = vi.fn();
  vi.stubGlobal("fetch", png());
  view("look", [{
    id: "a9",
    name: "Snap Shot · Safari.png",
    mime: "image/png",
    size: 1,
    source: { kind: "snap_shot", captured_at: "2026-11-22T14:32:08Z", app_name: "Safari", window_title: "Acme · Sign in" },
  }, {
    id: "a10", name: "notes.png", mime: "image/png", size: 1,
    source: { kind: "snap_shot", captured_at: "2026-11-22T14:32:08Z", app_name: "Notes", window_title: "Invoice totals" },
  }]);
  await screen.findByRole("button", { name: "Open notes.png" });
  const [first, second] = screen.getAllByText("Point and Chat");
  expect(screen.getByText("Safari · Acme · Sign in")).toBeVisible();
  expect(screen.getByText("Notes · Invoice totals")).toBeVisible();
  await userEvent.click(first!);
  expect(first!.parentElement).toHaveAttribute("open");
  expect(second!.parentElement).not.toHaveAttribute("open");
  expect(screen.getByText("Acme · Sign in")).toBeVisible();
});

it("opens gallery images and file chips in their respective right-panel attachment tabs", async () => {
  const user = userEvent.setup();
  let n = 0;
  URL.createObjectURL = vi.fn(() => `blob:shot${++n}`);
  URL.revokeObjectURL = vi.fn();
  vi.stubGlobal("fetch", png());
  view("look", shots);
  await user.click(await screen.findByRole("button", { name: "Open Network list" }));
  expect(useUi.getState().panelTab).toBe(fileTabId({ kind: "attachment", id: "a3", name: "Network list", mime: "image/png" }));
  await user.click(screen.getByRole("button", { name: "Open login-error.log" }));
  expect(useUi.getState().panelTab).toBe(fileTabId({ kind: "attachment", id: "a4", name: "login-error.log", mime: "text/plain" }));
});

it("says so in the thumbnail when an image cannot be loaded", async () => {
  vi.stubGlobal("fetch", vi.fn(async () => ({ ok: false, status: 404, json: async () => ({ code: "not_found", message: "Gone." }) })));
  view("look", shots.slice(0, 1));
  expect(await screen.findByText("Image unavailable · Phone screen")).toBeInTheDocument();
});

it("does not override a manual switch to Code when a task-folder lookup arrives late", async () => {
  const initial = useIdeMode.getState();
  const original = initial.openInIde;
  const open = vi.spyOn(initial, "openInIde").mockResolvedValue(undefined);
  vi.mocked(api.resolveThreadPath).mockResolvedValueOnce(resolvedRepoPath);
  let release!: () => void;
  const read = vi.spyOn(reposApi(), "taskFolder").mockImplementationOnce(async () => {
    await new Promise<void>(resolve => { release = resolve; });
    return taskFolder;
  });
  try {
    useIdeMode.setState({ localMode: "ade" });
    const lookup = openChatSource("t", "client/source.ts", null);
    await waitFor(() => expect(read).toHaveBeenCalledTimes(1));
    useIdeMode.setState({ localMode: "ide" });
    expect(read.mock.calls[0]?.[1]?.aborted).toBe(true);
    release();
    await lookup;
    expect(open).not.toHaveBeenCalled();
  } finally {
    useIdeMode.setState({ localMode: initial.localMode, openInIde: original });
  }
});

it.each(["p", "secondary"])("routes native GPUI host jumps for task repository %s with full checkout coordinates", async repoId => {
  const initial = useIdeMode.getState();
  const openInIde = vi.fn().mockResolvedValue(undefined);
  vi.mocked(api.resolveThreadPath).mockResolvedValueOnce({ ...resolvedRepoPath, repo_id: repoId });
  const native = { available: true, mode: "ade", dock: "docked", host: "rscode-gpui",
    project_id: "p", worktree_path: "/another", active_file: null, reason: null } as const;
  try {
    useIdeMode.setState({ status: repoId === "p" ? native : null, localMode: "ade", openInIde });
    vi.spyOn(reposApi(), "taskFolder").mockImplementationOnce(async () => {
      useIdeMode.setState({ status: native });
      return { ...taskFolder, repos: [{ ...taskRepo, repo_id: repoId }] };
    });
    await openChatSource("t", "client/source.ts", 5);
    expect(openInIde).toHaveBeenCalledExactlyOnceWith({
      project_id: "p",
      path: "source.ts",
      line: 5,
      column: null,
      switch_to_ide: true,
      worktreePath: "/repo/client",
      ...(repoId === "p" ? {} : { repoId }),
    });
  } finally {
    useIdeMode.setState({ status: initial.status, localMode: initial.localMode, openInIde: initial.openInIde });
  }
});
