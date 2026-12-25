import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Thread } from "../../../api/types";
import type { ToolItem } from "../../../product/timeline/types";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { OpenStateScope } from "../../../ui/openState";
import { useIdeMode } from "../../ide";
import { reposApi } from "../../repos";
import * as threadApi from "../api";
import { ChatSourceLinks, openChatFolder } from "../messages/ChatSourceLinks";
import { TimelineThread } from "../timeline/timelineThread";
import { Block } from "./blocks/Block";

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

const makeItem = (name: string, args: unknown, result: string): ToolItem => ({
  kind: "tool",
  key: `k-${name}`,
  callId: `call-${name}`,
  seq: 1,
  runId: "r1",
  ts: "",
  name,
  args: JSON.stringify(args),
  output: "",
  result,
  exitCode: null,
  outcome: "success",
  done: true,
});

function renderBlock(item: ToolItem) {
  return render(
    <TimelineThread value="t1">
      <OpenStateScope value="t1">
        <ChatSourceLinks threadId="t1">
          <Block item={item} running={false} state="done" ms={null} cwd="/repo" />
        </ChatSourceLinks>
      </OpenStateScope>
    </TimelineThread>,
  );
}

beforeEach(() => {
  window.location.hash = "#/threads/t1";
  useWorkspace.setState({ threads: { t1: thread } });
  Element.prototype.scrollIntoView = vi.fn();
  vi.spyOn(reposApi(), "taskFolder").mockResolvedValue(null);
  // Match real orbynd: resolve_thread_path checks `.is_file()` and returns `checkout_path: null` for directories.
  vi.spyOn(threadApi.api, "resolveThreadPath").mockImplementation(async (_, { cwd, path }) => {
    const looksLikeFile = /\.[a-z0-9]+$/i.test(path);
    return {
      cwd,
      checkout_path: looksLikeFile ? path : null,
      repository_path: path,
    };
  });
});

afterEach(() => vi.restoreAllMocks());

describe("Tool block handoff (ListBlock, Read, Edit, Create)", () => {
  it("opens ListBlock folder in Code Explorer instead of opening a directory as a file tab", async () => {
    const reveal = vi.spyOn(useUi.getState(), "revealFile");
    const openInIde = vi.spyOn(useIdeMode.getState(), "openInIde").mockResolvedValue(undefined);
    const item = makeItem("LS", { path: "/repo/src" }, "- /repo/src/\n  - app.ts\n  - nested/");

    renderBlock(item);

    // Folder action opens directory in Code Explorer, NEVER revealFile as a file tab.
    await userEvent.click(screen.getByRole("button", { name: "Open in Code" }));
    await waitFor(() =>
      expect(openInIde).toHaveBeenCalledWith(
        expect.objectContaining({
          project_id: "p1",
          path: "src",
          directory: true,
          switch_to_ide: true,
          worktreePath: "/repo",
        }),
      ),
    );
    expect(reveal).not.toHaveBeenCalled();

    // Clicking a nested subfolder entry opens that folder in Code Explorer.
    openInIde.mockClear();
    await userEvent.click(screen.getByRole("link", { name: "nested/" }));
    await waitFor(() =>
      expect(openInIde).toHaveBeenCalledWith(
        expect.objectContaining({
          project_id: "p1",
          path: "src/nested",
          directory: true,
          switch_to_ide: true,
        }),
      ),
    );

    // Clicking a file entry opens that file directly in Code mode.
    openInIde.mockClear();
    await userEvent.click(screen.getByRole("link", { name: "app.ts" }));
    await waitFor(() =>
      expect(openInIde).toHaveBeenCalledWith(
        expect.objectContaining({
          project_id: "p1",
          path: "src/app.ts",
          switch_to_ide: true,
        }),
      ),
    );
    expect(openInIde.mock.calls[0]?.[0]).not.toHaveProperty("directory", true);
  });

  it("resolves secondary-repo task checkouts for openChatFolder including '.' without calling resolveThreadPath", async () => {
    const openInIde = vi.spyOn(useIdeMode.getState(), "openInIde").mockResolvedValue(undefined);
    vi.spyOn(reposApi(), "taskFolder").mockResolvedValue({
      root: "/repo",
      branch: "task",
      max_per_thread: 8,
      repos: [{ repo_id: "secondary", name: "client", branch: "task", trusted: true, added: 0, deleted: 0 }],
    });

    await openChatFolder("t1", ".", "secondary");
    expect(threadApi.api.resolveThreadPath).not.toHaveBeenCalled();
    expect(openInIde).toHaveBeenCalledWith(
      expect.objectContaining({
        project_id: "p1",
        path: ".",
        directory: true,
        repoId: "secondary",
        worktreePath: "/repo/client",
        switch_to_ide: true,
      }),
    );

    openInIde.mockClear();
    await openChatFolder("t1", "client/src/components");
    expect(openInIde).toHaveBeenCalledWith(
      expect.objectContaining({
        project_id: "p1",
        path: "src/components",
        directory: true,
        repoId: "secondary",
        worktreePath: "/repo/client",
        switch_to_ide: true,
      }),
    );
  });

  it("opens Read block in Code with start/end line on 1-click and opens Quick Peek on Alt+Click or Quick peek button", async () => {
    const openInIde = vi.spyOn(useIdeMode.getState(), "openInIde").mockResolvedValue(undefined);
    vi.spyOn(threadApi, "readThreadFile").mockResolvedValue({
      path: "src/a.ts",
      content: Array.from({ length: 20 }, (_, i) => `const line${i + 1} = ${i + 1};`).join("\n"),
      revision: "r1",
      size: 200,
      binary: false,
      truncated: false,
      max_bytes: 1_048_576,
      read_only: false,
    });
    const item = makeItem(
      "Read",
      { file_path: "/repo/src/a.ts", offset: 10, limit: 3 },
      "    10→const line10 = 10;\n    11→const line11 = 11;\n    12→const line12 = 12;",
    );

    renderBlock(item);

    // 1-click opens Code directly with line range 10..12
    await userEvent.click(screen.getByRole("button", { name: "Open in Code" }));
    await waitFor(() =>
      expect(openInIde).toHaveBeenCalledWith(
        expect.objectContaining({
          project_id: "p1",
          path: "src/a.ts",
          line: 10,
          endLine: 12,
          switch_to_ide: true,
        }),
      ),
    );

    // Alt+Click opens Quick Peek without switching to Code
    openInIde.mockClear();
    fireEvent.click(screen.getByRole("button", { name: "Open in Code" }), { altKey: true });
    const dialog = await screen.findByRole("dialog", { name: /File preview/ });
    expect(within(dialog).getByText("Lines 10–12")).toBeInTheDocument();
    expect(openInIde).not.toHaveBeenCalled();

    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: /File preview/ })).toBeNull();

    // Clicking the inline Quick peek button also opens Quick Peek
    await userEvent.click(screen.getByRole("button", { name: /Quick peek/i }));
    expect(await screen.findByRole("dialog", { name: /File preview/ })).toBeInTheDocument();
    expect(openInIde).not.toHaveBeenCalled();
  });
});
