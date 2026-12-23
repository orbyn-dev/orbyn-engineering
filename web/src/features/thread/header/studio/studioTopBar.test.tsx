import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api, ApiFailure } from "../../../../api/client";
import type { EngineStatus, FileDiff, PermissionMode, Thread } from "../../../../api/types";
import { useFocusView } from "../../../../product/shell/focusView";
import { useConnection } from "../../../../product/state/connection";
import { useThreadLogs } from "../../../../product/state/threadLogs";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { emptyLog } from "../../../../product/timeline/projection";
import { installMockFetch, setViewportWidth } from "../../../../test-support";
import { TopBar } from "../../view/ThreadTopBar";
import { TopBarAccessPill } from "./TopBarAccessPill";
import { TopBarDiffSwitch } from "./TopBarDiffSwitch";

vi.mock("../GitControl", () => ({ GitActions: () => null, BranchShortcut: () => null }));
vi.mock("../PullChip", () => ({ PullChip: () => null }));
vi.mock("../RedactionOffChip", () => ({ RedactionOffChip: () => null }));
vi.mock("../ThreadHeaderMenu", () => ({ ThreadHeaderMenu: () => <button type="button" aria-label="Thread menu" /> }));
vi.mock("../../../issues", () => ({ IssueChip: () => null }));
vi.mock("../../../repos", () => ({ ReposChip: () => null }));
vi.mock("../../../family", () => ({ FamilyChip: () => null, FamilyLine: () => null }));

const managedEngine: EngineStatus = {
  id: "claude",
  name: "Claude Code",
  tier: "managed",
  installed: true,
  auth: "logged_in",
  capabilities: {
    managed: true,
    approvals: true,
    permission_modes: ["supervised", "auto_edits", "auto", "full_access"],
    skill_delivery: [],
    streaming: true,
    resume: true,
    mcp: true,
    sandbox: true,
    goal_control: false,
    decline_feedback: true,
  },
} as unknown as EngineStatus;

const unmanagedEngine: EngineStatus = {
  ...managedEngine,
  id: "cursor",
  name: "Cursor",
  capabilities: {
    ...managedEngine.capabilities,
    managed: false,
    approvals: false,
    permission_modes: ["no_approvals"],
  },
} as unknown as EngineStatus;

function makeThread(permissionMode: PermissionMode = "supervised", engine = "claude"): Thread {
  return {
    id: "t-studio",
    project_id: "p-studio",
    title: "Streamline ThreadTopBar",
    engine,
    model: null,
    cwd: "/repo/studio",
    worktree: { path: "/repo/studio-wt", branch: "feat/4611-studio-topbar", base: "main" },
    skill_profile: null,
    active_run: null,
    last_run_state: null,
    scratch: false,
    created_at: "2026-12-23T00:00:00Z",
    updated_at: "2026-12-23T00:00:00Z",
    lifecycle: {
      pinned_at: null,
      archived_at: null,
      settled_at: null,
      snoozed_until: null,
      unread: false,
      auto_settle: null,
      position: 0,
      parent_thread_id: null,
      relation: null,
      permission_mode: permissionMode,
      visited_at: "2026-12-23T00:00:00Z",
    },
  };
}

describe("TopBarDiffSwitch", () => {
  beforeEach(() => {
    installMockFetch();
    setViewportWidth(1400);
    useFocusView.setState({ threadId: null });
    useThreadLogs.setState({ logs: {}, streams: {}, prompts: {}, diffVersion: {} });
    useUi.setState({
      ideIntegrated: false,
      panelOpen: false,
      panelTab: "activity",
      panelTabOrder: ["activity", "diff", "terminal"],
      panelTabsClosed: [],
    });
  });

  afterEach(() => {
    vi.restoreAllMocks();
    cleanup();
  });

  it("reflects active Chat/Diff state and switches cleanly between Chat and Diff panel tab", async () => {
    vi.spyOn(api, "diff").mockResolvedValue([]);
    const user = userEvent.setup();
    render(<TopBarDiffSwitch threadId="t-studio" />);

    const group = screen.getByRole("group", { name: "Workspace view" });
    const chatBtn = within(group).getByRole("button", { name: "Chat" });
    const diffBtn = within(group).getByRole("button", { name: "Diff" });

    expect(chatBtn).toHaveAttribute("aria-pressed", "true");
    expect(diffBtn).toHaveAttribute("aria-pressed", "false");

    await user.click(diffBtn);
    expect(useUi.getState().panelOpen).toBe(true);
    expect(useUi.getState().panelTab).toBe("diff");
    expect(diffBtn).toHaveAttribute("aria-pressed", "true");
    expect(chatBtn).toHaveAttribute("aria-pressed", "false");

    await user.click(chatBtn);
    expect(useUi.getState().panelOpen).toBe(false);
    expect(chatBtn).toHaveAttribute("aria-pressed", "true");
    expect(diffBtn).toHaveAttribute("aria-pressed", "false");
  });

  it("leaves Focus view when clicking Diff so the Diff panel opens cleanly", async () => {
    vi.spyOn(api, "diff").mockResolvedValue([]);
    useFocusView.setState({ threadId: "t-studio" });
    useUi.setState({ panelOpen: true, panelTab: "diff" });
    const user = userEvent.setup();

    render(<TopBarDiffSwitch threadId="t-studio" />);
    const diffBtn = screen.getByRole("button", { name: "Diff" });
    expect(diffBtn).toHaveAttribute("aria-pressed", "false");

    await user.click(diffBtn);
    expect(useFocusView.getState().threadId).toBeNull();
    expect(useUi.getState().panelOpen).toBe(true);
    expect(useUi.getState().panelTab).toBe("diff");
    expect(diffBtn).toHaveAttribute("aria-pressed", "true");
  });

  it("reads live working-tree diff totals from api.diff and uses plain aria-description wording", async () => {
    const files: FileDiff[] = [
      { path: "a.tsx", status: "modified", patch: "", additions: 30, deletions: 12 },
      { path: "b.css", status: "modified", patch: "", additions: 18, deletions: 7 },
    ];
    vi.spyOn(api, "diff").mockResolvedValue(files);

    render(<TopBarDiffSwitch threadId="t-studio" />);
    const diffBtn = screen.getByRole("button", { name: "Diff" });

    await waitFor(() => expect(diffBtn).toHaveTextContent("+48"));
    expect(diffBtn).toHaveTextContent("-19");
    expect(diffBtn).toHaveAttribute("aria-description", "48 additions, 19 deletions");
  });

  it("falls back to timeline diff counts while live working-tree diff is pending", () => {
    vi.spyOn(api, "diff").mockReturnValue(new Promise(() => {}));
    const { rerender } = render(<TopBarDiffSwitch threadId="t-studio" />);
    const diffBtn = screen.getByRole("button", { name: "Diff" });
    expect(diffBtn).toHaveTextContent(/^Diff$/);

    act(() => {
      useThreadLogs.setState({
        logs: {
          "t-studio": {
            ...emptyLog,
            items: [
              {
                kind: "diff",
                key: "d1",
                seq: 1,
                runId: null,
                ts: "2026-12-23T00:00:00Z",
                files: [{ path: "a.tsx", additions: 14, deletions: 3 }],
              },
            ],
          },
        },
      });
    });
    rerender(<TopBarDiffSwitch threadId="t-studio" />);
    expect(diffBtn).toHaveTextContent("+14");
    expect(diffBtn).toHaveTextContent("-3");
    expect(diffBtn).toHaveAttribute("aria-description", "14 additions, 3 deletions");
  });

  it("hides TopBarDiffSwitch on phone viewports and in integrated IDE mode", () => {
    vi.spyOn(api, "diff").mockResolvedValue([]);
    const thread = makeThread();
    useWorkspace.setState({
      threads: { [thread.id]: thread },
      engines: { data: [managedEngine], loading: false, error: null },
    });

    setViewportWidth(1400);
    const wide = render(
      <TopBar thread={thread} project={null} detailsShown={false} panelShown={false} onToggleDetails={() => {}} onTogglePanel={() => {}} />,
    );
    expect(screen.getByRole("group", { name: "Workspace view" })).toBeVisible();
    wide.unmount();

    setViewportWidth(390);
    const phone = render(
      <TopBar thread={thread} project={null} detailsShown={false} panelShown={false} onToggleDetails={() => {}} onTogglePanel={() => {}} />,
    );
    expect(screen.queryByRole("group", { name: "Workspace view" })).toBeNull();
    phone.unmount();

    setViewportWidth(1400);
    render(
      <TopBar thread={thread} project={null} detailsShown={false} panelShown={false} ideIntegrated onToggleDetails={() => {}} onTogglePanel={() => {}} />,
    );
    expect(screen.queryByRole("group", { name: "Workspace view" })).toBeNull();
  });
});

describe("TopBarAccessPill", () => {
  beforeEach(() => {
    installMockFetch();
    setViewportWidth(1400);
    window.location.hash = "";
    useConnection.setState({ offline: false, serviceDown: false });
    useUi.setState({ toasts: [] });
    useWorkspace.setState({
      threads: {},
      engines: { data: [managedEngine, unmanagedEngine], loading: false, error: null },
    });
  });

  afterEach(() => {
    vi.restoreAllMocks();
    cleanup();
  });

  it("renders truthful access boundary labels with shield icon and non-color-only text", () => {
    const supervised = render(<TopBarAccessPill thread={makeThread("supervised")} />);
    const supervisedBtn = screen.getByRole("button", { name: "Access: Supervised" });
    expect(supervisedBtn).toHaveTextContent("Supervised");
    expect(supervisedBtn).toHaveAttribute("data-access-shield", "supervised");
    expect(supervisedBtn.querySelector("svg")).not.toBeNull();
    supervised.unmount();

    const full = render(<TopBarAccessPill thread={makeThread("full_access")} />);
    const fullBtn = screen.getByRole("button", { name: "Access: Full access" });
    expect(fullBtn).toHaveTextContent("Full access");
    expect(fullBtn).toHaveAttribute("data-access-shield", "full_access");
    expect(fullBtn).toHaveAttribute("data-tone", "warn");
    expect(fullBtn.querySelector("svg")).not.toBeNull();
    full.unmount();

    render(<TopBarAccessPill thread={makeThread("full_access", "cursor")} />);
    const unmanagedBtn = screen.getByRole("button", { name: "Access: Unmanaged" });
    expect(unmanagedBtn).toHaveTextContent("Unmanaged");
    expect(unmanagedBtn).toHaveAttribute("data-access-shield", "unmanaged");
    expect(unmanagedBtn).toHaveAttribute("data-tone", "warn");
    expect(unmanagedBtn.querySelector("svg")).not.toBeNull();
  });

  it("updates thread via api.patchThread and putThread, keeping items focusable during save, and links to Chat & Threads settings", async () => {
    const user = userEvent.setup();
    const thread = makeThread("supervised");
    const updated = makeThread("auto_edits");
    useWorkspace.setState({ threads: { [thread.id]: thread } });
    let resolvePatch!: (value: Thread) => void;
    const patch = vi.spyOn(api, "patchThread").mockImplementation(
      () => new Promise<Thread>((resolve) => { resolvePatch = resolve; }),
    );

    render(<TopBarAccessPill thread={thread} onToggleDetails={() => {}} />);
    await user.click(screen.getByRole("button", { name: "Access: Supervised" }));

    const menu = await screen.findByRole("menu", { name: "Thread access" });
    expect(within(menu).getByRole("menuitemradio", { name: "Supervised" })).toHaveAttribute("aria-checked", "true");
    const autoEdits = within(menu).getByRole("menuitemradio", { name: "Auto-accept edits" });
    await user.click(autoEdits);

    // While saving is in flight, items stay focusable (not disabled) so keyboard focus is preserved.
    expect(patch).toHaveBeenCalledWith(thread.id, { permission_mode: "auto_edits" });
    expect(autoEdits).not.toBeDisabled();

    await act(async () => { resolvePatch(updated); });
    await waitFor(() => expect(useWorkspace.getState().threads[thread.id]?.lifecycle?.permission_mode).toBe("auto_edits"));

    // Settings action opens the current Chat & Threads section (#/settings/chat).
    await user.click(screen.getByRole("button", { name: "Access: Supervised" }));
    const reopened = await screen.findByRole("menu", { name: "Thread access" });
    await user.click(within(reopened).getByRole("menuitem", { name: "Chat & Threads settings" }));
    expect(window.location.hash).toBe("#/settings/chat");
  });

  it("pushes an error toast and keeps the menu open when api.patchThread rejects", async () => {
    const user = userEvent.setup();
    const thread = makeThread("supervised");
    vi.spyOn(api, "patchThread").mockRejectedValue(new ApiFailure("bad", "Mode refused by daemon.", 422));

    render(<TopBarAccessPill thread={thread} />);
    await user.click(screen.getByRole("button", { name: "Access: Supervised" }));
    const menu = await screen.findByRole("menu", { name: "Thread access" });
    await user.click(within(menu).getByRole("menuitemradio", { name: "Full access" }));

    await waitFor(() => expect(useUi.getState().toasts.some((toast) => toast.text.includes("Mode refused by daemon."))).toBe(true));
    expect(screen.getByRole("menu", { name: "Thread access" })).toBeInTheDocument();
  });

  it("disables mode changes when offline, busy, or missing lifecycle with distinct reasons", async () => {
    const user = userEvent.setup();
    const thread = makeThread("supervised");

    useConnection.setState({ offline: true });
    const offlineView = render(<TopBarAccessPill thread={thread} />);
    await user.click(screen.getByRole("button", { name: "Access: Supervised" }));
    const offlineItem = within(await screen.findByRole("menu", { name: "Thread access" })).getByRole("menuitemradio", { name: "Full access" });
    expect(offlineItem).toBeDisabled();
    expect(offlineItem).toHaveAttribute("title", "Unavailable while offline.");
    offlineView.unmount();

    useConnection.setState({ offline: false });
    const busyThread: Thread = {
      ...thread,
      active_run: { id: "r1", thread_id: thread.id, state: "running", error: null, started_at: "", ended_at: null } as unknown as Thread["active_run"],
    };
    const busyView = render(<TopBarAccessPill thread={busyThread} />);
    await user.click(screen.getByRole("button", { name: "Access: Supervised" }));
    const busyItem = within(await screen.findByRole("menu", { name: "Thread access" })).getByRole("menuitemradio", { name: "Full access" });
    expect(busyItem).toBeDisabled();
    expect(busyItem).toHaveAttribute("title", "Available after the current run finishes.");
    busyView.unmount();

    const noLifecycle: Thread = { ...thread, lifecycle: undefined };
    render(<TopBarAccessPill thread={noLifecycle} />);
    await user.click(screen.getByRole("button", { name: "Access: Full access" }));
    const noLifeItem = within(await screen.findByRole("menu", { name: "Thread access" })).getByRole("menuitemradio", { name: "Supervised" });
    expect(noLifeItem).toBeDisabled();
    expect(noLifeItem).toHaveAttribute("title", "Access mode isn't available for this thread yet.");
  });

  it("hides TopBarAccessPill on phone viewports", () => {
    vi.spyOn(api, "diff").mockResolvedValue([]);
    const thread = makeThread("supervised");
    setViewportWidth(1400);
    const desktop = render(
      <TopBar thread={thread} project={null} detailsShown={false} panelShown={false} onToggleDetails={() => {}} onTogglePanel={() => {}} />,
    );
    expect(screen.getByRole("button", { name: "Access: Supervised" })).toBeVisible();
    desktop.unmount();

    setViewportWidth(390);
    render(
      <TopBar thread={thread} project={null} detailsShown={false} panelShown={false} onToggleDetails={() => {}} onTogglePanel={() => {}} />,
    );
    expect(screen.queryByRole("button", { name: /^Access:/ })).toBeNull();
  });
});

describe("studioTopBar.css token hygiene", () => {
  const css = readFileSync(
    join(process.cwd(), "src/features/thread/header/studio/studioTopBar.css"),
    "utf8",
  ).replace(/\/\*[\s\S]*?\*\//g, "");

  it("contains zero hardcoded hex, rgb, rgba, or hsl color literals", () => {
    expect(css.match(/#[0-9a-f]{3,8}\b/gi)).toBeNull();
    expect(css.match(/\b(?:rgba?|hsla?)\s*\(/gi)).toBeNull();
  });

  it("never sets text color to the faint step and defines the top scroll-fade mask", () => {
    const faintToken = ["--color", "faint"].join("-");
    expect(css).not.toMatch(new RegExp(`(?<![-\\w])color:\\s*[^;]*${faintToken}`));
    expect(css).toMatch(/\.transcript-wrap::after\s*\{[^}]*pointer-events:\s*none;[^}]*\}/s);
    expect(css).toMatch(/linear-gradient\(/);
  });

  it("keeps desktop project breadcrumb unshrunk and prevents PR chip clipping when docked panels narrow the header", () => {
    expect(css).toMatch(/\.thread-main > \.topbar\[data-studio-topbar\] \.topbar-project\s*\{[^}]*flex:\s*0 0 auto;/s);
    expect(css).toMatch(
      /@container \(max-width: 520px\)\s*\{[\s\S]*?\.session-follow-title\[data-follow\]\s*\{[^}]*min-width:\s*min\(6ch,\s*100%\);[\s\S]*?\.crumbs \.pr-chip\s*\{[^}]*flex:\s*0 0 auto;/s,
    );
  });
});
