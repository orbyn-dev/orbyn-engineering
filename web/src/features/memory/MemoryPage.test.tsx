import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MemoryEntry } from "../../generated/MemoryEntry";
import type { MemoryList } from "../../generated/MemoryList";
import { useConnection } from "../../product/state/connection";
import { useUi } from "../../product/state/ui";
import { useWorkspace } from "../../product/state/workspace";
import { Toasts } from "../../product/ui/Toasts";
import { useEscapeClose } from "../../ui/useEscapeClose";
import { auditA11y } from "../crew/shared/a11yAudit.test-support";
import { MemoryPage, MemoryPreview, memoryPreviewRoute, ProjectMemoryPanel, ThreadMemoryButton } from "./index";

const PROJECTS = [
  { id: "p1", name: "orbyn-engineering", path: "/code/orbyn", trusted: true, is_git: true, created_at: "2026-01-01T00:00:00Z", managed: false, scratch: false },
  { id: "p2", name: "orbyn-docs", path: "/code/docs", trusted: true, is_git: true, created_at: "2026-01-02T00:00:00Z", managed: false, scratch: false },
];

function makeEntry(patch: Partial<MemoryEntry> = {}): MemoryEntry {
  return {
    id: "mem-1", title: "Use cargo-remote on Mac", lesson: "Run output/cargo-remote.sh --worktree for Linux test suites.",
    why: "Mac cannot compile Linux targets directly.", scope: "project", project_id: "p1", saved_by: "user",
    status: "approved", created_at: "2026-12-05T10:00:00Z", updated_at: "2026-12-05T10:00:00Z", checked_at: "2026-12-06T09:00:00Z",
    ...patch,
  };
}

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });
}

function installMemoryFetch(initial: MemoryEntry[]) {
  let entries = initial.map((entry) => ({ ...entry }));
  const deleted = new Map<string, MemoryEntry>();
  const calls: { method: string; url: string; body?: unknown }[] = [];

  const fetchMock = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = String(input);
    const method = (init?.method ?? "GET").toUpperCase();
    const body = typeof init?.body === "string" ? (JSON.parse(init.body) as Record<string, unknown>) : undefined;
    calls.push({ method, url, body });

    const parsed = new URL(url, "http://localhost");
    const path = parsed.pathname;

    if (method === "GET" && path === "/api/memory") {
      const scope = parsed.searchParams.get("scope");
      const projectId = parsed.searchParams.get("project_id");
      const q = parsed.searchParams.get("q")?.trim().toLowerCase() ?? "";
      const filtered = entries.filter((entry) => {
        if (scope && entry.scope !== scope) return false;
        if (projectId && entry.project_id !== projectId) return false;
        if (q && !`${entry.title} ${entry.lesson} ${entry.why}`.toLowerCase().includes(q)) return false;
        return true;
      });
      const list: MemoryList = { entries: filtered, pending_count: entries.filter((entry) => entry.status === "pending").length, total_count: entries.length, mcp_running: true };
      return jsonResponse(list);
    }

    if (method === "POST" && path === "/api/memory") {
      const created = makeEntry({
        id: `mem-new-${entries.length + 1}`, title: String(body?.title ?? ""), lesson: String(body?.lesson ?? ""),
        why: typeof body?.why === "string" ? body.why : "", scope: (body?.scope as MemoryEntry["scope"]) ?? "personal",
        project_id: typeof body?.project_id === "string" ? body.project_id : null,
        saved_by: typeof body?.saved_by === "string" ? body.saved_by : "user", status: "approved", checked_at: null,
      });
      entries = [created, ...entries];
      return jsonResponse(created, 201);
    }

    const approveMatch = /^\/api\/memory\/([^/]+)\/approve$/.exec(path);
    if (method === "POST" && approveMatch?.[1]) {
      const id = decodeURIComponent(approveMatch[1]);
      entries = entries.map((entry) => (entry.id === id ? { ...entry, status: "approved" as const } : entry));
      const updated = entries.find((entry) => entry.id === id);
      return updated ? jsonResponse(updated) : jsonResponse({ code: "not_found", message: "missing" }, 404);
    }

    const restoreMatch = /^\/api\/memory\/([^/]+)\/restore$/.exec(path);
    if (method === "POST" && restoreMatch?.[1]) {
      const id = decodeURIComponent(restoreMatch[1]);
      const found = deleted.get(id);
      if (!found) return jsonResponse({ code: "gone", message: "expired" }, 410);
      deleted.delete(id);
      entries = [found, ...entries];
      return jsonResponse(found);
    }

    const itemMatch = /^\/api\/memory\/([^/]+)$/.exec(path);
    if (itemMatch?.[1]) {
      const id = decodeURIComponent(itemMatch[1]);
      if (method === "PATCH") {
        entries = entries.map((entry) => entry.id === id ? {
          ...entry,
          ...(typeof body?.title === "string" ? { title: body.title } : {}),
          ...(typeof body?.lesson === "string" ? { lesson: body.lesson } : {}),
          ...(typeof body?.why === "string" ? { why: body.why } : {}),
        } : entry);
        const updated = entries.find((entry) => entry.id === id);
        return updated ? jsonResponse(updated) : jsonResponse({ code: "not_found", message: "missing" }, 404);
      }
      if (method === "DELETE") {
        const target = entries.find((entry) => entry.id === id);
        if (!target) return jsonResponse({ code: "not_found", message: "missing" }, 404);
        if (target.status !== "pending") deleted.set(id, target);
        entries = entries.filter((entry) => entry.id !== id);
        return new Response(null, { status: 204 });
      }
    }

    return jsonResponse({ code: "not_found", message: "No such route." }, 404);
  });

  vi.stubGlobal("fetch", fetchMock);
  return { calls, fetchMock };
}

beforeEach(() => {
  window.history.replaceState(null, "", "#/memory");
  useWorkspace.setState({ projects: { data: PROJECTS, error: null, loading: false } });
  useConnection.setState({ offline: false, serviceDown: false });
  useUi.setState({ toasts: [], panelOpen: false, panelTab: null });
});

afterEach(() => {
  vi.restoreAllMocks();
});

describe("MemoryPage", () => {
  it("lists memories and filters by scope and search without an inline MCP block", async () => {
    const user = userEvent.setup();
    const sample = [
      makeEntry({ id: "m1", title: "Project rule", scope: "project", project_id: "p1", status: "approved" }),
      makeEntry({ id: "m2", title: "Personal style", lesson: "Keep diffs minimal", scope: "personal", project_id: null, saved_by: "claude", status: "stale" }),
    ];
    const { calls } = installMemoryFetch(sample);

    const { container } = render(<MemoryPage />);
    expect(await screen.findByText("Project rule")).toBeVisible();
    expect(await screen.findByText("Personal style")).toBeVisible();
    expect(screen.getByText("2 memories")).toBeVisible();
    expect(screen.queryByText("orbyn-memory")).toBeNull();
    expect(auditA11y(container)).toEqual([]);

    await user.click(screen.getByRole("radio", { name: "Personal" }));
    await waitFor(() => expect(screen.queryByText("Project rule")).toBeNull());
    expect(await screen.findByText("Personal style")).toBeVisible();

    await user.click(screen.getByRole("radio", { name: "All" }));
    await screen.findByText("Project rule");

    await user.type(screen.getByRole("searchbox", { name: "Search memory" }), "minimal");
    await waitFor(() => expect(screen.queryByText("Project rule")).toBeNull());
    expect(await screen.findByText("Personal style")).toBeVisible();
    expect(calls.some((call) => call.url.includes("q=minimal"))).toBe(true);
  });

  it("opens a project link in that project and never loads a substitute", async () => {
    window.history.replaceState(null, "", "#/memory?project=p2");
    const { calls } = installMemoryFetch([
      makeEntry({ id: "m1", title: "First project", scope: "project", project_id: "p1" }),
      makeEntry({ id: "m2", title: "Linked project", scope: "project", project_id: "p2" }),
    ]);
    const view = render(<MemoryPage />);
    expect(await screen.findByText("Linked project")).toBeVisible();
    expect(screen.queryByText("First project")).toBeNull();
    expect(calls[0]?.url).toContain("project_id=p2");
    view.unmount();
    window.history.replaceState(null, "", "#/memory?project=missing");
    calls.length = 0;
    render(<MemoryPage />);
    expect(await screen.findByText("Project unavailable")).toBeVisible();
    expect(calls).toHaveLength(0);
  });

  it("recovers from Project unavailable when clicking All memories while mounted", async () => {
    const user = userEvent.setup();
    window.history.replaceState(null, "", "#/memory?project=missing-id");
    const { calls } = installMemoryFetch([
      makeEntry({ id: "m1", title: "Project A memory", scope: "project", project_id: "p1" }),
      makeEntry({ id: "m2", title: "Personal memory", scope: "personal", project_id: null }),
    ]);

    render(<MemoryPage />);
    expect(await screen.findByText("Project unavailable")).toBeVisible();
    expect(calls).toHaveLength(0);

    await user.click(screen.getByRole("link", { name: "All memories" }));
    expect(window.location.hash).toBe("#/memory");
    expect(await screen.findByText("Project A memory")).toBeVisible();
    expect(await screen.findByText("Personal memory")).toBeVisible();
    expect(screen.getByRole("radio", { name: "All" })).toBeChecked();
    expect(calls.some((call) => call.url === "/api/memory")).toBe(true);

    // Switching to "This project" after recovery uses an available project instead of stale missing-id.
    await user.click(screen.getByRole("radio", { name: "This project" }));
    expect(await screen.findByText("Project A memory")).toBeVisible();
    expect(screen.queryByText("Project unavailable")).toBeNull();
  });

  it("syncs scope, selected project, and selection across route projectId changes while mounted", async () => {
    const user = userEvent.setup();
    window.history.replaceState(null, "", "#/memory?project=p1");
    const { calls } = installMemoryFetch([
      makeEntry({ id: "m1", title: "Alpha rule", scope: "project", project_id: "p1" }),
      makeEntry({ id: "m2", title: "Beta rule", scope: "project", project_id: "p2" }),
      makeEntry({ id: "m3", title: "Personal rule", scope: "personal", project_id: null }),
    ]);

    render(<MemoryPage />);
    expect(await screen.findByText("Alpha rule")).toBeVisible();
    expect(screen.queryByText("Beta rule")).toBeNull();
    expect(screen.getByRole("radio", { name: "This project" })).toBeChecked();

    // Open a detail drawer on project p1.
    await user.click(screen.getByRole("button", { name: /Alpha rule/ }));
    expect(await screen.findByRole("complementary", { name: "Alpha rule" })).toBeVisible();

    // Navigate to #/memory?project=p2 while mounted (e.g. browser Back/Forward).
    act(() => {
      window.location.hash = "#/memory?project=p2";
      window.dispatchEvent(new HashChangeEvent("hashchange"));
    });
    expect(await screen.findByText("Beta rule")).toBeVisible();
    await waitFor(() => expect(screen.queryByText("Alpha rule")).toBeNull());
    expect(screen.queryByRole("complementary", { name: "Alpha rule" })).toBeNull();
    expect(screen.getByRole("radio", { name: "This project" })).toBeChecked();
    expect(screen.getByRole("button", { name: "Filter project" })).toHaveTextContent("orbyn-docs");
    expect(calls.some((call) => call.url.includes("project_id=p2"))).toBe(true);

    // Navigate to #/memory (no projectId) while mounted.
    act(() => {
      window.location.hash = "#/memory";
      window.dispatchEvent(new HashChangeEvent("hashchange"));
    });
    expect(await screen.findByText("Alpha rule")).toBeVisible();
    expect(await screen.findByText("Beta rule")).toBeVisible();
    expect(await screen.findByText("Personal rule")).toBeVisible();
    expect(screen.getByRole("radio", { name: "All" })).toBeChecked();

    // User-chosen filter toggles stay intact when route projectId does not change.
    await user.click(screen.getByRole("radio", { name: "Personal" }));
    await waitFor(() => expect(screen.queryByText("Alpha rule")).toBeNull());
    expect(await screen.findByText("Personal rule")).toBeVisible();
    expect(screen.getByRole("radio", { name: "Personal" })).toBeChecked();
  });

  it("keeps the Personal destination through an interrupted save", async () => {
    const user = userEvent.setup();
    const { calls } = installMemoryFetch([]);
    render(<MemoryPage />);
    await screen.findByText("No memories yet");
    await user.click(screen.getByRole("radio", { name: "Personal" }));
    await screen.findByText("No memories yet");
    await user.click(screen.getByRole("button", { name: "Add memory" }));
    const dialog = within(await screen.findByRole("dialog", { name: "Add memory" }));
    expect(dialog.getByRole("radio", { name: "Personal" })).toBeChecked();
    await user.type(dialog.getByLabelText("Title"), "Personal style");
    await user.type(dialog.getByLabelText("Lesson"), "Prefer short replies");
    act(() => useConnection.setState({ serviceDown: true }));
    expect(dialog.getByRole("button", { name: "Save memory" })).toBeDisabled();
    act(() => useConnection.setState({ serviceDown: false }));
    await user.click(dialog.getByRole("button", { name: "Save memory" }));
    await waitFor(() => expect(calls.find((call) => call.method === "POST")?.body).toMatchObject({
      title: "Personal style", scope: "personal", project_id: null,
    }));
  });

  it("handles Needs you Save and Discard actions", async () => {
    const user = userEvent.setup();
    installMemoryFetch([
      makeEntry({ id: "p-save", title: "Approve this rule", saved_by: "claude", status: "pending" }),
      makeEntry({ id: "p-discard", title: "Discard this rule", saved_by: "codex", status: "pending" }),
    ]);

    const { container } = render(<MemoryPage />);
    const needsYou = await screen.findByRole("list", { name: "Pending memory suggestions" });
    expect(screen.queryByRole("list", { name: "Saved memories" })).toBeNull();
    expect(within(needsYou).getByText("Approve this rule")).toBeVisible();
    expect(within(needsYou).getByText("Discard this rule")).toBeVisible();
    expect(auditA11y(container)).toEqual([]);

    const saveFirst = within(needsYou).getByRole("button", { name: "Save: Approve this rule" });
    expect(saveFirst).toHaveTextContent("Save");
    expect(within(needsYou).getByRole("button", { name: "Save: Discard this rule" })).toHaveTextContent("Save");
    expect(within(needsYou).getByRole("button", { name: "Discard: Approve this rule" })).toHaveTextContent("Discard");
    expect(within(needsYou).getByRole("button", { name: "Discard: Discard this rule" })).toHaveTextContent("Discard");

    await user.click(saveFirst);
    await waitFor(() => expect(within(needsYou).queryByText("Approve this rule")).toBeNull());
    await user.click(within(needsYou).getByRole("button", { name: "Discard: Discard this rule" }));
    await waitFor(() => expect(screen.queryByRole("list", { name: "Pending memory suggestions" })).toBeNull());
    expect(screen.getByText("Approve this rule")).toBeVisible();
  });

  it("adds a new memory via the Add memory dialog", async () => {
    const user = userEvent.setup();
    installMemoryFetch([]);

    render(<MemoryPage />);
    await screen.findByText("No memories yet");
    expect(screen.getAllByRole("button", { name: "Add memory" })).toHaveLength(1);
    await user.click(screen.getByRole("button", { name: "Add memory" }));

    const dialog = await screen.findByRole("dialog", { name: "Add memory" });
    await user.type(within(dialog).getByLabelText("Title"), "Check arch-check");
    await user.type(within(dialog).getByLabelText("Lesson"), "Run node web/scripts/arch-check.mjs.");
    await user.click(within(dialog).getByRole("button", { name: "Save memory" }));

    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(await screen.findByRole("heading", { level: 2, name: "Check arch-check" })).toBeVisible();
  });

  it("opens detail drawer, edits inline, and forgets with 10-second Undo toast", async () => {
    const user = userEvent.setup();
    const entry = makeEntry({ id: "m-edit", title: "Original title", lesson: "Original lesson" });
    const { calls } = installMemoryFetch([entry]);

    const { container } = render(
      <>
        <MemoryPage />
        <Toasts />
      </>,
    );
    await user.click(await screen.findByRole("button", { name: /Original title/ }));

    const drawer = await screen.findByRole("complementary", { name: "Original title" });
    expect(within(drawer).getByText("Original lesson")).toBeVisible();
    expect(within(drawer).getByText("Checked against code")).toBeVisible();
    expect(auditA11y(container)).toEqual([]);

    // Edit inline.
    await user.click(within(drawer).getByRole("button", { name: "Edit" }));
    const titleInput = within(drawer).getByLabelText("Title");
    await user.clear(titleInput);
    await user.type(titleInput, "Updated title");
    await user.click(within(drawer).getByText("Preview changes (1)"));
    expect(drawer).toHaveTextContent("Before Original title");
    expect(drawer).toHaveTextContent("After Updated title");
    expect(calls.every((call) => call.method === "GET")).toBe(true);
    await user.click(within(drawer).getByRole("button", { name: "Save changes" }));

    await screen.findByRole("heading", { level: 2, name: "Updated title" });

    // Forget dialog: Cancel does not delete.
    await user.click(within(screen.getByRole("complementary", { name: "Updated title" })).getByRole("button", { name: "Forget" }));
    const confirm = await screen.findByRole("dialog", { name: "Forget this memory?" });
    expect(confirm).toHaveTextContent("“Updated title” is removed. Agents won’t find it again. You can undo for 10 seconds.");
    expect(auditA11y(confirm)).toEqual([]);
    await user.click(within(confirm).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(calls.filter((call) => call.method === "DELETE")).toHaveLength(0);

    // Forget confirmed: soft-deletes and shows Undo toast.
    await user.click(within(screen.getByRole("complementary", { name: "Updated title" })).getByRole("button", { name: "Forget" }));
    const confirmAgain = await screen.findByRole("dialog", { name: "Forget this memory?" });
    await user.click(within(confirmAgain).getByRole("button", { name: "Forget" }));

    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(screen.getByText("No memories yet")).toBeVisible());
    expect(calls.filter((call) => call.method === "DELETE")).toHaveLength(1);

    const undoButton = await screen.findByRole("button", { name: "Undo" });
    await user.click(undoButton);
    expect(await screen.findByRole("button", { name: /Updated title/ })).toBeVisible();
    expect(calls.some((call) => call.method === "POST" && call.url.endsWith("/restore"))).toBe(true);
  });

  it("renders error state with Retry and offline working banner", async () => {
    const user = userEvent.setup();
    const fetchMock = vi
      .fn()
      .mockResolvedValueOnce(jsonResponse({ code: "unavailable", message: "Database locked" }, 503))
      .mockResolvedValueOnce(jsonResponse({ entries: [makeEntry()], pending_count: 0, total_count: 1, mcp_running: true } satisfies MemoryList));
    vi.stubGlobal("fetch", fetchMock);

    render(<MemoryPage />);
    expect(await screen.findByText("Couldn't load memory")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("Use cargo-remote on Mac")).toBeVisible();

    act(() => {
      useConnection.setState({ offline: true });
    });
    expect(screen.getByText("Working offline")).toBeVisible();
    expect(screen.getByText("Memory is stored on this device and works without a connection.")).toBeVisible();
  });

  it("navigates to #/memory from ThreadMemoryButton without rendering a dialog", async () => {
    const user = userEvent.setup();
    window.location.hash = "#/threads/t1";
    const { calls } = installMemoryFetch([
      makeEntry({ id: "m-p1", title: "Thread fact", scope: "project", project_id: "p1", status: "approved" }),
      makeEntry({ id: "m-p2", title: "Other project fact", scope: "project", project_id: "p2", status: "approved" }),
    ]);

    render(<ThreadMemoryButton projectId="p1" />);
    const button = screen.getByRole("button", { name: "Memory" });
    expect(button).not.toHaveAttribute("aria-haspopup");
    expect(calls).toHaveLength(0);

    await user.click(button);
    expect(window.location.hash).toBe("#/memory?project=p1");
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(calls).toHaveLength(0);
  });

  it("manages drawer focus on open, edit, cancel, save, and close without stealing external focus", async () => {
    const user = userEvent.setup();
    const { fetchMock } = installMemoryFetch([makeEntry({ id: "m-focus", title: "Focus check", lesson: "Keep keyboard focus." })]);
    let releasePatch: (() => void) | null = null;
    vi.stubGlobal("fetch", vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      if ((init?.method ?? "GET").toUpperCase() === "PATCH") {
        await new Promise<void>((resolve) => { releasePatch = resolve; });
      }
      return fetchMock(input, init);
    }));
    render(<MemoryPage />);
    const opener = await screen.findByRole("button", { name: /Focus check/ });
    await user.click(opener);
    const drawer = await screen.findByRole("complementary", { name: "Focus check" });
    expect(within(drawer).getByRole("button", { name: "Close memory details" })).toHaveFocus();

    await user.click(within(drawer).getByRole("button", { name: "Edit" }));
    expect(within(drawer).getByLabelText("Title")).toHaveFocus();
    await user.click(within(drawer).getByRole("button", { name: "Cancel" }));
    const editBtn = within(drawer).getByRole("button", { name: "Edit" });
    expect(editBtn).toHaveFocus();

    await user.click(editBtn);
    const editTitle = within(drawer).getByLabelText("Title");
    expect(editTitle).toHaveFocus();
    await user.clear(editTitle);
    await user.type(editTitle, "Focus check updated");
    await user.click(within(drawer).getByRole("button", { name: "Save changes" }));
    await waitFor(() => expect(releasePatch).not.toBeNull());
    await user.keyboard("{Escape}");
    expect(screen.getByRole("complementary", { name: "Focus check" })).toBeVisible();
    expect(opener).not.toHaveFocus();
    act(() => { releasePatch?.(); });
    await screen.findByRole("heading", { level: 2, name: "Focus check updated" });
    expect(within(drawer).getByRole("button", { name: "Edit" })).toHaveFocus();

    await user.click(within(drawer).getByRole("button", { name: "Close memory details" }));
    await waitFor(() => expect(screen.queryByRole("complementary", { name: "Focus check updated" })).toBeNull());
    expect(opener).toHaveFocus();

    await user.click(opener);
    await screen.findByRole("complementary", { name: "Focus check updated" });
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("complementary", { name: "Focus check updated" })).toBeNull());
    expect(opener).toHaveFocus();

    await user.click(opener);
    await screen.findByRole("complementary", { name: "Focus check updated" });
    const search = screen.getByRole("searchbox", { name: "Search memory" });
    await user.click(search);
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("complementary", { name: "Focus check updated" })).toBeNull());
    expect(search).toHaveFocus();

    await user.click(opener);
    await screen.findByRole("complementary", { name: "Focus check updated" });
    const personalRadio = screen.getByRole("radio", { name: "Personal" });
    await user.click(personalRadio);
    await waitFor(() => expect(screen.queryByRole("complementary", { name: "Focus check updated" })).toBeNull());
    expect(personalRadio).toHaveFocus();
  });
});

describe("ProjectMemoryPanel", () => {
  it("renders Pass 582 empty state, adds a memory via AddMemoryDialog, and shows footer link to #/memory", async () => {
    const user = userEvent.setup();
    const { calls } = installMemoryFetch([]);

    const { container } = render(<ProjectMemoryPanel projectId="p1" projectName="orbyn-engineering" />);
    expect(await screen.findByText("No project memories")).toBeVisible();
    const footer = container.querySelector(".mem-panel-foot") as HTMLElement;
    expect(footer).toBeInTheDocument();
    expect(within(footer).getByText("orbyn-engineering")).toBeVisible();
    expect(within(footer).getByRole("link", { name: "Manage" })).toHaveAttribute("href", "#/memory?project=p1");
    expect(auditA11y(container)).toEqual([]);

    await user.click(screen.getByRole("button", { name: "Add memory" }));
    const dialog = await screen.findByRole("dialog", { name: "Add memory" });
    await user.type(within(dialog).getByLabelText("Title"), "Use build-box for checks");
    await user.type(within(dialog).getByLabelText("Lesson"), "Run vitest and tsc on build-box.");
    await user.click(within(dialog).getByRole("button", { name: "Save memory" }));

    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(await screen.findByText("Use build-box for checks")).toBeVisible();
    expect(screen.getByText("1 memory")).toBeVisible();
    expect(calls.some((call) => call.method === "POST" && call.url === "/api/memory")).toBe(true);
  });

  it("filters project memories to approved/stale entries and drills down inline into read-only MemoryDrawer", async () => {
    const user = userEvent.setup();
    installMemoryFetch([
      makeEntry({ id: "m-p1", title: "Thread fact", lesson: "Project-specific guidance.", scope: "project", project_id: "p1", status: "approved" }),
      makeEntry({ id: "m-p1-pending", title: "Pending suggestion", scope: "project", project_id: "p1", status: "pending" }),
      makeEntry({ id: "m-p2", title: "Other project fact", scope: "project", project_id: "p2", status: "approved" }),
      makeEntry({ id: "m-personal", title: "Personal fact", scope: "personal", project_id: null, status: "approved" }),
    ]);

    const { container } = render(<ProjectMemoryPanel projectId="p1" projectName="orbyn-engineering" />);
    expect(await screen.findByText("Thread fact")).toBeVisible();
    expect(screen.queryByText("Pending suggestion")).toBeNull();
    expect(screen.queryByText("Other project fact")).toBeNull();
    expect(screen.queryByText("Personal fact")).toBeNull();
    expect(screen.getByText("1 memory")).toBeVisible();
    expect(auditA11y(container)).toEqual([]);

    await user.click(screen.getByRole("button", { name: /Thread fact/ }));
    expect(screen.queryByRole("dialog")).toBeNull();
    const drawer = await screen.findByRole("complementary", { name: "Thread fact" });
    expect(drawer).toHaveAttribute("data-inline");
    expect(within(drawer).getByText("Project-specific guidance.")).toBeVisible();
    expect(within(drawer).queryByRole("button", { name: "Edit" })).toBeNull();
    expect(within(drawer).queryByRole("button", { name: "Forget" })).toBeNull();
    expect(auditA11y(container)).toEqual([]);

    await user.click(within(drawer).getByRole("button", { name: "Close memory details" }));
    await waitFor(() => expect(screen.queryByRole("complementary", { name: "Thread fact" })).toBeNull());
    expect(await screen.findByText("Thread fact")).toBeVisible();

    await user.click(screen.getByRole("button", { name: /Thread fact/ }));
    await screen.findByRole("complementary", { name: "Thread fact" });
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("complementary", { name: "Thread fact" })).toBeNull());
    expect(await screen.findByText("Thread fact")).toBeVisible();
  });

  it("renders compact empty state when no project is linked", () => {
    const { container } = render(<ProjectMemoryPanel projectId={null} />);
    expect(screen.getByText("No project linked")).toBeVisible();
    expect(container.querySelector(".mem-panel-foot")).toBeNull();
    expect(auditA11y(container)).toEqual([]);
  });

  it("consumes Escape in capture phase before an outer useEscapeClose layer closes", async () => {
    const user = userEvent.setup();
    const onOuterClose = vi.fn();
    installMemoryFetch([
      makeEntry({ id: "m-p1", title: "Thread fact", scope: "project", project_id: "p1", status: "approved" }),
    ]);

    function OuterOverlay() {
      useEscapeClose(true, onOuterClose, () => null);
      return <ProjectMemoryPanel projectId="p1" projectName="orbyn-engineering" />;
    }

    render(<OuterOverlay />);
    await user.click(await screen.findByRole("button", { name: /Thread fact/ }));
    await screen.findByRole("complementary", { name: "Thread fact" });

    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("complementary", { name: "Thread fact" })).toBeNull());
    expect(await screen.findByText("Thread fact")).toBeVisible();
    expect(onOuterClose).toHaveBeenCalledTimes(0);

    await user.keyboard("{Escape}");
    expect(onOuterClose).toHaveBeenCalledTimes(1);
  });
});

describe("Memory dev preview frames", () => {
  it("resolves all four preview frame routes", () => {
    expect(memoryPreviewRoute("#/preview/memory/t-memory")).toBe("t-memory");
    expect(memoryPreviewRoute("#/preview/memory/t-memory-detail")).toBe("t-memory-detail");
    expect(memoryPreviewRoute("#/preview/memory/t-memory-forget")).toBe("t-memory-forget");
    expect(memoryPreviewRoute("#/preview/memory/t-memory-states")).toBe("t-memory-states");
    expect(memoryPreviewRoute("#/preview/memory?frame=t-memory-detail")).toBe("t-memory-detail");
    expect(memoryPreviewRoute("#/memory")).toBeNull();
  });

  it.each(["t-memory", "t-memory-detail", "t-memory-forget", "t-memory-states"] as const)(
    "renders %s with zero network calls and passes auditA11y",
    async (frame) => {
      const fetchSpy = vi.fn();
      vi.stubGlobal("fetch", fetchSpy);
      expect(MemoryPreview).not.toBeNull();
      const Preview = MemoryPreview!;
      const { container } = render(<Preview frame={frame} />);
      await waitFor(() => expect(screen.getAllByRole("heading", { level: 1 }).length).toBeGreaterThan(0));
      expect(fetchSpy).not.toHaveBeenCalled();
      expect(auditA11y(container)).toEqual([]);
    },
  );

  it("keeps Search memory input at least 26px tall", () => {
    const css = readFileSync(join(process.cwd(), "src/features/memory/memory.css"), "utf8");
    expect(css).toMatch(/\.mem-search-wrap\s+\.native-search-input\s*\{[^}]*height:\s*26px;/s);
  });
});
