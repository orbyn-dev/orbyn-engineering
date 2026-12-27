import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import type { Thread } from "../../../api/types";
import { pullsApi, threadApi } from "../api";
import { LinkedThreadsCard } from "../detail/PullLinkedCards";
import { Stack } from "../detail/PullStack";
import type { PullRowEntry } from "../model/pullModel";
import { noFilters } from "../model/pullModel";
import { PullListRail } from "./PullListRail";
import { ReviewWorkspace } from "./ReviewWorkspace";

const makeRow = (number: number, title: string, extra: Partial<PullRowEntry["pull"]> = {}): PullRowEntry => ({
  project_id: "p1",
  pull: {
    number,
    title,
    url: `https://github.com/o/r/pull/${number}`,
    state: "open",
    draft: false,
    head: `feat/pr-${number}`,
    base: "main",
    author: "riley",
    labels: [],
    updated_at: new Date().toISOString(),
    review_state: null,
    checks_state: null,
    ...extra,
  },
});

describe("PullListRail", () => {
  it("separates empty, searched, loading and retry states", () => {
    const props = {
      rows: [], selected: null, filters: noFilters, onFilters: vi.fn(), openCount: 0, draftCount: 0,
      loading: false, projectName: () => "orbyn-engineering", onSelect: vi.fn(), emptyLabel: "No open pull requests",
    };
    const retry = vi.fn();
    const { rerender } = render(<PullListRail {...props} />);
    expect(screen.getByText("No open pull requests")).toBeVisible();
    rerender(<PullListRail {...props} needle="missing" />);
    expect(screen.getByText("No matching pull requests")).toBeVisible();
    rerender(<PullListRail {...props} loading />);
    expect(screen.getByText("Loading pull requests…")).toBeVisible();
    rerender(<PullListRail {...props} onRetry={retry} />);
    expect(screen.getByRole("alert")).toHaveTextContent("Couldn’t load pull requests");
    expect(screen.queryByText(/No (open|matching) pull requests/)).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Retry" }));
    expect(retry).toHaveBeenCalledOnce();
  });

  it("filters by search, marks the active PR with aria-selected and aria-current, and supports Arrow/Enter navigation", () => {
    const onSelect = vi.fn();
    const onFilters = vi.fn();
    const rows = [
      makeRow(142, "Fix login redirect loop", { checks_state: "pass" }),
      makeRow(143, "Add dark mode tokens", { draft: true }),
      makeRow(144, "Refactor diff parser", { checks_state: "fail" }),
    ];

    render(
      <PullListRail
        rows={rows}
        selected={{ project: "p1", number: 142 }}
        filters={noFilters}
        onFilters={onFilters}
        openCount={3}
        draftCount={1}
        loading={false}
        projectName={() => "orbyn-engineering"}
        onSelect={onSelect}
      />,
    );

    const rail = screen.getByRole("region", { name: "Pull requests list" });
    const listbox = within(rail).getByRole("listbox", { name: "Pull requests" });
    const options = within(listbox).getAllByRole("option");
    expect(options).toHaveLength(3);
    expect(options[0]).toHaveAttribute("aria-selected", "true");
    expect(options[0]).toHaveAttribute("aria-current", "true");
    expect(options[1]).toHaveAttribute("aria-selected", "false");

    // Keyboard navigation moves focus down and opens on Enter or Space.
    options[0]!.focus();
    fireEvent.keyDown(listbox, { key: "ArrowDown" });
    expect(options[1]).toHaveFocus();
    fireEvent.keyDown(listbox, { key: "Enter" });
    expect(onSelect).toHaveBeenCalledWith(rows[1]);
    fireEvent.keyDown(listbox, { key: " " });
    expect(onSelect).toHaveBeenCalledTimes(2);

    // Search filters the rail without losing ARIA roles.
    const search = within(rail).getByRole("searchbox", { name: "Filter pull requests" });
    fireEvent.change(search, { target: { value: "parser" } });
    expect(within(listbox).getAllByRole("option")).toHaveLength(1);

    // Reviews sections tablist supports roving tabIndex and ArrowRight navigation.
    window.location.hash = "#/pulls";
    const pullsTab = within(rail).getByRole("tab", { name: "Pull requests" });
    const gateTab = within(rail).getByRole("tab", { name: "Review gate" });
    expect(pullsTab).toHaveAttribute("tabindex", "0");
    expect(gateTab).toHaveAttribute("tabindex", "-1");
    pullsTab.focus();
    fireEvent.keyDown(pullsTab, { key: "ArrowRight" });
    expect(window.location.hash).toBe("#/pulls?tab=gate");
    expect(within(listbox).getByText("Refactor diff parser")).toBeInTheDocument();
  });

  it("restores focus when cancelling ordered stack merge or archiving a linked thread", async () => {
    vi.spyOn(pullsApi, "stack").mockResolvedValue({
      layers: [{ number: 4, title: "A", state: "open", draft: false, head: "a", base: "main" }, { number: 5, title: "B", state: "open", draft: false, head: "b", base: "a" }],
      position: 0,
    } as never);
    render(<Stack projectId="p1" number={4} />);
    const trigger = await screen.findByRole("button", { name: "Merge stack in order" });
    fireEvent.click(trigger);
    const cancel = screen.getByRole("button", { name: "Cancel" });
    cancel.focus();
    fireEvent.click(cancel);
    expect(trigger).toHaveFocus();

    const t1 = { id: "t1", project_id: "p1", title: "One", engine: "codex", active_run: null, last_run_state: null, updated_at: "2026-01-01T00:00:00Z" } as Thread;
    const t2 = { ...t1, id: "t2", title: "Two" } as Thread;
    vi.spyOn(pullsApi, "linkedThreads").mockResolvedValue([t1, t2]);
    vi.spyOn(threadApi, "patchThread").mockResolvedValue({ ...t1, lifecycle: { archived_at: "2026-01-02T00:00:00Z" } } as Thread);
    render(<LinkedThreadsCard projectId="p1" number={4} />);
    const archiveButtons = await screen.findAllByRole("button", { name: /^Archive thread:/ });
    archiveButtons[0]!.focus();
    fireEvent.click(archiveButtons[0]!);
    await waitFor(() => expect(screen.getAllByRole("button", { name: /^Archive thread:/ })).toHaveLength(1));
    expect(screen.getByRole("button", { name: "Archive thread: Two" })).toHaveFocus();
    vi.restoreAllMocks();
  });

  it("keeps Filter pull requests input at least 26px tall", () => {
    const css = readFileSync(join(process.cwd(), "src/features/pulls/pullsWorkspace.css"), "utf8");
    expect(css).toMatch(/\.pulls-rail-tools\s+input\s*\{[^}]*height:\s*26px;/s);
  });

  it("shows a non-blocking RateLimitBanner in ReviewWorkspace when paused is non-empty and hides it when paused is empty", () => {
    const baseProps = {
      wide: true,
      run: false,
      signedOut: false,
      forge: "GitHub",
      checking: false,
      unfiltered: true,
      selected: null,
      rows: [makeRow(142, "Fix login redirect loop")],
      filters: noFilters,
      onFilters: vi.fn(),
      openCount: 1,
      draftCount: 0,
      loading: false,
      projectName: () => "orbyn-engineering",
      onSelect: vi.fn(),
      onOpen: vi.fn(),
    };

    const { rerender } = render(
      <ReviewWorkspace
        {...baseProps}
        paused={["comment_count"]}
        resumeAt={new Date(Date.now() + 60_000).toISOString()}
      />,
    );
    expect(screen.getByText(/GitHub is limiting requests, so comment counts are paused\./)).toBeVisible();
    expect(screen.getByRole("option", { name: /Fix login redirect loop/ })).toBeVisible();

    rerender(<ReviewWorkspace {...baseProps} paused={[]} />);
    expect(screen.queryByText(/GitHub is limiting requests/)).toBeNull();

    rerender(<ReviewWorkspace {...baseProps} wide={false} paused={["comment_count"]} />);
    expect(screen.getByText(/GitHub is limiting requests/)).toBeVisible();
  });
});
