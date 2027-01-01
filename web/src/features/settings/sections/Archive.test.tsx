import userEvent from "@testing-library/user-event";
import { render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import * as fixtures from "../../../../mock/fixtures";
import { api } from "../../../api/client";
import type { Thread } from "../../../api/types";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { CommandPalette } from "../../workspace";
import { ArchiveSection } from "./ArchiveSection";

afterEach(() => vi.restoreAllMocks());

const [base] = fixtures.threads() as [Thread];
const archived = (id: string, title: string, patch: Partial<Thread> = {}): Thread => ({ ...base, id, title, updated_at: "2026-10-20T09:00:00Z", ...patch });

it("s-archive: lists a removed project's threads under its name with a Removed tag, and Unarchive waits for the project to come back", async () => {
  useWorkspace.setState({ projects: { data: fixtures.projects, error: null, loading: false } });
  vi.spyOn(api, "archivedThreads").mockResolvedValue([
    archived("kept", "Usage cost filters", { project_id: "p-app" }),
    archived("gone", "Compare the license lists", { project_id: "p-removed", project_removed: true, removed_project_name: "orbyn-references" }),
  ]);
  render(<ArchiveSection />);
  const removed = await screen.findByRole("region", { name: "orbyn-references" });
  expect(within(removed).getByText("Removed")).toBeVisible();
  expect(within(removed).getByText("Compare the license lists")).toBeVisible();
  expect(within(removed).getByRole("button", { name: "Unarchive Compare the license lists" })).toBeDisabled();
  expect(within(removed).getByRole("button", { name: "Unarchive Compare the license lists" }).parentElement).toHaveAttribute("title", "Add the project back to unarchive");
  expect(within(removed).getByRole("button", { name: "Delete Compare the license lists" })).toBeEnabled();

  const live = screen.getByRole("region", { name: fixtures.projects[0]?.name ?? "" });
  expect(within(live).queryByText("Removed")).toBeNull();
  expect(within(live).getByRole("button", { name: "Unarchive Usage cost filters" })).toBeEnabled();
});

it("retains an archived chat when restore fails and lets the person try again", async () => {
  useWorkspace.setState({ projects: { data: fixtures.projects, error: null, loading: false } });
  const thread = archived("retry", "Review configuration", { project_id: "p-app" });
  vi.spyOn(api, "archivedThreads").mockResolvedValue([thread]);
  const restore = vi.spyOn(api, "patchThread").mockRejectedValueOnce(new Error("Restore failed")).mockResolvedValueOnce(thread);
  render(<ArchiveSection />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Unarchive Review configuration" }));
  expect(await screen.findByRole("alert")).toHaveTextContent("Something went wrong.");
  expect(screen.getByText(thread.title)).toBeVisible();
  await user.click(screen.getByRole("button", { name: "Unarchive Review configuration" }));
  expect(await screen.findByText("No archived chats")).toBeVisible();
  expect(screen.getByRole("button", { name: "Back to chats" })).toHaveFocus();
  expect(screen.queryByText("Chats you archive from the sidebar appear here.")).toBeNull();
  expect(restore).toHaveBeenCalledTimes(2);
});

it("restores only the selected chat to its project and makes it searchable at the original address", async () => {
  installMockFetch();
  window.location.hash = "#/archive";
  const thread = archived("restore-site", "Inspect invoice dates", { project_id: "p-site" });
  const other = archived("keep-app", thread.title, { project_id: "p-app" });
  const ready = (data: string[]) => ({ data, error: null, loading: false });
  useWorkspace.setState({
    projects: { data: fixtures.projects, error: null, loading: false },
    threads: {},
    threadIds: { "p-site": ready([]), "p-app": ready([]) },
  });
  vi.spyOn(api, "archivedThreads").mockResolvedValue([other, thread]);
  const restore = vi.spyOn(api, "patchThread").mockResolvedValue(thread);
  const user = userEvent.setup();
  const view = render(<ArchiveSection />);
  const site = await screen.findByRole("region", { name: "marketing-site" });
  await user.click(within(site).getByRole("button", { name: "Unarchive Inspect invoice dates" }));
  expect(restore).toHaveBeenCalledWith(thread.id, { archived: false });
  expect(useWorkspace.getState().threadIds["p-site"]?.data).toEqual([thread.id]);
  expect(useWorkspace.getState().threadIds["p-app"]?.data).toEqual([]);
  expect(screen.queryByRole("region", { name: "marketing-site" })).toBeNull();
  expect(screen.getByText(thread.title)).toBeVisible();
  expect(screen.getByRole("button", { name: "Unarchive Inspect invoice dates" })).toHaveFocus();
  expect(window.location.hash).toBe("#/archive");
  view.unmount();
  render(<CommandPalette start="root" onClose={() => undefined} />);
  await user.type(screen.getByRole("combobox"), "invoice dates");
  await user.click(screen.getByRole("option", { name: /Inspect invoice dates marketing-site/ }));
  expect(window.location.hash).toBe("#/threads/restore-site");
});

it("keeps archived threads from projects the sidebar leaves out", async () => {
  const library = { ...fixtures.projects[0]!, id: "p-library", name: "Skills library", library: true };
  useWorkspace.setState({ projects: { data: [...fixtures.projects, library], error: null, loading: false } });
  vi.spyOn(api, "archivedThreads").mockResolvedValue([
    archived("hidden-project-thread", "Library note cleanup", { project_id: "p-library" }),
  ]);
  render(<ArchiveSection />);
  const group = await screen.findByRole("region", { name: "Skills library" });
  expect(within(group).getByText("Library note cleanup")).toBeVisible();
  expect(within(group).getByRole("button", { name: "Unarchive Library note cleanup" })).toBeEnabled();
});

it("offers Retry when the archive cannot be read and uses the client locale for dates", async () => {
  useWorkspace.setState({ projects: { data: fixtures.projects, error: null, loading: false } });
  const thread = archived("load-retry", "Review configuration", { project_id: "p-app" });
  vi.spyOn(api, "archivedThreads").mockRejectedValueOnce(new Error("Load failed")).mockResolvedValueOnce([thread]);
  const formatDate = vi.spyOn(Date.prototype, "toLocaleDateString");
  const formatTime = vi.spyOn(Date.prototype, "toLocaleTimeString");
  const user = userEvent.setup();
  render(<ArchiveSection />);
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Something went wrong.");
  await user.click(within(alert).getByRole("button", { name: "Retry" }));
  expect(await screen.findByText("Review configuration")).toBeVisible();
  expect(formatDate).toHaveBeenCalledWith([], { day: "numeric", month: "short", year: "numeric" });
  expect(formatTime).toHaveBeenCalledWith([], { hour: "2-digit", minute: "2-digit" });
});

it("moves focus to the next row or Back to chats after deleting, ahead of page-title fallback", async () => {
  useWorkspace.setState({ projects: { data: fixtures.projects, error: null, loading: false } });
  const first = archived("del-1", "First archived", { project_id: "p-app", updated_at: "2026-04-02T00:00:00Z" });
  const second = archived("del-2", "Second archived", { project_id: "p-app", updated_at: "2026-04-01T00:00:00Z" });
  vi.spyOn(api, "archivedThreads").mockResolvedValue([first, second]);
  vi.spyOn(api, "deleteThread").mockResolvedValue(undefined);
  const user = userEvent.setup();
  render(<><h1 data-page-title tabIndex={-1}>Settings</h1><ArchiveSection /></>);
  await screen.findByText("First archived");
  await user.click(screen.getByRole("button", { name: "Delete First archived" }));
  await user.click(await screen.findByRole("button", { name: "Delete thread" }));
  await waitFor(() => expect(screen.queryByText("First archived")).toBeNull());
  expect(screen.getByRole("button", { name: "Unarchive Second archived" })).toHaveFocus();
  await user.click(screen.getByRole("button", { name: "Delete Second archived" }));
  await user.click(await screen.findByRole("button", { name: "Delete thread" }));
  expect(await screen.findByRole("button", { name: "Back to chats" })).toHaveFocus();
});

const stamp = (iso: string, seconds = false) => {
  const at = new Date(iso);
  return `${at.toLocaleDateString([], { day: "numeric", month: "short", year: "numeric" })}, ${at.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", ...(seconds ? { second: "2-digit" } : {}) })}`;
};

for (const variant of ["distinct", "same-day", "different-year", "removed-project"] as const) {
  it(`distinguishes archived chats before permanent deletion (${variant})`, async () => {
    const user = userEvent.setup();
    useWorkspace.setState({ projects: { data: fixtures.projects, error: null, loading: false } });
    const project = variant === "removed-project" ? { project_id: "old", project_removed: true, removed_project_name: "Old project" } : { project_id: "p-app" };
    const entries = [
      archived("one", "Review", project),
      archived("two", variant === "distinct" ? "Another task" : "Review", {
        ...project, updated_at: variant === "different-year" ? "2025-10-20T09:00:00Z" : "2026-10-20T09:15:00Z",
      }),
    ];
    vi.spyOn(api, "archivedThreads").mockResolvedValue(entries);
    const remove = vi.spyOn(api, "deleteThread").mockRejectedValue(new Error("No deletion allowed"));
    render(<ArchiveSection />);
    const rows = await screen.findAllByRole("row");
    expect(rows).toHaveLength(2);
    const descriptions: string[] = [];
    const deleteNames: string[] = [];
    for (const row of rows) {
      const button = within(row).getByRole("button", { name: /^Delete / });
      deleteNames.push(button.getAttribute("aria-label") ?? "");
      if (variant !== "distinct") expect(button).not.toHaveAttribute("aria-describedby");
      await user.click(button);
      const dialog = await screen.findByRole("dialog");
      descriptions.push(dialog.textContent ?? "");
      if (variant === "removed-project") expect(within(dialog).getByText("Old project (Removed)")).toBeVisible();
      await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    }
    expect(remove).not.toHaveBeenCalled();
    expect(rows[0]?.textContent).not.toEqual(rows[1]?.textContent);
    expect(descriptions[0]).not.toEqual(descriptions[1]);
    expect(deleteNames[0]).not.toEqual(deleteNames[1]);
    if (variant === "different-year") expect(descriptions.join("\n")).toMatch(/2026[\s\S]*2025/);
  });
}

it("distinguishes same-minute archived chats with seconds and never deletes on Cancel", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({ projects: { data: fixtures.projects, error: null, loading: false } });
  const newer = "2026-10-20T09:00:45Z";
  const older = "2026-10-20T09:00:05Z";
  vi.spyOn(api, "archivedThreads").mockResolvedValue([archived("sec-1", "Review", { project_id: "p-app", updated_at: older }), archived("sec-2", "Review", { project_id: "p-app", updated_at: newer })]);
  const remove = vi.spyOn(api, "deleteThread").mockResolvedValue(undefined);
  render(<ArchiveSection />);
  const rows = await screen.findAllByRole("row");
  expect(rows).toHaveLength(2);
  expect(rows[0]?.textContent).toContain(stamp(newer, true));
  expect(rows[1]?.textContent).toContain(stamp(older, true));
  const dialogTexts: string[] = [];
  for (const row of rows) {
    expect(row.textContent).not.toContain("Entry 1");
    await user.click(within(row).getByRole("button", { name: /^Delete / }));
    const dialog = await screen.findByRole("dialog");
    dialogTexts.push(dialog.textContent ?? "");
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  }
  expect(remove).not.toHaveBeenCalled();
  expect(dialogTexts[0]).toContain(stamp(newer, true));
  expect(dialogTexts[1]).toContain(stamp(older, true));
  expect(dialogTexts[0]).not.toContain("Entry 1");
});

it("disambiguates colliding chats without leaking opaque IDs or parent paths when basenames differ", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({ projects: { data: fixtures.projects, error: null, loading: false } });
  vi.spyOn(api, "archivedThreads").mockResolvedValue([
    archived("opaque-thread-alpha", "Review", { project_id: "opaque-removed-proj", project_removed: true, removed_project_name: "   ", worktree: { path: "/tmp/wt-a", branch: "feat-alpha", base: "main" } }),
    archived("opaque-thread-beta", "Review", { project_id: "opaque-removed-proj", project_removed: true, removed_project_name: undefined, worktree: { path: "/tmp/wt-b", branch: "feat-beta", base: "main" } }),
    archived("cwd-1", "Deploy", { project_id: "p-app", cwd: "/Users/alex/work/billing", worktree: null }),
    archived("cwd-2", "Deploy", { project_id: "p-app", cwd: "/Users/alex/work/invoices", worktree: null }),
    archived("same-base-1", "Audit", { project_id: "p-app", cwd: "/Users/alex/work-a/app", worktree: null }),
    archived("same-base-2", "Audit", { project_id: "p-app", cwd: "/Users/alex/work-b/app", worktree: null }),
  ]);
  const remove = vi.spyOn(api, "deleteThread").mockResolvedValue(undefined);
  render(<ArchiveSection />);
  const removed = await screen.findByRole("region", { name: "Removed project" });
  expect(removed.textContent).not.toContain("opaque-removed-proj");
  expect(removed.textContent).not.toContain("Entry 1");
  const removedRows = within(removed).getAllByRole("row");
  expect(removedRows.map((r) => r.textContent).join("\n")).toMatch(/Branch feat-alpha[\s\S]*Branch feat-beta|Branch feat-beta[\s\S]*Branch feat-alpha/);

  const app = screen.getByRole("region", { name: fixtures.projects[0]?.name ?? "" });
  expect(within(app).getByText("Folder billing")).toBeVisible();
  expect(within(app).getByText("Folder invoices")).toBeVisible();
  expect(app.textContent).not.toContain("/Users/alex/work/");
  expect(within(app).getByText("Folder /Users/alex/work-a/app")).toBeVisible();
  expect(within(app).getByText("Folder /Users/alex/work-b/app")).toBeVisible();
  const unarchiveBtn = within(app).getAllByRole("button", { name: "Unarchive Deploy" })[0]!;
  expect(unarchiveBtn.getAttribute("aria-describedby")?.trim().split(/\s+/)).toHaveLength(2);

  await user.click(within(removedRows[0]!).getByRole("button", { name: /^Delete / }));
  const firstDialog = await screen.findByRole("dialog");
  expect(firstDialog.textContent).toContain("Removed project");
  expect(firstDialog.textContent).not.toContain("opaque-thread-alpha");
  await user.click(within(firstDialog).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(remove).not.toHaveBeenCalled();

  await user.click(within(removedRows[1]!).getByRole("button", { name: /^Delete / }));
  await user.click(within(await screen.findByRole("dialog")).getByRole("button", { name: "Delete thread" }));
  await waitFor(() => expect(remove).toHaveBeenCalledWith("opaque-thread-beta"));
});

it("distinguishes matching chats across active and removed projects and deletes only the confirmed target", async () => {
  const user = userEvent.setup();
  useWorkspace.setState({ projects: { data: fixtures.projects, error: null, loading: false } });
  vi.spyOn(api, "archivedThreads").mockResolvedValue([
    archived("live-review", "Review", { project_id: "p-app" }),
    archived("removed-review", "Review", { project_id: "p-old", project_removed: true, removed_project_name: "Legacy repo" }),
  ]);
  const remove = vi.spyOn(api, "deleteThread").mockResolvedValue(undefined);
  render(<ArchiveSection />);
  const removedBtn = within(await screen.findByRole("region", { name: "Legacy repo" })).getByRole("button", { name: /^Delete / });
  const liveBtn = within(screen.getByRole("region", { name: fixtures.projects[0]?.name ?? "" })).getByRole("button", { name: /^Delete / });
  expect(liveBtn.getAttribute("aria-label")).not.toEqual(removedBtn.getAttribute("aria-label"));
  await user.click(liveBtn);
  const liveText = (await screen.findByRole("dialog")).textContent ?? "";
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  await user.click(removedBtn);
  const removedDialog = await screen.findByRole("dialog");
  expect(removedDialog.textContent).toContain("Legacy repo (Removed)");
  expect(removedDialog.textContent).not.toEqual(liveText);
  await user.click(within(removedDialog).getByRole("button", { name: "Delete thread" }));
  await waitFor(() => expect(remove).toHaveBeenCalledWith("removed-review"));
});
