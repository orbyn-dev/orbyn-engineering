import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Project, Thread } from "../../../../api/types";
import { forgetKept } from "../../../../lib/keptData";
import type { Route } from "../../../../product/state/route";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { Sidebar } from "../Sidebar";
import { makeSidebarProject as project, makeSidebarThread } from "./test-support";

const NOW = Date.now();
const iso = (offsetMs: number) => new Date(NOW + offsetMs).toISOString();

const thread = (id: string, title: string, patch: Partial<Thread> = {}): Thread =>
  makeSidebarThread({
    id,
    title,
    cwd: `/code/${id}`,
    last_run_state: "completed",
    created_at: iso(-3_600_000),
    updated_at: iso(-60_000),
    ...patch,
  });

const load = (threads: Thread[], projects: Project[] = [project("p1", "Alpha")]) => {
  const byId = Object.fromEntries(threads.map((entry) => [entry.id, entry]));
  const ids: Record<string, { data: string[]; error: null; loading: boolean }> = {};
  for (const entry of projects) {
    ids[entry.id] = {
      data: threads.filter((t) => t.project_id === entry.id).map((t) => t.id),
      error: null,
      loading: false,
    };
  }
  useWorkspace.setState({
    projects: { data: projects, error: null, loading: false },
    threadIds: ids,
    threads: byId,
    approvals: { data: [], error: null, loading: false },
  });
};

const currentRoute: Route = { name: "thread", id: "t-done" };

const seedTwoThreads = () =>
  load([
    thread("t-done", "Explain how the event log resumes"),
    thread("t-failed", "Upgrade tokio and fix the fallout"),
  ]);

beforeEach(() => {
  forgetKept("sidebar:");
  installMockFetch();
  document.elementFromPoint = () => null;
  window.location.hash = "#/threads/t-done";
  useUi.setState({
    projectFilter: [],
    projectFolders: false,
    workspaceLayout: "console",
    groups: {},
    confirmDelete: true,
    workingSection: true,
    multilineRows: false,
  });
});

afterEach(() => {
  cleanup();
  forgetKept("sidebar:");
  vi.restoreAllMocks();
});

describe("UX-595: Snooze menu focus return on docked sidebar", () => {
  it("keeps the row action strip visible in sidebar-layout.css while a row menu is active", () => {
    const css = readFileSync(join(process.cwd(), "src/features/workspace/sidebar/styles/sidebar-layout.css"), "utf8");
    expect(css).toMatch(/\.thread-row\[data-menu-open\] \.row-actions[\s\S]*visibility:\s*visible;[\s\S]*opacity:\s*1;[\s\S]*pointer-events:\s*auto;/);
    const reducedMotion = css.match(/@media \(prefers-reduced-motion: reduce\)\s*\{([\s\S]*?)\n\}/);
    expect(reducedMotion?.[1]).toMatch(/\.thread-row\[data-menu-open\] \.row-actions/);
  });

  it("returns focus to the Snooze button after pointer activation, pointer move away, arrow navigation, and Escape without navigating", async () => {
    seedTwoThreads();
    const user = userEvent.setup();
    render(<Sidebar route={currentRoute} />);

    const rowLink = screen.getByRole("link", { name: /Explain how the event log resumes/ });
    const snoozeButton = screen.getByRole("button", { name: "Snooze chat: Explain how the event log resumes" });

    fireEvent.pointerEnter(rowLink, { pointerType: "mouse" });
    await user.click(snoozeButton);

    const menu = await screen.findByRole("menu", { name: "Snooze chat" });
    expect(menu).toBeVisible();
    expect(rowLink).toHaveAttribute("data-menu-open", "true");
    expect(snoozeButton).toHaveAttribute("aria-expanded", "true");

    // Simulate pointer leaving the row to viewport (1, 1) while menu is open.
    fireEvent.pointerLeave(rowLink, { clientX: 1, clientY: 1 });
    fireEvent.pointerMove(document, { clientX: 1, clientY: 1 });

    await user.keyboard("{ArrowUp}{ArrowDown}{Escape}");

    await waitFor(() => expect(screen.queryByRole("menu", { name: "Snooze chat" })).toBeNull());
    expect(snoozeButton).toHaveFocus();
    expect(rowLink).not.toHaveAttribute("data-menu-open");
    expect(snoozeButton).toHaveAttribute("aria-expanded", "false");
    expect(window.location.hash).toBe("#/threads/t-done");
  });

  it("returns focus to the Snooze button after Enter activation, arrow navigation, and Escape with pointer over or away", async () => {
    seedTwoThreads();
    const user = userEvent.setup();
    render(<Sidebar route={currentRoute} />);

    const rowLink = screen.getByRole("link", { name: /Explain how the event log resumes/ });
    const snoozeButton = screen.getByRole("button", { name: "Snooze chat: Explain how the event log resumes" });
    act(() => {
      snoozeButton.focus();
    });
    await user.keyboard("{Enter}");

    await screen.findByRole("menu", { name: "Snooze chat" });
    expect(rowLink).toHaveAttribute("data-menu-open", "true");
    expect(snoozeButton).toHaveAttribute("aria-expanded", "true");

    // Escape while pointer stays over the row.
    await user.keyboard("{ArrowDown}{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Snooze chat" })).toBeNull());
    expect(snoozeButton).toHaveFocus();
    expect(window.location.hash).toBe("#/threads/t-done");
  });

  it("moves focus to the row's own chat link on Shift+Tab from the Snooze menu, including on an unselected row", async () => {
    seedTwoThreads();
    const user = userEvent.setup();
    render(<Sidebar route={currentRoute} />);

    const rowLink = screen.getByRole("link", { name: /Explain how the event log resumes/ });
    const snoozeButton = screen.getByRole("button", { name: "Snooze chat: Explain how the event log resumes" });
    await user.click(snoozeButton);
    await screen.findByRole("menu", { name: "Snooze chat" });

    await user.keyboard("{Shift>}{Tab}{/Shift}");
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Snooze chat" })).toBeNull());
    expect(rowLink).toHaveFocus();
    expect(window.location.hash).toBe("#/threads/t-done");

    const unselectedRowLink = screen.getByRole("link", { name: /Upgrade tokio and fix the fallout/ });
    const unselectedSnoozeButton = screen.getByRole("button", { name: "Snooze chat: Upgrade tokio and fix the fallout" });
    expect(unselectedRowLink).toHaveAttribute("tabindex", "-1");

    fireEvent.click(unselectedSnoozeButton);
    await screen.findByRole("menu", { name: "Snooze chat" });
    expect(unselectedRowLink).toHaveAttribute("tabindex", "0");

    await user.keyboard("{Shift>}{Tab}{/Shift}");
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Snooze chat" })).toBeNull());
    expect(unselectedRowLink).toHaveFocus();
    expect(window.location.hash).toBe("#/threads/t-done");
  });

  it("falls back to its own chat link when the Snooze button is hidden during Escape or Shift+Tab", async () => {
    seedTwoThreads();
    const user = userEvent.setup();
    render(<Sidebar route={currentRoute} />);

    const rowLink = screen.getByRole("link", { name: /Explain how the event log resumes/ });
    const snoozeButton = screen.getByRole("button", { name: "Snooze chat: Explain how the event log resumes" });
    const actionsStrip = snoozeButton.closest(".row-actions") as HTMLElement;

    await user.click(snoozeButton);
    await screen.findByRole("menu", { name: "Snooze chat" });

    actionsStrip.style.visibility = "hidden";
    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Snooze chat" })).toBeNull());
    expect(rowLink).toHaveFocus();
    expect(window.location.hash).toBe("#/threads/t-done");

    actionsStrip.style.visibility = "";
    await user.click(snoozeButton);
    await screen.findByRole("menu", { name: "Snooze chat" });
    actionsStrip.style.visibility = "hidden";
    await user.keyboard("{Shift>}{Tab}{/Shift}");
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Snooze chat" })).toBeNull());
    expect(rowLink).toHaveFocus();
    expect(window.location.hash).toBe("#/threads/t-done");
  });

  it("does not steal focus when the menu closes via away while focus is outside the sidebar", async () => {
    seedTwoThreads();
    const user = userEvent.setup();
    render(
      <>
        <Sidebar route={currentRoute} />
        <main>
          <textarea aria-label="Composer" />
        </main>
      </>,
    );

    const snoozeButton = screen.getByRole("button", { name: "Snooze chat: Explain how the event log resumes" });
    const actionsStrip = snoozeButton.closest(".row-actions") as HTMLElement;
    const composer = screen.getByRole("textbox", { name: "Composer" });

    await user.click(snoozeButton);
    await screen.findByRole("menu", { name: "Snooze chat" });

    actionsStrip.style.visibility = "hidden";
    act(() => {
      composer.focus();
    });
    fireEvent.keyDown(composer, { key: "a" });
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Snooze chat" })).toBeNull());
    expect(composer).toHaveFocus();
  });

  it("handles custom presets and falls back to its own chat link when cancelling Custom snooze with a hidden button", async () => {
    await fetch("/api/settings", {
      method: "PUT",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        auto_settle: { after_days: null, on_merge: false, keep_pull_requests: true },
        snooze_presets: [
          { label: "Later today", minutes: 180 },
          { label: "Tomorrow morning", minutes: 720 },
        ],
        title_instructions: null,
      }),
    });

    seedTwoThreads();
    const user = userEvent.setup();
    render(<Sidebar route={currentRoute} />);

    const rowLink = screen.getByRole("link", { name: /Explain how the event log resumes/ });
    const snoozeButton = screen.getByRole("button", { name: "Snooze chat: Explain how the event log resumes" });
    const actionsStrip = snoozeButton.closest(".row-actions") as HTMLElement;

    await waitFor(() =>
      expect(
        vi.mocked(fetch).mock.calls.some(
          ([url, init]) => (init?.method ?? "GET") === "GET" && String(url).includes("/api/settings"),
        ),
      ).toBe(true),
    );
    await act(async () => {});

    await user.click(snoozeButton);
    const menu = await screen.findByRole("menu", { name: "Snooze chat" });
    expect(within(menu).getByRole("menuitem", { name: /^Later today/ })).toBeVisible();
    expect(within(menu).getByRole("menuitem", { name: /^Tomorrow morning/ })).toBeVisible();

    await user.keyboard("{ArrowUp}{ArrowDown}{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Snooze chat" })).toBeNull());
    expect(snoozeButton).toHaveFocus();

    // Choose Custom… -> Snooze menu closes -> row actions hide -> cancelling dialog returns to its own chat link.
    await user.click(snoozeButton);
    await user.click(await screen.findByRole("menuitem", { name: "Custom…" }));
    const dialog = await screen.findByRole("dialog", { name: "Custom snooze" });
    expect(rowLink).not.toHaveAttribute("data-menu-open");
    actionsStrip.style.visibility = "hidden";

    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await waitFor(() => expect(rowLink).toHaveFocus());
    expect(window.location.hash).toBe("#/threads/t-done");
  });

  it("moves focus to the adjacent chat when the opener's chat is removed while the Snooze menu is open", async () => {
    seedTwoThreads();
    const user = userEvent.setup();
    render(<Sidebar route={currentRoute} />);

    const snoozeButton = screen.getByRole("button", { name: "Snooze chat: Explain how the event log resumes" });
    const nextRowLink = screen.getByRole("link", { name: /Upgrade tokio and fix the fallout/ });

    await user.click(snoozeButton);
    await screen.findByRole("menu", { name: "Snooze chat" });

    act(() => {
      load([thread("t-failed", "Upgrade tokio and fix the fallout")]);
    });

    await user.keyboard("{Escape}");
    await waitFor(() => expect(screen.queryByRole("menu", { name: "Snooze chat" })).toBeNull());
    expect(nextRowLink).toHaveFocus();
    expect(window.location.hash).toBe("#/threads/t-done");
  });
});
