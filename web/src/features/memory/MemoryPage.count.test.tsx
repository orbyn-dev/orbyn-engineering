import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import type { MemoryEntry } from "../../generated/MemoryEntry";
import type { MemoryList } from "../../generated/MemoryList";
import { MemoryView, type MemoryViewProps } from "./MemoryPage";

function makeEntry(patch: Partial<MemoryEntry> = {}): MemoryEntry {
  return {
    id: "m1",
    title: "Project rule",
    lesson: "Keep diffs small",
    why: "Easier review",
    scope: "project",
    project_id: "p1",
    saved_by: "user",
    status: "approved",
    created_at: "2026-12-05T10:00:00Z",
    updated_at: "2026-12-05T10:00:00Z",
    checked_at: "2026-12-06T09:00:00Z",
    ...patch,
  };
}

function propsFor(overrides: Partial<MemoryViewProps> = {}): MemoryViewProps {
  return {
    data: { entries: [], pending_count: 0, total_count: 0, mcp_running: true },
    loading: false,
    error: null,
    offline: false,
    scope: "all",
    search: "",
    projects: [{ id: "p1", name: "orbyn-engineering" }],
    selectedProjectId: "p1",
    selectedEntry: null,
    forgettingEntry: null,
    addingOpen: false,
    onScopeChange: vi.fn(),
    onProjectChange: vi.fn(),
    onSearchChange: vi.fn(),
    onSelectEntry: vi.fn(),
    onOpenAdd: vi.fn(),
    onRequestForget: vi.fn(),
    onRetry: vi.fn(),
    onCreate: vi.fn().mockResolvedValue(undefined),
    onUpdate: vi.fn().mockResolvedValue(undefined),
    onApprove: vi.fn().mockResolvedValue(undefined),
    onDiscard: vi.fn().mockResolvedValue(undefined),
    onConfirmForget: vi.fn().mockResolvedValue(undefined),
    ...overrides,
  };
}

describe("MemoryView countLabel (UX-212)", () => {
  it("shows singular/plural totals when unfiltered and all entries are shown", () => {
    const one = makeEntry({ id: "m1" });
    const { rerender } = render(<MemoryView {...propsFor()} />);
    expect(screen.getByText("0 memories")).toBeVisible();

    rerender(<MemoryView {...propsFor({ data: { entries: [one], pending_count: 0, total_count: 1, mcp_running: true } })} />);
    expect(screen.getByText("1 memory")).toBeVisible();

    const four = [one, makeEntry({ id: "m2" }), makeEntry({ id: "m3" }), makeEntry({ id: "m4" })];
    rerender(<MemoryView {...propsFor({ data: { entries: four, pending_count: 0, total_count: 4, mcp_running: true } })} />);
    expect(screen.getByText("4 memories")).toBeVisible();
  });

  it("labels shown vs total for project scope (including pending), search filters, pagination, and zero matches", async () => {
    const user = userEvent.setup();
    const pending = makeEntry({ id: "m-p", title: "Pending tip", status: "pending" });
    const savedA = makeEntry({ id: "m-a", title: "Saved A" });
    const savedB = makeEntry({ id: "m-b", title: "Saved B" });
    const projectList: MemoryList = { entries: [pending, savedA, savedB], pending_count: 1, total_count: 4, mcp_running: true };

    const onScopeChange = vi.fn();
    const onSearchChange = vi.fn();
    const { rerender } = render(<MemoryView {...propsFor({ scope: "project", data: projectList, onScopeChange, onSearchChange })} />);
    expect(screen.getByText("3 shown · 4 total")).toBeVisible();

    rerender(<MemoryView {...propsFor({ scope: "all", search: "Saved", data: { entries: [savedA], pending_count: 0, total_count: 4, mcp_running: true } })} />);
    expect(screen.getByText("1 shown · 4 total")).toBeVisible();

    rerender(<MemoryView {...propsFor({ scope: "all", search: "", data: { entries: [savedA, savedB], pending_count: 0, total_count: 50, mcp_running: true } })} />);
    expect(screen.getByText("2 shown · 50 total")).toBeVisible();

    rerender(<MemoryView {...propsFor({ scope: "project", data: { entries: [], pending_count: 0, total_count: 4, mcp_running: true }, onScopeChange, onSearchChange })} />);
    expect(screen.getByText("0 shown · 4 total")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Clear filters" }));
    expect(onScopeChange).toHaveBeenCalledWith("all");
    expect(onSearchChange).toHaveBeenCalledWith("");
  });
});
