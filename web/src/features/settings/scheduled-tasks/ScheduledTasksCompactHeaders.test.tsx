import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import * as fixtures from "../../../../mock/fixtures";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { ScheduledTasksPage } from "./ScheduledTasks";

function ready() {
  useWorkspace.setState({
    projects: { data: fixtures.projects, error: null, loading: false },
    engines: { data: fixtures.engines, error: null, loading: false },
  });
}

describe("ScheduledTasksPage compact headers (UX-655)", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("preserves all five column headers, compact stacked labels, and accessible row controls at 519/520 px", async () => {
    ready();
    window.location.hash = "#/tasks";
    installMockFetch();
    const user = userEvent.setup();
    const tasks = fixtures.scheduledTasks();
    render(<ScheduledTasksPage />);

    const table = await screen.findByRole("table", { name: "Tasks" });
    const headers = within(table).getAllByRole("columnheader");
    expect(headers.map((header) => header.textContent?.trim())).toEqual([
      "Task",
      "When",
      "Last run",
      "On",
      "Actions",
    ]);
    const headerRow = headers[0]!.closest("[role=row]") as HTMLElement;
    expect(headerRow).not.toHaveAttribute("hidden");
    expect(headerRow).not.toHaveAttribute("aria-hidden", "true");

    const dataRows = within(table).getAllByRole("row").slice(1);
    expect(dataRows).toHaveLength(tasks.length);
    for (const [index, row] of dataRows.entries()) {
      const task = tasks[index]!;
      const cells = within(row).getAllByRole("cell");
      expect(cells).toHaveLength(5);
      expect(cells[1]).toHaveAttribute("data-label", "When");
      expect(cells[2]).toHaveAttribute("data-label", "Last run");
      expect(within(row).getByRole("button", { name: `Open ${task.name}` })).toBeVisible();
      const toggle = within(row).getByRole("switch", { name: `Enable ${task.name}` });
      expect(toggle).toHaveAttribute("aria-checked", String(task.enabled));
      expect(within(row).getByRole("button", { name: `Edit ${task.name}` })).toBeVisible();
    }

    const firstOpen = within(dataRows[0]!).getByRole("button", { name: `Open ${tasks[0]!.name}` });
    const firstToggle = within(dataRows[0]!).getByRole("switch", { name: `Enable ${tasks[0]!.name}` });
    const firstEdit = within(dataRows[0]!).getByRole("button", { name: `Edit ${tasks[0]!.name}` });
    firstOpen.focus();
    expect(firstOpen).toHaveFocus();
    await user.tab();
    expect(firstToggle).toHaveFocus();
    await user.keyboard(" ");
    await waitFor(() => expect(firstToggle).not.toBeChecked());
    await user.tab();
    expect(firstEdit).toHaveFocus();
  });

  it("uses clip-rect visual hiding instead of display: none on .task-head and renders stacked labels at max-width 519px", () => {
    const css = readFileSync(join(process.cwd(), "src/features/settings/ScheduledTasks.css"), "utf8");
    expect(css).toMatch(/\.task-table\s*\{[^}]*position:\s*relative;[^}]*container-type:\s*inline-size;/s);

    const compactMatch = /@container\s*\(max-width:\s*519px\)\s*\{([\s\S]*?)\n\}/.exec(css);
    expect(compactMatch).not.toBeNull();
    const compactCss = compactMatch![1]!;

    expect(compactCss).not.toMatch(/\.task-head\s*\{[^}]*display:\s*none/s);
    expect(compactCss).toMatch(
      /\.task-table\s+\.task-head\s*\{[^}]*position:\s*absolute;[^}]*width:\s*1px;[^}]*height:\s*1px;[^}]*min-height:\s*0;[^}]*overflow:\s*hidden;[^}]*clip-path:\s*inset\(50%\);[^}]*white-space:\s*nowrap;/s,
    );
    expect(compactCss).toMatch(
      /\.task-table\s+\.task-row\s*>\s*\[data-label\]::before\s*\{[^}]*content:\s*attr\(data-label\);[^}]*content:\s*attr\(data-label\)\s*\/\s*"";/s,
    );
  });
});
