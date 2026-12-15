import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";
import type { CleanupPreview } from "../../../api/types";
import * as panels from "../../panels";
import { DeleteWorktreesDialog, deleteWorktreesLine } from "./DeleteWorktrees";

const entry = (name: string, reason: string, eligible = true, bytes = 1_000_000) =>
  ({ kind: "worktree", path: `/work/${name}`, removed: false, reason, eligible, bytes: BigInt(bytes) });
const preview = (entries: ReturnType<typeof entry>[], held = 0, partial = false, inUse = 0): CleanupPreview => ({
  groups: [{ kind: "worktree", count: BigInt(entries.filter((one) => one.eligible).length), bytes: BigInt(2_100_000_000), held: BigInt(held), held_in_use: BigInt(inUse) }],
  count: BigInt(entries.length), bytes: BigInt(2_100_000_000), partial, entries,
} as unknown as CleanupPreview);

const three = [
  entry("design-shell", "Settled over 7 days ago"),
  entry("fix-login", "Merged into main"),
  entry("icon-picker", "Unchanged since it was made"),
];

const open = (data: CleanupPreview, onConfirm = vi.fn(async () => undefined)) => {
  render(<DeleteWorktreesDialog preview={data} onConfirm={onConfirm} onClose={() => undefined} />);
  return { dialog: screen.getByRole("dialog"), onConfirm };
};

it("counts the worktrees in the title and on the red button, with Cancel focused", () => {
  const { dialog } = open(preview(three, 1));
  expect(within(dialog).getByRole("heading", { name: "Delete 3 worktrees?" })).toBeVisible();
  expect(within(dialog).getByText("They are removed from disk. This can’t be undone.")).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Delete 3 worktrees" })).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Cancel" })).toHaveFocus();
});

it("names the rule that matched beside each worktree", () => {
  const { dialog } = open(preview(three));
  for (const [name, reason] of three.map((one) => [one.path.slice("/work/".length), one.reason] as const)) {
    const row = within(dialog).getByText(name).parentElement!;
    expect(within(row).getByText(reason)).toBeVisible();
  }
});

it("leaves out an entry the run would not remove, and counts only the rest", () => {
  const { dialog } = open(preview([...three, entry("dirty", "Merged into main", false)], 1));
  expect(within(dialog).queryByText("dirty")).toBeNull();
  expect(within(dialog).getByRole("heading", { name: "Delete 3 worktrees?" })).toBeVisible();
  expect(within(dialog).getByText("Kept: 1 with uncommitted changes")).toBeVisible();
});

it("keeps the partial notice as part of the reason", () => {
  const { dialog } = open(preview([entry("big", "Merged into main; measured only in part")], 0, true));
  expect(within(dialog).getByText("Merged into main; measured only in part")).toBeVisible();
});

it("says one worktree in the singular", () => {
  const { dialog } = open(preview([entry("only", "Merged into main")]));
  expect(within(dialog).getByRole("heading", { name: "Delete 1 worktree?" })).toBeVisible();
  expect(within(dialog).getByRole("button", { name: "Delete 1 worktree" })).toBeVisible();
});

it("deletes only when the red button is pressed", async () => {
  const user = userEvent.setup();
  const { dialog, onConfirm } = open(preview(three));
  expect(onConfirm).not.toHaveBeenCalled();
  await user.click(within(dialog).getByRole("button", { name: "Delete 3 worktrees" }));
  expect(onConfirm).toHaveBeenCalledTimes(1);
});

it("words the row with the count and size, and what is kept", () => {
  expect(deleteWorktreesLine(preview(three, 1))).toBe("Removes 3 worktrees that match a cleanup rule (2.1 GB) from disk. 1 more has uncommitted changes and is kept.");
  expect(deleteWorktreesLine(preview([entry("only", "Merged into main")]))).toBe("Removes 1 worktree that matches a cleanup rule (2.1 GB) from disk.");
  expect(deleteWorktreesLine(preview(three, 0, true))).toBe("Removes 3 worktrees that match a cleanup rule (at least 2.1 GB) from disk; measured only in part.");
  expect(deleteWorktreesLine(preview([], 0))).toBeNull();
});

it("names why worktrees are kept in one Kept row", () => {
  expect(within(open(preview(three, 3, false, 2)).dialog).getByText("Kept: 1 with uncommitted changes, 2 in use by another thread")).toBeVisible();
});

it("names only the group that applies in the Kept row", () => {
  expect(within(open(preview(three, 2, false, 2)).dialog).getByText("Kept: 2 in use by another thread")).toBeVisible();
});

const base = "Removes 3 worktrees that match a cleanup rule (2.1 GB) from disk.";
it.each([
  [1, 0, "1 more has uncommitted changes and is kept."],
  [3, 0, "3 more have uncommitted changes and are kept."],
  [1, 1, "1 more is in use by another thread and is kept."],
  [3, 3, "3 more are in use by another thread and are kept."],
  [3, 2, "1 more has uncommitted changes and 2 more are in use by another thread; all are kept."],
  [5, 2, "3 more have uncommitted changes and 2 more are in use by another thread; all are kept."],
  [2, 9, "2 more are in use by another thread and are kept."],
])("says why held=%i in_use=%i are kept", (held, inUse, sentence) => {
  expect(deleteWorktreesLine(preview(three, held, false, inUse))).toBe(`${base} ${sentence}`);
});

it("keeps two projects that share a name apart, each with its own worktrees", () => {
  const owned = (name: string, id: string) => ({ ...entry(name, "Merged into main"), project: { id, name: "orbyn" } });
  const { dialog } = open(preview([owned("a-one", "p1"), owned("b-one", "p2"), owned("a-two", "p1")] as ReturnType<typeof entry>[]));
  const headings = within(dialog).getAllByText("orbyn");
  expect(headings).toHaveLength(2);
  const names = (heading: HTMLElement) => {
    const rows: string[] = [];
    for (let row = heading.parentElement!.nextElementSibling; row && row.querySelector("b"); row = row.nextElementSibling) rows.push(row.querySelector("span")!.textContent!);
    return rows;
  };
  expect(names(headings[0]!)).toEqual(["a-one", "a-two"]);
  expect(names(headings[1]!)).toEqual(["b-one"]);
});

it("distinguishes identical worktree names, blocks hidden edits and checks again at confirmation", async () => {
  const first = entry("one/fix", "Merged into main");
  const second = entry("two/fix", "Settled");
  const data = preview([first, second]);
  const blockedNow = vi.fn(() => true);
  const guard = vi.spyOn(panels, "useWorktreeEdits").mockReturnValue({ files: ["/work/one/fix/a.ts"], blockedNow });
  try {
    const confirm = vi.fn(async () => undefined);
    const view = () => <DeleteWorktreesDialog preview={data} onConfirm={confirm} onClose={() => undefined} />;
    const { rerender } = render(view());
    expect(guard).toHaveBeenCalledWith([first.path, second.path]);
    expect(screen.getByText(first.path)).toBeVisible();
    expect(screen.getByText(second.path)).toBeVisible();
    expect(screen.getByRole("alert")).toHaveTextContent("/work/one/fix/a.ts");
    const remove = screen.getByRole("button", { name: "Delete 2 worktrees" });
    expect(remove).toBeDisabled();
    guard.mockReturnValue({ files: [], blockedNow });
    rerender(view());
    expect(remove).toBeEnabled();
    await userEvent.click(remove);
    expect(blockedNow).toHaveBeenCalled();
    expect(confirm).not.toHaveBeenCalled();
  } finally {
    guard.mockRestore();
  }
});
