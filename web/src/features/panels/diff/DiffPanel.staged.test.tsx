import { cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api, ApiFailure } from "../../../api/client";
import { pullsApi } from "../../../api/pulls";
import type { FileDiff } from "../../../api/types";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { defaultPrefs, useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import * as panelsApi from "../api";
import { DiffPanel } from "./DiffPanel";

const HEADER = "diff --git a/auth/redirect.ts b/auth/redirect.ts\nindex 1111111..2222222 100644\n--- a/auth/redirect.ts\n+++ b/auth/redirect.ts\n";
const HUNK_1 = "@@ -14,3 +14,4 @@ after(req)\n export function after(req) {\n-  return \"/home\"\n+  const next = req.query.next\n+  return inside(next) ? next : \"/\"\n }\n";
const HUNK_2 = "@@ -30,2 +31,2 @@ inside(path)\n export function inside(path) {\n-  return path.startsWith(\"/\")\n+  return path.startsWith(\"/\") && !path.startsWith(\"//\")\n }\n";
const WORKTREE_FILE: FileDiff = { path: "auth/redirect.ts", status: "modified", additions: 3, deletions: 2, patch: HEADER + HUNK_1 + HUNK_2, hunk_staging: ["staged", "none"] };
const STAGED_FILE: FileDiff = { path: "auth/redirect.ts", status: "modified", additions: 2, deletions: 1, patch: HEADER + HUNK_1, hunk_staging: ["staged"] };
const STAGED_TWO_HUNKS: FileDiff = { path: "auth/redirect.ts", status: "modified", additions: 3, deletions: 2, patch: HEADER + HUNK_1 + HUNK_2, hunk_staging: ["staged", "staged"] };
const DISK = `${"// filler\n".repeat(13)}export function after(req) {\n  const next = req.query.next\n  return inside(next) ? next : "/"\n}\n`;

const READY = { timeout: 3000 } as const;
const awaitPatch = () => screen.findByRole("group", { name: "Patch" }, READY);

function setup(options: { width?: number; worktreeFiles?: FileDiff[]; stagedFiles?: FileDiff[] } = {}) {
  const diff = vi.spyOn(api, "diff").mockImplementation(async (_threadId, _signal, scope) =>
    scope === "staged" ? (options.stagedFiles ?? [STAGED_FILE]) : (options.worktreeFiles ?? [WORKTREE_FILE]),
  );
  vi.spyOn(api, "checkpoints").mockResolvedValue([]);
  vi.spyOn(api, "commits").mockResolvedValue([]);
  vi.spyOn(api, "jjStatus").mockResolvedValue(null);
  vi.spyOn(api, "branches").mockResolvedValue([{ name: "fix/login", current: true, remote: false }]);
  vi.spyOn(pullsApi, "linked").mockResolvedValue([]);
  vi.spyOn(api, "resolveThreadPath").mockResolvedValue({ cwd: "/repo", checkout_path: "auth/redirect.ts", repository_path: "auth/redirect.ts" });
  const read = vi.spyOn(panelsApi, "readThreadFile").mockResolvedValue({ path: "auth/redirect.ts", content: DISK, revision: "r1", size: DISK.length, binary: false, truncated: false, max_bytes: 1048576, read_only: false });
  const save = vi.spyOn(panelsApi, "saveThreadFile").mockResolvedValue({ revision: "r2" } as never);
  const unstage = vi.spyOn(panelsApi, "unstageThreadHunk").mockResolvedValue(undefined);
  useWorkspace.setState({ threads: { t: { id: "t", project_id: "p", cwd: "/repo", active_run: null, worktree: { path: "/repo", branch: "fix/login", base: "main" } } as never } });
  if (options.width) {
    vi.spyOn(HTMLElement.prototype, "getBoundingClientRect").mockImplementation(function (this: HTMLElement) {
      const width = this.classList.contains("x2-pbody") ? options.width! : 0;
      return { width, height: 0, top: 0, left: 0, right: width, bottom: 0, x: 0, y: 0, toJSON: () => ({}) };
    });
  }
  return { diff, read, save, unstage };
}

async function openStaged(user: ReturnType<typeof userEvent.setup>, options: Parameters<typeof setup>[0] = {}) {
  const spies = setup(options);
  render(<DiffPanel threadId="t" />);
  await screen.findByRole("button", { name: "Scope: Working tree" });
  await awaitPatch();
  await user.click(screen.getByRole("button", { name: "Scope: Working tree" }));
  await user.click(await screen.findByRole("menuitem", { name: "Staged" }));
  await screen.findByRole("button", { name: "Scope: Staged" });
  if ((options.stagedFiles ?? [STAGED_FILE]).length > 0) await awaitPatch();
  return spies;
}

beforeEach(() => {
  Element.prototype.scrollIntoView = vi.fn();
  HTMLDialogElement.prototype.showModal ??= function showModal(this: HTMLDialogElement) { this.setAttribute("open", ""); };
  useUi.getState().setPrefs(defaultPrefs);
});

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  useComposerChips.setState({ chips: {}, sent: {} });
});

it("changes-staged: Staged scope reads scope=staged and shows Unstage hunk, Copy hunk, and disabled line edits with tooltip Unstage to edit", async () => {
  const user = userEvent.setup();
  const writeText = vi.fn(async (_text: string) => undefined);
  const prevClipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");
  Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
  try {
    const { diff, save, read } = await openStaged(user);
    expect(diff).toHaveBeenCalledWith("t", expect.any(AbortSignal), "staged");
    const patch = screen.getByRole("group", { name: "Patch" });
    expect(within(patch).queryByRole("button", { name: /^Revert hunk/ })).toBeNull();
    const unstageButton = within(patch).getByRole("button", { name: "Unstage hunk" });
    expect(unstageButton).toBeEnabled();
    const copyButton = within(patch).getByRole("button", { name: "Copy hunk" });
    expect(copyButton).toBeEnabled();

    const headerEdit = within(patch).getByRole("button", { name: "Edit a line" });
    expect(headerEdit).toBeDisabled();
    expect(headerEdit).toHaveAttribute("title", "Unstage to edit");
    expect(headerEdit).toHaveAccessibleDescription("Unstage to edit");

    const linePens = within(patch).getAllByRole("button", { name: "Edit this line" });
    expect(linePens).toHaveLength(4);
    for (const pen of linePens) {
      expect(pen).toBeDisabled();
      expect(pen).toHaveAttribute("title", "Unstage to edit");
      expect(pen).toHaveAccessibleDescription("Unstage to edit");
    }

    // Double-clicking a staged line or clicking disabled edit controls never opens inline edit or writes to disk.
    await user.click(headerEdit);
    await user.click(linePens[1]!);
    await user.dblClick(within(patch).getByText(/const next = req\.query\.next/));
    expect(screen.queryByRole("textbox", { name: /^Edit line/ })).toBeNull();
    expect(save).not.toHaveBeenCalled();
    expect(read).not.toHaveBeenCalled();

    await user.click(copyButton);
    expect(writeText).toHaveBeenCalledWith(HUNK_1.trimEnd());
    await waitFor(() => expect(useUi.getState().toasts.at(-1)?.text).toBe("Hunk copied"));
  } finally {
    if (prevClipboard) Object.defineProperty(navigator, "clipboard", prevClipboard);
    else Object.defineProperty(navigator, "clipboard", { value: undefined, configurable: true });
  }
});

it("changes-staged: clicking Unstage hunk posts the single-hunk patch, toasts, and refreshes the staged diff", async () => {
  const user = userEvent.setup();
  const { diff, unstage } = await openStaged(user, { stagedFiles: [STAGED_TWO_HUNKS] });
  const headers = Array.from(screen.getByRole("group", { name: "Patch" }).querySelectorAll<HTMLElement>(".pd-hh"));
  expect(headers).toHaveLength(2);

  diff.mockImplementation(async (_threadId, _signal, scope) =>
    scope === "staged" ? [{ ...STAGED_FILE, patch: HEADER + HUNK_2 }] : [WORKTREE_FILE],
  );
  await user.click(within(headers[0]!).getByRole("button", { name: "Unstage hunk" }));

  await waitFor(() =>
    expect(unstage).toHaveBeenCalledWith("t", {
      path: "auth/redirect.ts",
      patch: `${HEADER}${HUNK_1}`,
    }),
  );
  await waitFor(() => expect(useUi.getState().toasts.at(-1)?.text).toBe("Hunk unstaged"));
  await waitFor(() => expect(screen.getByRole("group", { name: "Patch" }).querySelectorAll(".pd-hh")).toHaveLength(1));
  expect(screen.queryByText(/const next = req\.query\.next/)).toBeNull();
  expect(screen.getByText(/!path\.startsWith/)).toBeInTheDocument();
});

it("changes-staged: sends repo_id when unstaging a hunk from a non-primary repository", async () => {
  const user = userEvent.setup();
  const secondary: FileDiff = { ...STAGED_FILE, repo_id: "planner" } as FileDiff;
  const { unstage } = await openStaged(user, { stagedFiles: [secondary], worktreeFiles: [secondary] });
  await user.click(screen.getByRole("button", { name: "Unstage hunk" }));
  await waitFor(() =>
    expect(unstage).toHaveBeenCalledWith("t", {
      path: "auth/redirect.ts",
      patch: `${HEADER}${HUNK_1}`,
      repo_id: "planner",
    }),
  );
});

it("changes-staged: shows an error notice with Refresh diff when unstaging fails", async () => {
  const user = userEvent.setup();
  const { unstage, diff } = await openStaged(user);
  unstage.mockRejectedValueOnce(new ApiFailure("git_error", "Patch does not apply.", 409));
  await user.click(screen.getByRole("button", { name: "Unstage hunk" }));
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Couldn’t unstage the hunk. Patch does not apply. Nothing was changed.");
  const callsBefore = diff.mock.calls.length;
  await user.click(within(alert).getByRole("button", { name: "Refresh diff" }));
  await waitFor(() => expect(diff.mock.calls.length).toBeGreaterThan(callsBefore));
});

it("changes-staged: in a narrow panel folds hunk actions into More with Unstage hunk, disabled Edit a line, and Copy hunk", async () => {
  const user = userEvent.setup();
  await openStaged(user, { width: 320 });
  expect(screen.queryByRole("button", { name: "Unstage hunk" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Hunk actions" }));
  const menu = await screen.findByRole("menu", { name: "Hunk actions" });
  const items = within(menu).getAllByRole("menuitem");
  expect(items.map((item) => item.textContent)).toEqual(["Unstage hunk", "Edit a line…", "Copy hunk"]);
  expect(items[0]).toBeEnabled();
  expect(items[1]).toBeDisabled();
  expect(items[1]).toHaveAttribute("title", "Unstage to edit");
  expect(items[2]).toBeEnabled();
});

it("changes-staged: with Ignore whitespace on, disables Unstage hunk with a tip and keeps line edit disabled with Unstage to edit", async () => {
  const user = userEvent.setup();
  await openStaged(user);
  await user.click(screen.getByRole("button", { name: "View options" }));
  await user.click(await screen.findByRole("menuitemcheckbox", { name: "Ignore whitespace" }));
  await user.keyboard("{Escape}");
  const unstageButton = screen.getByRole("button", { name: "Unstage hunk" });
  expect(unstageButton).toBeDisabled();
  expect(unstageButton).toHaveAttribute("title", "Turn off Ignore whitespace to unstage");
  for (const pen of screen.getAllByRole("button", { name: "Edit this line" })) {
    expect(pen).toBeDisabled();
    expect(pen).toHaveAttribute("title", "Unstage to edit");
  }
});

it("changes-staged: an empty Staged scope says Nothing is staged and offers Working tree", async () => {
  const user = userEvent.setup();
  await openStaged(user, { stagedFiles: [] });
  expect(await screen.findByText("No changes in Staged.")).toBeInTheDocument();
  expect(screen.getByText("Nothing is staged.")).toBeInTheDocument();
  await user.click(screen.getByRole("button", { name: "Show Working tree changes" }));
  await screen.findByRole("button", { name: "Scope: Working tree" });
});

it("changes-staged: closes an open Working tree line editor when switching to Staged scope", async () => {
  const user = userEvent.setup();
  const { save } = setup();
  render(<DiffPanel threadId="t" />);
  await screen.findByRole("button", { name: "Scope: Working tree" });
  await awaitPatch();
  await user.click(screen.getAllByRole("button", { name: "Edit this line" })[1]!);
  await screen.findByRole("textbox", { name: "Edit line 32" });

  await user.click(screen.getByRole("button", { name: "Scope: Working tree" }));
  await user.click(await screen.findByRole("menuitem", { name: "Staged" }));
  await screen.findByRole("button", { name: "Scope: Staged" });
  await awaitPatch();
  expect(screen.queryByRole("textbox", { name: "Edit line 32" })).toBeNull();
  expect(save).not.toHaveBeenCalled();
});

it("changes-staged: offers Unstage hunk, disabled Edit a line, and Copy hunk on staged hunks without a trailing newline", async () => {
  const user = userEvent.setup();
  const noNewlineHunk = "@@ -1 +1 @@\n-old\n\\ No newline at end of file\n+new\n\\ No newline at end of file\n";
  const noNewlineFile: FileDiff = { path: "auth/redirect.ts", status: "modified", additions: 1, deletions: 1, patch: HEADER + noNewlineHunk, hunk_staging: ["staged"] };
  const { unstage } = await openStaged(user, { stagedFiles: [noNewlineFile] });

  const unstageButton = screen.getByRole("button", { name: "Unstage hunk" });
  expect(unstageButton).toBeEnabled();
  const editHeader = screen.getByRole("button", { name: "Edit a line" });
  expect(editHeader).toBeDisabled();
  expect(editHeader).toHaveAttribute("title", "Unstage to edit");
  expect(screen.getByRole("button", { name: "Copy hunk" })).toBeEnabled();

  await user.click(unstageButton);
  await waitFor(() =>
    expect(unstage).toHaveBeenCalledWith("t", {
      path: "auth/redirect.ts",
      patch: `${HEADER}${noNewlineHunk}`,
    }),
  );
});
