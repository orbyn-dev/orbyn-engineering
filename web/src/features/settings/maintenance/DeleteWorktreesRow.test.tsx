import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { CleanupPreview, CleanupReport } from "../../../api/types";
import { installMockFetch } from "../../../test-support";
import { useUi } from "../../../product/state/ui";
import { wire, wireWrites } from "../../../wire.test-support";
import { DeleteWorktreesRow } from "./DeleteWorktrees";

let mock: MockApi;
beforeEach(() => { mock = installMockFetch(); });

type Entry = CleanupPreview["entries"][number];
const entry = (name: string, reason: string, project?: string, eligible = true): Entry =>
  ({ kind: "worktree", path: `/work/${name}`, removed: false, reason, eligible, bytes: 1_000_000,
    ...(project ? { project: { id: `p-${project}`, name: project } } : {}) });
const preview = (entries: Entry[], options: { held?: number; partial?: boolean } = {}): CleanupPreview => ({
  groups: [{ kind: "worktree", count: entries.filter((one) => one.eligible).length, bytes: 2_100_000_000, held: options.held ?? 0, held_in_use: 0 }],
  count: entries.length, bytes: 2_100_000_000, partial: options.partial ?? false, entries,
});
const four = [
  entry("design-shell", "Settled over 7 days ago", "orbyn-engineering"),
  entry("fix-login", "Merged into main", "orbyn-engineering"),
  entry("icon-picker", "Unchanged since it was made", "orbyn-engineering"),
  entry("calendar-feed", "Settled over 14 days ago", "orbyn-planner"),
];
const LINE = "Removes 4 worktrees that match a cleanup rule (2.1 GB) from disk.";
const cleanups = () => wireWrites().filter((call) => call.path.startsWith("/api/storage/cleanup"));

it("words the row from a worktree-only preview", async () => {
  mock.setCleanupPreview(preview(four, { held: 1 }));
  render(<DeleteWorktreesRow />);
  expect(await screen.findByText(`${LINE} 1 more has uncommitted changes and is kept.`)).toBeVisible();
  expect(screen.getByText("Delete settled worktrees")).toBeVisible();
  expect(wire().some((call) => call.method === "GET" && call.path === "/api/storage/cleanup/preview?kinds=worktree")).toBe(true);
});

it("adds the preview's partial notice inline on the row", async () => {
  mock.setCleanupPreview(preview(four, { partial: true }));
  render(<DeleteWorktreesRow />);
  expect(await screen.findByText("Removes 4 worktrees that match a cleanup rule (at least 2.1 GB) from disk; measured only in part.")).toBeVisible();
});

it("opens the dialog with the worktrees grouped under their project, each with its reason", async () => {
  mock.setCleanupPreview(preview([...four, entry("loose", "Merged into main")]));
  render(<DeleteWorktreesRow />);
  await userEvent.click(await screen.findByRole("button", { name: "Delete…" }));
  const dialog = await screen.findByRole("dialog");
  expect(within(dialog).getByRole("heading", { name: "Delete 5 worktrees?" })).toBeVisible();
  const lines = within(dialog).getAllByText(/./, { selector: ".set-dlg-kv, .set-dlg-kv *" }).map((node) => node.textContent);
  expect(lines.indexOf("orbyn-engineering")).toBeLessThan(lines.indexOf("design-shell"));
  expect(lines.indexOf("icon-picker")).toBeLessThan(lines.indexOf("orbyn-planner"));
  expect(lines.indexOf("orbyn-planner")).toBeLessThan(lines.indexOf("calendar-feed"));
  // A worktree with no project is listed last, under no heading.
  expect(lines.indexOf("calendar-feed")).toBeLessThan(lines.indexOf("loose"));
  expect(within(within(dialog).getByText("fix-login").parentElement!).getByText("Merged into main")).toBeVisible();
});

it("deletes only the worktrees: the cleanup request names the worktree kind alone, then the row is read again (once on mount, once on open, once after)", async () => {
  mock.setCleanupPreview(preview(four));
  render(<DeleteWorktreesRow />);
  await userEvent.click(await screen.findByRole("button", { name: "Delete…" }));
  mock.setCleanupPreview(preview([]));
  await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Delete 4 worktrees" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(cleanups()).toEqual([{ method: "POST", path: "/api/storage/cleanup", body: { kinds: ["worktree"] } }]);
  await waitFor(() => expect(screen.getByText("No settled worktrees to delete.")).toBeVisible());
  expect(screen.getByRole("button", { name: "Delete…" })).toBeDisabled();
  expect(wire().filter((call) => call.path === "/api/storage/cleanup/preview?kinds=worktree")).toHaveLength(3);
});

it("does nothing on Cancel", async () => {
  mock.setCleanupPreview(preview(four));
  render(<DeleteWorktreesRow />);
  await userEvent.click(await screen.findByRole("button", { name: "Delete…" }));
  await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Cancel" }));
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(cleanups()).toEqual([]);
  expect(screen.getByText(LINE)).toBeVisible();
});

it("shows the error as Maintenance does when the cleanup fails", async () => {
  mock.setCleanupPreview(preview(four));
  mock.fail("/api/storage/cleanup", 1, 500, "internal", "Disk is read only.", "POST");
  render(<DeleteWorktreesRow />);
  await userEvent.click(await screen.findByRole("button", { name: "Delete…" }));
  await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Delete 4 worktrees" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Disk is read only.");
  expect(screen.getByText(LINE)).toBeVisible();
});

it("keeps the row visible with a disabled Delete button when no worktree matches a rule", async () => {
  mock.setCleanupPreview(preview([entry("dirty", "Merged into main", "orbyn-engineering", false)], { held: 1 }));
  render(<DeleteWorktreesRow />);
  await waitFor(() => expect(wire().some((call) => call.path === "/api/storage/cleanup/preview?kinds=worktree")).toBe(true));
  expect(screen.getByText("Delete settled worktrees")).toBeVisible();
  expect(screen.getByText("No settled worktrees to delete.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Delete…" })).toBeDisabled();
});

const previewReads = () => wire().filter((call) => call.path === "/api/storage/cleanup/preview?kinds=worktree");

it("reads the preview again when a rules save changes the preferences revision", async () => {
  mock.setCleanupPreview(preview(four));
  render(<DeleteWorktreesRow />);
  expect(await screen.findByText(LINE)).toBeVisible();
  expect(previewReads()).toHaveLength(1);
  mock.setCleanupPreview(preview(four.slice(0, 2)));
  act(() => useUi.getState().bumpPreferencesRevision());
  expect(await screen.findByText("Removes 2 worktrees that match a cleanup rule (2.1 GB) from disk.")).toBeVisible();
  expect(previewReads()).toHaveLength(2);
});

it("reads the preview fresh when the dialog opens and lists the fresh entries", async () => {
  mock.setCleanupPreview(preview(four));
  render(<DeleteWorktreesRow />);
  const open = await screen.findByRole("button", { name: "Delete…" });
  mock.setCleanupPreview(preview(four.slice(0, 1)));
  await userEvent.click(open);
  const dialog = await screen.findByRole("dialog");
  expect(within(dialog).getByRole("heading", { name: "Delete 1 worktree?" })).toBeVisible();
  expect(within(dialog).queryByText("fix-login")).toBeNull();
  expect(previewReads().length).toBeGreaterThanOrEqual(2);
});

it("opens the dialog on a retry that succeeds after a failed opening read, and drops the stale error", async () => {
  mock.setCleanupPreview(preview(four));
  render(<DeleteWorktreesRow />);
  const open = await screen.findByRole("button", { name: "Delete…" });
  mock.fail("/api/storage/cleanup/preview", 1, 500, "internal", "Preview unavailable.", "GET");
  await userEvent.click(open);
  expect(await screen.findByRole("alert")).toHaveTextContent("Preview unavailable.");
  expect(screen.queryByRole("dialog")).toBeNull();
  mock.setCleanupPreview(preview(four.slice(0, 1)));
  await userEvent.click(screen.getByRole("button", { name: "Delete…" }));
  const dialog = await screen.findByRole("dialog");
  expect(within(dialog).getByRole("heading", { name: "Delete 1 worktree?" })).toBeVisible();
  expect(screen.queryByText("Preview unavailable.")).toBeNull();
});

it("shows the failure and a Retry when the first preview read fails, and the row once Retry succeeds", async () => {
  mock.setCleanupPreview(preview(four));
  mock.fail("/api/storage/cleanup/preview", 1, 500, "internal", "Preview unavailable.", "GET");
  render(<DeleteWorktreesRow />);
  expect(await screen.findByRole("alert")).toHaveTextContent("Preview unavailable.");
  expect(screen.getByText("Delete settled worktrees")).toBeVisible();
  expect(screen.getByRole("button", { name: "Delete…" })).toBeDisabled();
  await userEvent.click(within(screen.getByRole("alert")).getByRole("button", { name: "Retry" }));
  expect(await screen.findByText(LINE)).toBeVisible();
  expect(screen.queryByRole("alert")).toBeNull();
});

it("shows the disabled empty state after a successful preview with no eligible worktree", async () => {
  mock.setCleanupPreview(preview([]));
  render(<DeleteWorktreesRow />);
  await waitFor(() => expect(previewReads()).toHaveLength(1));
  expect(await screen.findByText("No settled worktrees to delete.")).toBeVisible();
  expect(screen.getByRole("button", { name: "Delete…" })).toBeDisabled();
  expect(screen.queryByRole("alert")).toBeNull();
});

type RunEntry = CleanupReport["entries"][number];
const failedRun = (name: string, reason: string): RunEntry => ({ kind: "worktree", path: `/work/${name}`, removed: false, reason, eligible: true });
const doneRun = (name: string): RunEntry => ({ kind: "worktree", path: `/work/${name}`, removed: true, reason: "Merged into main", eligible: true });
const runDelete = async () => {
  await userEvent.click(await screen.findByRole("button", { name: "Delete…" }));
  await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: /^Delete \d+ worktrees?$/ }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
};

it("says which worktree could not be removed when the run reports a failure", async () => {
  mock.setCleanupPreview(preview(four));
  mock.setCleanupRun([doneRun("fix-login"), failedRun("design-shell", "Permission denied")]);
  render(<DeleteWorktreesRow />);
  await runDelete();
  expect(await screen.findByRole("alert")).toHaveTextContent("1 worktree could not be removed: design-shell (Permission denied)");
});

it("shows no alert when every worktree was removed", async () => {
  mock.setCleanupPreview(preview(four));
  mock.setCleanupRun(["design-shell", "fix-login", "icon-picker", "calendar-feed"].map(doneRun));
  render(<DeleteWorktreesRow />);
  await runDelete();
  await waitFor(() => expect(previewReads()).toHaveLength(3));
  expect(screen.queryByRole("alert")).toBeNull();
});

it("names the first three failures and counts the rest", async () => {
  mock.setCleanupPreview(preview(four));
  mock.setCleanupRun(["a", "b", "c", "d", "e"].map((name) => failedRun(name, "Permission denied")));
  render(<DeleteWorktreesRow />);
  await runDelete();
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("5 worktrees could not be removed: a (Permission denied), b (Permission denied), c (Permission denied) and 2 more");
  expect(alert).not.toHaveTextContent("d (");
});

it("keeps the dialog mounted and busy through a preview reload while the deletion is pending", async () => {
  mock.setCleanupPreview(preview(four));
  mock.setCleanupRun(four.map((one) => doneRun(one.path.slice("/work/".length))));
  // Hold the cleanup POST until released; every other request goes on to the mock.
  const real = globalThis.fetch;
  let release!: () => void;
  const gate = new Promise<void>((resolve) => { release = resolve; });
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    if (input.startsWith("/api/storage/cleanup") && !input.includes("preview") && init?.method === "POST") await gate;
    return real(input, init);
  }));
  render(<DeleteWorktreesRow />);
  await userEvent.click(await screen.findByRole("button", { name: "Delete…" }));
  await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Delete 4 worktrees" }));
  await waitFor(() => expect(cleanups()).toHaveLength(1));
  // A settings save resolves: the preview is read again while the deletion is still pending.
  const reads = previewReads().length;
  act(() => useUi.getState().bumpPreferencesRevision());
  await waitFor(() => expect(previewReads().length).toBeGreaterThan(reads));
  await act(async () => {
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
  });
  expect(screen.getAllByRole("dialog")).toHaveLength(1);
  const dialog = screen.getByRole("dialog");
  expect(within(dialog).getByRole("button", { name: "Cancel" })).toBeDisabled();
  expect(within(dialog).getByRole("button", { name: "Delete 4 worktrees" })).toBeDisabled();
  expect(cleanups()).toHaveLength(1);
  release();
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(cleanups()).toHaveLength(1);
});

it("keeps a failed cleanup's alert visible when the preview reloaded empty while it ran", async () => {
  mock.setCleanupPreview(preview(four));
  mock.fail("/api/storage/cleanup", 1, 500, "internal", "Disk is read only.", "POST");
  const real = globalThis.fetch;
  let release!: () => void;
  const gate = new Promise<void>((resolve) => { release = resolve; });
  vi.stubGlobal("fetch", vi.fn(async (input: string, init?: RequestInit) => {
    if (input.startsWith("/api/storage/cleanup") && !input.includes("preview") && init?.method === "POST") await gate;
    return real(input, init);
  }));
  render(<DeleteWorktreesRow />);
  await userEvent.click(await screen.findByRole("button", { name: "Delete…" }));
  await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Delete 4 worktrees" }));
  await waitFor(() => expect(cleanups()).toHaveLength(1));
  // A rules save leaves nothing eligible while the deletion is still pending, then the deletion fails.
  mock.setCleanupPreview(preview([]));
  act(() => useUi.getState().bumpPreferencesRevision());
  await waitFor(() => expect(screen.getByText("No settled worktrees to delete.")).toBeVisible());
  release();
  expect(await screen.findByRole("alert")).toHaveTextContent("Disk is read only.");
});
