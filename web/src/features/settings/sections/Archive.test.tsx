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
  const format = vi.spyOn(Date.prototype, "toLocaleDateString");
  const user = userEvent.setup();
  render(<ArchiveSection />);
  const alert = await screen.findByRole("alert");
  expect(alert).toHaveTextContent("Something went wrong.");
  await user.click(within(alert).getByRole("button", { name: "Retry" }));
  expect(await screen.findByText("Review configuration")).toBeVisible();
  expect(format).toHaveBeenCalledWith([], { day: "numeric", month: "short" });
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
