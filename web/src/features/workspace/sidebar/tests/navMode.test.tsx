import { act, cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it } from "vitest";
import type { Project, Thread } from "../../../../api/types";
import type { ThreadLifecycle } from "../../../../generated/ThreadLifecycle";
import { defaultPrefs, useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { Sidebar } from "../Sidebar";
import { makeSidebarProject as project, makeSidebarThread } from "./test-support";

const NOW = Date.now();
const INITIAL_PROJECT_FOLDERS = useUi.getState().projectFolders;
const iso = (offsetMs: number) => new Date(NOW + offsetMs).toISOString();

const thread = (id: string, title: string, patch: Partial<Thread> = {}, life: Partial<ThreadLifecycle> = {}): Thread =>
  makeSidebarThread(
    {
      id,
      title,
      cwd: `/code/${id}`,
      last_run_state: "completed",
      created_at: iso(-3_600_000),
      updated_at: iso(-60_000),
      ...patch,
    },
    life,
  );

const seedWorkspace = (threads: Thread[], projects: Project[] = [project("p1", "Alpha"), project("p2", "Beta")]) => {
  const byId = Object.fromEntries(threads.map((t) => [t.id, t]));
  const ids: Record<string, { data: string[]; error: null; loading: boolean }> = {};
  for (const p of projects) {
    ids[p.id] = { data: threads.filter((t) => t.project_id === p.id).map((t) => t.id), error: null, loading: false };
  }
  useWorkspace.setState({
    projects: { data: projects, error: null, loading: false },
    threadIds: ids,
    threads: byId,
    approvals: { data: [], error: null, loading: false },
  });
};

beforeEach(() => {
  installMockFetch();
  document.elementFromPoint = () => null;
  window.location.hash = "";
  useUi.setState({
    projectFolders: defaultPrefs.projectFolders,
    workspaceLayout: defaultPrefs.workspaceLayout,
    projectFilter: [],
    projectGrouping: "separate",
    projectSort: "updated_at",
    threadSort: "updated_at",
    multilineRows: false,
    groups: {},
  });
});

afterEach(cleanup);

describe("Sidebar navigation mode toggle (UX-330)", () => {
  it("defaults to By project from fresh prefs with folders intact and exposes the Chat list radio group in Display & sort", () => {
    expect(INITIAL_PROJECT_FOLDERS).toBe(true);
    expect(defaultPrefs.projectFolders).toBe(true);
    seedWorkspace([
      thread("t1", "Pinned triage", { project_id: "p1" }, { pinned_at: iso(-120_000) }),
      thread("t2", "Ship auth flow", { project_id: "p1" }),
      thread("t3", "Audit billing", { project_id: "p2" }),
    ]);

    render(<Sidebar route={{ name: "thread", id: "t2" }} />);

    expect(useUi.getState().projectFolders).toBe(true);
    expect(screen.getByRole("button", { name: /^Alpha/ })).toBeVisible();
    expect(screen.getByRole("button", { name: /^Beta/ })).toBeVisible();
    expect(screen.queryByText("Active chats")).toBeNull();
    expect(screen.getByRole("button", { name: "Tools & Apps" })).toBeVisible();
    expect(screen.getByRole("link", { name: "Archived chats" })).toBeVisible();

    fireEvent.click(screen.getByRole("button", { name: "Sidebar display options" }));
    const menu = screen.getByRole("menu", { name: "Sidebar display options" });
    expect(within(menu).getByText("Chat list")).toBeVisible();
    expect(within(menu).getByRole("menuitemradio", { name: "By project" })).toHaveAttribute("aria-checked", "true");
    expect(within(menu).getByRole("menuitemradio", { name: "Conversation list" })).toHaveAttribute("aria-checked", "false");
    expect(within(menu).getByRole("menuitem", { name: "Project grouping" })).toBeVisible();
    expect(within(menu).getByRole("menuitem", { name: "Project order" })).toBeVisible();
    expect(within(menu).getByRole("menuitem", { name: "Chat order" })).toBeVisible();
    expect(within(menu).getByRole("menuitemcheckbox", { name: "Wrap long chat titles" })).toBeVisible();
  });

  it("switches to Conversation list, omits folder-only sort controls, keeps project filter and footer destinations, and supports chat sort and keyboard navigation", async () => {
    const user = userEvent.setup();
    seedWorkspace([
      thread("t-pin", "Pinned incident", { project_id: "p1" }, { pinned_at: iso(-300_000) }),
      thread("t-old-active", "Older created, newer reply", {
        project_id: "p1",
        created_at: iso(-7_200_000),
        updated_at: iso(-10_000),
      }),
      thread("t-new-created", "Newer created, older reply", {
        project_id: "p2",
        created_at: iso(-1_800_000),
        updated_at: iso(-600_000),
      }),
      thread("t-snoozed", "Snoozed follow-up", { project_id: "p2" }, { snoozed_until: iso(7_200_000) }),
      thread("t-settled", "Settled cleanup", { project_id: "p1" }, { settled_at: iso(-86_400_000) }),
    ]);

    render(<Sidebar route={{ name: "thread", id: "t-old-active" }} />);

    fireEvent.click(screen.getByRole("button", { name: "Sidebar display options" }));
    const menu = screen.getByRole("menu", { name: "Sidebar display options" });
    fireEvent.click(within(menu).getByRole("menuitemradio", { name: "Conversation list" }));

    expect(useUi.getState().projectFolders).toBe(false);
    expect(within(menu).getByRole("menuitemradio", { name: "By project" })).toHaveAttribute("aria-checked", "false");
    expect(within(menu).getByRole("menuitemradio", { name: "Conversation list" })).toHaveAttribute("aria-checked", "true");
    expect(within(menu).queryByRole("menuitem", { name: "Project grouping" })).toBeNull();
    expect(within(menu).queryByRole("menuitem", { name: "Project order" })).toBeNull();
    expect(within(menu).getByRole("menuitem", { name: "Chat order" })).toBeVisible();

    // Flat conversation-first sections render without project folder headers.
    expect(screen.getByText("Pinned")).toBeVisible();
    expect(screen.getByText("Active chats")).toBeVisible();
    expect(screen.queryByRole("button", { name: /^Alpha/ })).toBeNull();
    expect(screen.queryByRole("button", { name: /^Beta/ })).toBeNull();

    // Multi-project flat rows carry project badges across pinned, active, and snoozed sections.
    const orderByUpdated = [...document.querySelectorAll<HTMLElement>('[data-section="active"][data-thread-item]')].map(
      (el) => el.dataset.threadItem,
    );
    expect(orderByUpdated).toEqual(["t-old-active", "t-new-created"]);
    expect(within(screen.getByRole("link", { name: /Pinned incident/ })).getByText("Alpha")).toBeVisible();
    expect(within(screen.getByRole("link", { name: /Older created, newer reply/ })).getByText("Alpha")).toBeVisible();
    expect(within(screen.getByRole("link", { name: /Newer created, older reply/ })).getByText("Beta")).toBeVisible();
    expect(within(screen.getByRole("link", { name: /Snoozed follow-up/ })).getByText("Beta")).toBeVisible();

    // Switching Chat order to Created reorders the flat list immediately.
    fireEvent.click(within(menu).getByRole("menuitem", { name: "Chat order" }));
    const chatOrderMenu = screen.getByRole("menu", { name: "Chat order" });
    fireEvent.click(within(chatOrderMenu).getByRole("menuitemradio", { name: "Created" }));
    expect(useUi.getState().threadSort).toBe("created_at");
    const orderByCreated = [...document.querySelectorAll<HTMLElement>('[data-section="active"][data-thread-item]')].map(
      (el) => el.dataset.threadItem,
    );
    expect(orderByCreated).toEqual(["t-new-created", "t-old-active"]);

    // Close menu, verify settled badge, footer, New chat, and keyboard arrow navigation work across flat rows.
    fireEvent.keyDown(chatOrderMenu, { key: "Escape" });
    fireEvent.keyDown(menu, { key: "Escape" });
    fireEvent.click(screen.getByText("Settled", { selector: ".group-head span" }));
    expect(within(screen.getByRole("link", { name: /Settled cleanup/ })).getByText("Alpha")).toBeVisible();
    fireEvent.click(screen.getByText("Settled", { selector: ".group-head span" }));
    expect(screen.getByRole("link", { name: "New chat" })).toBeVisible();
    expect(screen.getByRole("link", { name: "Archived chats" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Tools & Apps" })).toBeVisible();

    const rows = [
      ...document.querySelectorAll<HTMLElement>('[data-section="pinned"] a.thread-row, [data-section="active"] a.thread-row'),
    ];
    expect(rows).toHaveLength(3);
    act(() => rows[0]?.focus());
    await user.keyboard("{ArrowDown}");
    expect(rows[1]).toHaveFocus();
    await user.keyboard("{ArrowDown}");
    expect(rows[2]).toHaveFocus();
    await user.keyboard("{ArrowUp}");
    expect(rows[1]).toHaveFocus();

    // Project filter still narrows Conversation list and drops redundant per-row project badges.
    await user.click(screen.getByRole("button", { name: /Projects, filter chats by project/ }));
    await user.click(screen.getByRole("option", { name: "Beta" }));
    expect(useUi.getState().projectFilter).toEqual(["p2"]);
    expect(screen.queryByRole("link", { name: /Older created, newer reply/ })).toBeNull();
    const betaRow = screen.getByRole("link", { name: /Newer created, older reply/ });
    expect(betaRow).toBeVisible();
    expect(betaRow.querySelector(".thread-row-project")).toBeNull();
  });

  it("switches back to By project cleanly without losing selection or keyboard navigation", async () => {
    const user = userEvent.setup();
    seedWorkspace([
      thread("t1", "Alpha chat", { project_id: "p1" }),
      thread("t2", "Beta chat", { project_id: "p2" }),
    ]);

    render(<Sidebar route={{ name: "thread", id: "t2" }} />);

    const trigger = screen.getByRole("button", { name: "Sidebar display options" });
    fireEvent.click(trigger);
    const menu = screen.getByRole("menu", { name: "Sidebar display options" });

    fireEvent.click(within(menu).getByRole("menuitemradio", { name: "Conversation list" }));
    expect(screen.getByRole("link", { name: /Beta chat/ })).toHaveAttribute("aria-current", "page");

    fireEvent.click(within(menu).getByRole("menuitemradio", { name: "By project" }));
    expect(useUi.getState().projectFolders).toBe(true);
    expect(within(menu).getByRole("menuitem", { name: "Project grouping" })).toBeVisible();
    expect(within(menu).getByRole("menuitem", { name: "Project order" })).toBeVisible();

    fireEvent.keyDown(menu, { key: "Escape" });
    expect(screen.getByRole("button", { name: /^Alpha/ })).toBeVisible();
    expect(screen.getByRole("button", { name: /^Beta/ })).toBeVisible();

    const selected = screen.getByRole("link", { name: /Beta chat/ });
    expect(selected).toHaveAttribute("aria-current", "page");
    expect(selected).toHaveAttribute("tabindex", "0");

    const rows = [...document.querySelectorAll<HTMLElement>("a.thread-row")];
    act(() => rows[0]?.focus());
    await user.keyboard("{ArrowDown}");
    expect(rows[1]).toHaveFocus();
    await user.keyboard("{ArrowUp}");
    expect(rows[0]).toHaveFocus();
  });

  it("omits Chat list, folder controls, and Chat order in Ledger layout and keeps created_at tie-break", () => {
    useUi.setState({ workspaceLayout: "ledger", threadSort: "updated_at" });
    seedWorkspace([
      thread("t-older-created", "Older created, newer reply", {
        project_id: "p1",
        created_at: iso(-7_200_000),
        updated_at: iso(-10_000),
      }),
      thread("t-newer-created", "Newer created, older reply", {
        project_id: "p2",
        created_at: iso(-1_800_000),
        updated_at: iso(-600_000),
      }),
    ]);

    render(<Sidebar route={{ name: "home" }} />);
    const ledgerOrder = [...document.querySelectorAll<HTMLElement>('[data-section="active"][data-thread-item]')].map(
      (el) => el.dataset.threadItem,
    );
    expect(ledgerOrder).toEqual(["t-newer-created", "t-older-created"]);

    fireEvent.click(screen.getByRole("button", { name: "Sidebar display options" }));
    const menu = screen.getByRole("menu", { name: "Sidebar display options" });

    expect(within(menu).queryByRole("menuitemradio", { name: "By project" })).toBeNull();
    expect(within(menu).queryByRole("menuitemradio", { name: "Conversation list" })).toBeNull();
    expect(within(menu).queryByRole("menuitem", { name: "Project grouping" })).toBeNull();
    expect(within(menu).queryByRole("menuitem", { name: "Project order" })).toBeNull();
    expect(within(menu).queryByRole("menuitem", { name: "Chat order" })).toBeNull();
    expect(within(menu).getByRole("menuitemcheckbox", { name: "Wrap long chat titles" })).toBeVisible();
  });
});
