import { fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Project, Thread } from "../../../api/types";
import { useRecentThreads } from "../../../product/state/navigation/recentThreads";
import type { Route } from "../../../product/state/route";
import { useWorkspace } from "../../../product/state/workspace";
import { useGlobalKeys } from "../keys";
import { RecentThreadSwitcher } from "./RecentThreadSwitcher";

const makeThread = (id: string, title: string, updated_at: string): Thread => ({
  id,
  project_id: "p1",
  title,
  engine: "claude",
  model: null,
  cwd: "/repo",
  worktree: null,
  skill_profile: null,
  scratch: false,
  active_run: null,
  last_run_state: null,
  created_at: updated_at,
  updated_at,
});

const project: Project = {
  id: "p1",
  name: "Orbyn",
  path: "/repo",
  trusted: true,
  is_git: true,
  managed: false,
  scratch: false,
  created_at: "",
};

function Harness({ route }: { route: Route }) {
  useGlobalKeys(route);
  return <RecentThreadSwitcher route={route} />;
}

beforeEach(() => {
  window.location.hash = "#/threads/c";
  useRecentThreads.getState().reset();
  useRecentThreads.getState().recordVisit("a");
  useRecentThreads.getState().recordVisit("b");
  useRecentThreads.getState().recordVisit("c");
  useWorkspace.setState({
    threads: {
      a: makeThread("a", "Alpha thread", "2026-01-01T01:00:00Z"),
      b: makeThread("b", "Beta thread", "2026-01-01T02:00:00Z"),
      c: makeThread("c", "Gamma thread", "2026-01-01T03:00:00Z"),
    },
    projects: { data: [project], error: null, loading: false },
  });
});

afterEach(() => {
  useRecentThreads.getState().reset();
  vi.restoreAllMocks();
});

describe("RecentThreadSwitcher (Ctrl+Tab MRU modal)", () => {
  it("opens on Ctrl+Tab in MRU order with the previous thread selected and switches on Enter", async () => {
    render(<Harness route={{ name: "thread", id: "c" }} />);

    fireEvent.keyDown(document, { key: "Tab", ctrlKey: true });

    const dialog = await screen.findByRole("dialog", { name: "Recent threads" });
    const options = within(dialog).getAllByRole("option");
    expect(options.map((option) => option.textContent)).toEqual([
      "Gamma threadOrbynCurrent",
      "Beta threadOrbyn",
      "Alpha threadOrbyn",
    ]);
    expect(options[1]).toHaveAttribute("aria-selected", "true");

    await userEvent.keyboard("{Enter}");
    expect(window.location.hash).toBe("#/threads/b");
    expect(screen.queryByRole("dialog", { name: "Recent threads" })).toBeNull();
  });

  it("supports Ctrl+Shift+Tab, ArrowUp/ArrowDown, Ctrl+Tab cycling, and Escape without navigating", async () => {
    render(<Harness route={{ name: "thread", id: "c" }} />);

    fireEvent.keyDown(document, { key: "Tab", ctrlKey: true, shiftKey: true });

    const dialog = await screen.findByRole("dialog", { name: "Recent threads" });
    const options = within(dialog).getAllByRole("option");
    expect(options[2]).toHaveAttribute("aria-selected", "true");

    await userEvent.keyboard("{ArrowDown}");
    expect(options[0]).toHaveAttribute("aria-selected", "true");

    await userEvent.keyboard("{Control>}{Tab}{/Control}");
    expect(options[1]).toHaveAttribute("aria-selected", "true");

    await userEvent.keyboard("{ArrowUp}");
    expect(options[0]).toHaveAttribute("aria-selected", "true");

    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("dialog", { name: "Recent threads" })).toBeNull();
    expect(window.location.hash).toBe("#/threads/c");
  });

  it("allows plain Tab to reach the Close button with zero or more recent threads", async () => {
    const user = userEvent.setup();
    const savedThreads = useWorkspace.getState().threads;
    useRecentThreads.getState().reset();
    useWorkspace.setState({ threads: {} });
    const first = render(<Harness route={{ name: "home" }} />);
    fireEvent.keyDown(document, { key: "Tab", ctrlKey: true });

    const emptyDialog = await screen.findByRole("dialog", { name: "Recent threads" });
    const emptyClose = within(emptyDialog).getByRole("button", { name: "Close" });
    expect(within(emptyDialog).getByText("No recent threads yet.")).toHaveFocus();

    await user.tab();
    expect(emptyClose).toHaveFocus();
    first.unmount();

    useWorkspace.setState({ threads: savedThreads });
    useRecentThreads.getState().recordVisit("a");
    useRecentThreads.getState().recordVisit("b");
    render(<Harness route={{ name: "home" }} />);
    fireEvent.keyDown(document, { key: "Tab", ctrlKey: true });

    const listDialog = await screen.findByRole("dialog", { name: "Recent threads" });
    const listClose = within(listDialog).getByRole("button", { name: "Close" });
    expect(within(listDialog).getByRole("listbox", { name: "Recent threads" })).toHaveFocus();

    await user.tab();
    expect(listClose).toHaveFocus();
  });

  it("switches immediately when clicking a thread row", async () => {
    render(<Harness route={{ name: "thread", id: "c" }} />);
    fireEvent.keyDown(document, { key: "Tab", ctrlKey: true });

    const dialog = await screen.findByRole("dialog", { name: "Recent threads" });
    await userEvent.click(within(dialog).getByRole("option", { name: /Alpha thread/ }));

    expect(window.location.hash).toBe("#/threads/a");
    expect(screen.queryByRole("dialog", { name: "Recent threads" })).toBeNull();
  });

  it("preselects index 0 when opened from Home rather than a thread", async () => {
    window.location.hash = "#/";
    render(<Harness route={{ name: "home" }} />);
    fireEvent.keyDown(document, { key: "Tab", ctrlKey: true });

    const dialog = await screen.findByRole("dialog", { name: "Recent threads" });
    const options = within(dialog).getAllByRole("option");
    expect(options[0]).toHaveAttribute("aria-selected", "true");
  });

  it("does not open on Ctrl+Tab while another modal dialog is open", () => {
    render(
      <>
        <div role="dialog" aria-modal="true" aria-label="Other modal">
          Busy
        </div>
        <Harness route={{ name: "thread", id: "c" }} />
      </>,
    );

    fireEvent.keyDown(document, { key: "Tab", ctrlKey: true });
    expect(screen.queryByRole("dialog", { name: "Recent threads" })).toBeNull();
  });
});
