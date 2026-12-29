import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useConnection } from "../../../../product/state/connection";
import { useWorkspace } from "../../../../product/state/workspace";
import { levelKey, useExplorer } from "../../../workspace";
import { clearShellFolder, setShellFolder } from "../shellFolder";
import { recordCommand } from "./history";
import { TerminalInput } from "./TerminalInput";

const ROOT = "/w/tree";
const level = (...names: [string, "file" | "directory"][]) => ({ data: { entries: names.map(([name, kind]) => ({ name, kind })) }, loading: false, error: null });
const loadLevel = vi.fn((_projectId: string, _worktreeId: string, _dir: string) => Promise.resolve());

const setup = (key: string, root = ROOT) => {
  useWorkspace.setState({
    threads: { th: { id: "th", project_id: "p", engine: "claude", model: "Sonnet", active_run: null } },
    engines: { data: [{ id: "claude", name: "Claude", installed: true, auth: "logged_in" }] },
  } as never);
  useExplorer.setState({
    worktrees: { p: { data: { project_id: "p", git: true, worktrees: [{ id: "w1", path: root, threads: [{ id: "th" }] }] }, loading: false, error: null } },
    levels: {
      [levelKey("p", "w1", "")]: level(["README.md", "file"], ["src", "directory"]),
      [levelKey("p", "w1", "src")]: level(["main.tsx", "file"], ["lib", "directory"]),
      [levelKey("p", "w1", "src/lib")]: level(["util.ts", "file"]),
    },
    loadWorktrees: vi.fn(() => Promise.resolve()),
    loadLevel,
  } as never);
  render(<TerminalInput threadId="th" keyOf={key} />);
  return { field: screen.getByLabelText("Terminal input") as HTMLTextAreaElement, user: userEvent.setup() };
};
const shown = () => screen.queryAllByRole("option").map((item) => item.querySelector("code")?.textContent);

describe("path completion follows the shell's folder", () => {
  beforeEach(() => {
    loadLevel.mockClear();
    useConnection.setState({ offline: false, serviceDown: false });
  });
  afterEach(() => {
    for (const key of ["th:main", "th:two"]) clearShellFolder(key);
  });

  it("starts from the worktree root until the shell reports a folder", async () => {
    const { field, user } = setup("th:main");
    await user.type(field, "cat ");
    await user.keyboard("{Tab}");
    expect(shown()).toEqual(expect.arrayContaining(["README.md", "src/"]));
    expect(loadLevel).not.toHaveBeenCalled();
  });

  it("completes relative paths against the reported folder, and follows it when it changes", async () => {
    const { field, user } = setup("th:main");
    act(() => setShellFolder("th:main", `${ROOT}/src`));
    await user.type(field, "cat m");
    expect(shown()).toEqual(["main.tsx"]);
    act(() => setShellFolder("th:main", `${ROOT}/src/lib`));
    await user.clear(field);
    await user.type(field, "cat u");
    expect(shown()).toEqual(["util.ts"]);
  });

  it("reads a typed folder relative to the reported one", async () => {
    const { field, user } = setup("th:main");
    act(() => setShellFolder("th:main", `${ROOT}/src`));
    await user.type(field, "cat lib/");
    expect(shown()).toEqual(["util.ts"]);
  });

  it("completes native Windows folders and files without changing the typed separators", async () => {
    const { field, user } = setup("th:main", "D:\\tree");
    await user.type(field, "cat .\\src\\li");
    expect(shown()).toEqual(["lib\\"]);
    await user.keyboard("{ArrowDown}{Tab}");
    expect(field.value).toBe("cat .\\src\\lib\\");
    await user.keyboard("u{ArrowDown}{Tab}");
    expect(field.value).toBe("cat .\\src\\lib\\util.ts ");
  });

  it("keeps new typing ahead of a delayed folder completion frame", async () => {
    const { field, user } = setup("th:main");
    await user.type(field, "cat src/li");
    vi.useFakeTimers({ toFake: ["requestAnimationFrame", "cancelAnimationFrame"] });
    try {
      await user.keyboard("{ArrowDown}{Tab}u");
      expect(field.value).toBe("cat src/lib/u");
      act(() => vi.advanceTimersToNextFrame());
      expect(field.selectionStart).toBe(field.value.length);
      await user.keyboard("{ArrowDown}{Tab}");
      expect(field.value).toBe("cat src/lib/util.ts ");
    } finally {
      vi.useRealTimers();
    }
  });

  it("only asks the explorer for relative Windows folders inside the worktree", async () => {
    const { field, user } = setup("th:main", "D:\\tree");
    await user.type(field, "cat ..\\outside\\");
    await user.clear(field);
    await user.type(field, "cat C:/elsewhere/");
    expect(loadLevel).not.toHaveBeenCalled();
    await user.clear(field);
    await user.type(field, "cat src\\new\\");
    expect(loadLevel).toHaveBeenCalledWith("p", "w1", "src/new", { quiet: true });
  });

  it("ignores a folder outside the worktree: nothing outside is listed, the start folder is used", async () => {
    const { field, user } = setup("th:main");
    act(() => setShellFolder("th:main", "/etc"));
    await user.type(field, "cat s");
    expect(shown()).toEqual(["src/"]);
    for (const call of loadLevel.mock.calls) expect(String(call[2])).not.toContain("etc");
  });

  it("keeps each terminal's folder to itself", async () => {
    act(() => setShellFolder("th:two", `${ROOT}/src`));
    const { field, user } = setup("th:main");
    await user.type(field, "cat s");
    expect(shown()).toEqual(["src/"]);
  });

  it("does not touch history or recall: a multi-line command comes back whole", async () => {
    recordCommand("th:main", "echo one\necho two");
    const { user, field } = setup("th:main");
    await user.click(screen.getByRole("button", { name: /History/ }));
    expect(await screen.findByText("echo one ⏎ echo two")).toBeTruthy();
    await user.keyboard("{Enter}");
    expect(field.value).toBe("echo one\necho two");
  });
});

describe("completions as the input frames draw them", () => {
  beforeEach(() => {
    loadLevel.mockClear();
    useConnection.setState({ offline: false, serviceDown: false });
  });
  const details = () => screen.queryAllByRole("option").map((item) => item.querySelector("span")?.textContent);

  it("input-completions: opens a list of the subcommands that fit what is typed, ArrowDown picks one, Tab inserts it and Escape closes the list", async () => {
    const { field, user } = setup("th:main");
    await user.type(field, "git ch");
    expect(screen.getByRole("listbox", { name: "Completions" })).toBeVisible();
    expect(shown()).toEqual(["checkout"]);
    expect(details()).toEqual(["Switch branch or restore files"]);
    expect(screen.getByRole("option")).toHaveAttribute("aria-selected", "false");
    await user.keyboard("{ArrowDown}");
    expect(screen.getByRole("option")).toHaveAttribute("aria-selected", "true");
    await user.keyboard("{Tab}");
    expect(field.value).toBe("git checkout ");
    expect(screen.queryByRole("listbox", { name: "Completions" })).toBeNull();
    await user.clear(field);
    await user.type(field, "git st");
    expect(shown()).toEqual(["status", "stash"]);
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("listbox", { name: "Completions" })).toBeNull();
    expect(field.value).toBe("git st");
  });

  it("input-completions-flag: lists a command's flags with what each does when a dash is typed, and Tab inserts one", async () => {
    const { field, user } = setup("th:main");
    await user.type(field, "ls -");
    expect(shown()).toEqual(["-l", "-a", "-h", "-R", "-t"]);
    expect(details()).toEqual(["Long format", "Include hidden files", "Readable sizes", "Recurse", "Newest first"]);
    await user.keyboard("{Tab}");
    expect(field.value).toBe("ls -l ");
  });

  it("input-completions-path: completes names from the worktree's folder, a folder ending in a slash, and says File or Folder on each row", async () => {
    const { field, user } = setup("th:main");
    await user.type(field, "cat src/");
    expect(shown()).toEqual(["main.tsx", "lib/"]);
    expect(details()).toEqual(["File", "Folder"]);
    await user.keyboard("{ArrowDown}{Tab}");
    expect(field.value).toBe("cat src/main.tsx ");
  });
});
