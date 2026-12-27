import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { invoiceGoal } from "../../../../mock/crewGoal";
import * as channel from "./crewChannelApi";
import { ApiFailure } from "../../../api/client";
import * as semApi from "../../../api/sem";
import type { Project, Thread } from "../../../api/types";
import type { FlowCrewRow } from "../../../generated/FlowCrewRow";
import type { FlowTaskDetail } from "../../../generated/FlowTaskDetail";
import type { FlowTaskRow } from "../../../generated/FlowTaskRow";
import type { ThreadBotsResponse } from "../../../generated/ThreadBotsResponse";
import { useConnection } from "../../../product/state/connection";
import { useModelStore } from "../../../product/state/modelStore";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import type { BackgroundRead } from "../autopilot/approvals/backgroundModel";
import { BotFace, BotStatusPill, useBotSessionFocus } from "../bot-faces";
import { flowApi } from "../flow/live/api";
import { useFlowCrews } from "../flow/live/useFlow";
import { buildActivityItems } from "./crewActivityModel";
import { CrewActivityTab } from "./CrewActivityTab";
import { CrewHome } from "./CrewHome";
import { CrewTaskDetailDrawer } from "./CrewTaskDetailDrawer";
import { CREW_PROFILES_STORAGE_KEY, DEFAULT_CREW_ROLES, useCrewProfiles } from "./crewProfileStore";
import { toCanonicalBotRole } from "./botRole";

const project = (id: string, name: string, is_git = true): Project => ({
  id,
  name,
  path: `/fixture/${id}`,
  trusted: true,
  is_git,
  managed: false,
  scratch: false,
  created_at: "2026-11-01T00:00:00Z",
});

const makeThread = (
  id: string,
  projectId: string,
  title: string,
  overrides: Partial<Thread> = {},
): Thread => ({
  id,
  project_id: projectId,
  title,
  engine: "claude",
  model: "claude-sonnet-4-6",
  cwd: `/fixture/${projectId}`,
  worktree: null,
  skill_profile: null,
  active_run: null,
  last_run_state: null,
  created_at: "2026-11-05T10:00:00Z",
  updated_at: "2026-11-07T14:00:00Z",
  scratch: false,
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
    permission_mode: "supervised",
  },
  ...overrides,
});

let mock: MockApi;

afterEach(() => {
  vi.restoreAllMocks();
});

beforeEach(() => {
  mock = installMockFetch();
  mock.reset("crew");
  window.location.hash = "#/crew/team";
  useConnection.setState({ crewPreview: true, remote: false });
  useModelStore.setState({ byEngine: {}, loading: {}, errors: {} });
  useBotSessionFocus.getState().clear();
  useCrewProfiles.setState(useCrewProfiles.getInitialState(), true);
  useWorkspace.setState({
    projects: {
      data: [
        project("p-app", "orbyn-engineering", true),
        project("p-notes", "local-notes", false),
      ],
      error: null,
      loading: false,
    },
    threads: {},
  });
});

describe("canonical BotFace & BotStatusPill", () => {
  it("maps home roles and renders canonical BotFace, halo, and BotStatusPill", () => {
    expect(toCanonicalBotRole("chief")).toBe("chief_of_staff");
    expect(toCanonicalBotRole("build")).toBe("builder");
    expect(toCanonicalBotRole("review")).toBe("reviewer");
    expect(toCanonicalBotRole("research")).toBe("researcher");
    expect(toCanonicalBotRole("designer")).toBe("designer");

    const { container } = render(
      <div>
        <BotStatusPill role={toCanonicalBotRole("chief")} state="thinking" label="Planning" />
        <BotFace role={toCanonicalBotRole("chief")} state="thinking" size={56} halo />
        <BotStatusPill role={toCanonicalBotRole("build")} state="working" label="Building" />
        <BotFace role={toCanonicalBotRole("build")} state="working" size={28} halo />
        <BotFace role={toCanonicalBotRole("review")} state="waiting" size={24} halo />
        <BotFace role={toCanonicalBotRole("research")} state="failed" size={16} animated={false} />
      </div>,
    );
    expect(container.querySelectorAll(".bf-root svg")).toHaveLength(4);
    expect(screen.getByText("Planning")).toBeVisible();
    expect(screen.getByText("Building")).toBeVisible();
    expect(container.querySelector('.bf-root[data-role="chief_of_staff"]')).toHaveAttribute("data-state", "thinking");
    expect(container.querySelector('.bf-root[data-role="researcher"]')).toHaveAttribute("data-animated", "false");
  });
});

describe("CrewHome", () => {
  it("renders the 3 calm tabs, project picker, 4-card Team grid, and scrubs raw crew IDs", async () => {
    render(<CrewHome />);
    const tabs = screen.getByRole("tablist", { name: "Crew" });
    expect(within(tabs).getAllByRole("tab")).toHaveLength(3);
    expect(within(tabs).getByRole("tab", { name: "Team" })).toHaveAttribute("aria-selected", "true");

    expect(screen.getByRole("button", { name: "Project" })).toHaveTextContent("orbyn-engineering");

    const team = screen.getByRole("list", { name: "Crew team" });
    const cards = within(team).getAllByRole("listitem");
    expect(cards).toHaveLength(4);
    expect(cards.map((card) => card.getAttribute("aria-label"))).toEqual([
      "Chief of Staff",
      "Builder",
      "Reviewer",
      "Researcher",
    ]);
    expect(screen.getByRole("heading", { name: "Your crew" })).toBeVisible();
    for (const card of cards) {
      expect(card.querySelector("details")).toBeNull();
      expect(within(card).getByRole("button", { name: /^Edit / })).toBeVisible();
      expect(within(card).queryByRole("button", { name: "New chat" }) !== null).toBe(card === cards[0]);
      expect(card.querySelector(".native-status-pill")).toHaveAttribute("data-tone", "idle");
    }
    expect(within(cards[0]!).getByText("Claude SDK · Default")).toBeVisible();
    expect(within(cards[1]!).getByText("Codex · Default")).toBeVisible();
    expect(within(cards[2]!).getByText("Claude SDK · Default")).toBeVisible();
    expect(within(cards[3]!).getByText("OpenCode · Default")).toBeVisible();
    expect(
      cards.map((card) =>
        card.querySelector(".ch-model-pill svg.provider-logo")?.getAttribute("data-provider"),
      ),
    ).toEqual(["claude", "codex", "claude", "opencode"]);
    // Global flow counts have no project or assignment identity.
    expect(within(team).getAllByText("Idle")).toHaveLength(4);
    expect(screen.queryByRole("region", { name: "Working now" })).toBeNull();
    expect(team).not.toHaveTextContent("crew-redirec");
  });

  it("syncs initialTab and initialProjectId props cleanly", () => {
    const { rerender } = render(
      <CrewHome initialTab="team" initialProjectId="p-app" />,
    );
    expect(screen.getByRole("button", { name: "Project" })).toHaveTextContent("orbyn-engineering");
    expect(screen.getByRole("tab", { name: "Team" })).toHaveAttribute("aria-selected", "true");

    rerender(<CrewHome initialTab="activity" initialProjectId="p-notes" />);
    expect(screen.getByRole("button", { name: "Project" })).toHaveTextContent("local-notes");
    expect(screen.getByRole("tab", { name: /^Activity/ })).toHaveAttribute("aria-selected", "true");
  });

  it("shows live thread state and opens the only live thread from Open in thread", async () => {
    const user = userEvent.setup();
    const archivedThread = makeThread("t-arch", "p-app", "Archived thread", {
      updated_at: "2026-11-08T10:00:00Z",
      lifecycle: {
        pinned_at: null,
        archived_at: "2026-11-08T11:00:00Z",
        settled_at: null,
        snoozed_until: null,
        unread: false,
        auto_settle: null,
        position: 0,
        parent_thread_id: null,
        relation: null,
        permission_mode: "supervised",
      },
    });
    const subagentThread = makeThread("t-sub", "p-app", "Subagent thread", {
      updated_at: "2026-11-08T12:00:00Z",
      lifecycle: {
        pinned_at: null,
        archived_at: null,
        settled_at: null,
        snoozed_until: null,
        unread: false,
        auto_settle: null,
        position: 0,
        parent_thread_id: "t-parent",
        relation: "subagent",
        permission_mode: "supervised",
      },
    });
    const parent = makeThread("t-parent", "p-app", "Redirect allow-list", {
      updated_at: "2026-11-07T15:00:00Z",
    });

    useWorkspace.setState({
      threads: {
        [archivedThread.id]: archivedThread,
        [subagentThread.id]: subagentThread,
        [parent.id]: parent,
      },
    });

    render(<CrewHome />);
    const builderCard = screen.getByRole("listitem", { name: "Builder" });
    const openBuilder = await within(builderCard).findByRole("button", { name: "Open in thread" });
    expect(builderCard).toHaveTextContent("Building app · Redirect allow-list");
    const work = screen.getByRole("region", { name: "Working now" });
    expect(work).toHaveTextContent("Redirect allow-list");
    expect(within(work).getAllByRole("button", { name: "Open session: Redirect allow-list (orbyn-engineering, Chief of Staff, Builder)" }).length).toBeGreaterThan(0);
    await user.click(openBuilder);

    expect(window.location.hash).toBe("#/threads/t-parent");
    expect(useBotSessionFocus.getState().focused).toMatchObject({
      id: "build",
      role: "builder",
      threadId: "t-parent",
      parentThreadId: "t-parent",
    });

    window.location.hash = "#/crew/team";
    const chiefCard = screen.getByRole("listitem", { name: "Chief of Staff" });
    await user.click(await within(chiefCard).findByRole("button", { name: "Open in thread" }));
    expect(window.location.hash).toBe("#/threads/t-parent");
    expect(useBotSessionFocus.getState().focused).toBeNull();
  });

  it("lists every live thread for a bot and opens the chosen one from Sessions", async () => {
    const user = userEvent.setup();
    const older = makeThread("t-old", "p-app", "Build OAuth callback", {
      updated_at: "2026-11-06T10:00:00Z",
    });
    const newer = makeThread("t-new", "p-app", "Redirect allow-list", {
      updated_at: "2026-11-07T15:00:00Z",
    });
    useWorkspace.setState({ threads: { [older.id]: older, [newer.id]: newer } });

    render(<CrewHome />);
    const builderCard = screen.getByRole("listitem", { name: "Builder" });
    const trigger = await within(builderCard).findByRole("button", { name: "Sessions (2)" });
    await user.click(trigger);

    const menu = screen.getByRole("menu", { name: "Builder sessions" });
    const items = within(menu).getAllByRole("menuitem");
    expect(items).toHaveLength(2);
    expect(items[0]).toHaveTextContent("Redirect allow-list");
    expect(items[1]).toHaveTextContent("Build OAuth callback");
    await waitFor(() => expect(items[0]).toHaveFocus());

    await user.keyboard("{ArrowDown}");
    expect(items[1]).toHaveFocus();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu", { name: "Builder sessions" })).toBeNull();
    await waitFor(() => expect(trigger).toHaveFocus());

    await user.click(trigger);
    await user.click(within(screen.getByRole("menu", { name: "Builder sessions" })).getAllByRole("menuitem")[1]!);
    expect(window.location.hash).toBe("#/threads/t-old");
    expect(useBotSessionFocus.getState().focused).toMatchObject({ threadId: "t-old" });
  });

  it("starts a new thread from the Team tab when the project has no live bot run", async () => {
    const user = userEvent.setup();
    render(<CrewHome />);

    expect(within(screen.getByRole("listitem", { name: "Builder" })).queryByRole("button", { name: "New chat" })).toBeNull();
    await user.click(within(screen.getByRole("listitem", { name: "Chief of Staff" })).getByRole("button", { name: "New chat" }));
    expect(window.location.hash).toBe("#/new/p-app");
  });

  it("reflects global role updates and formats model labels from live engine catalogs", () => {
    useCrewProfiles.getState().saveProjectProfile("p-app", {
      status: "ready",
      useGlobalDefaults: true,
    });
    useCrewProfiles.getState().updateGlobalRole("chief", { model: "claude-opus-4-6" });
    const { rerender } = render(<CrewHome />);
    expect(screen.getByRole("listitem", { name: "Chief of Staff" })).toHaveTextContent(
      "Claude SDK · claude-opus-4-6",
    );

    useModelStore.setState({
      byEngine: {
        claude: {
          favorites: [],
          engine: "claude",
          source: "engine",
          fallback: false,
          error: null,
          checked_at: "2026-12-08T00:00:00Z",
          models: [
            {
              id: "claude-opus-4-6",
              label: "Claude Opus 4.6",
              description: null,
              is_default: false,
              custom: false,
              options: [],
            },
          ],
        },
      },
    });
    rerender(<CrewHome />);
    expect(screen.getByRole("listitem", { name: "Chief of Staff" })).toHaveTextContent(
      "Claude SDK · Claude Opus 4.6",
    );
  });

  it("shows the unconfigured banner CTA and navigates to setup without mutating store status", async () => {
    const user = userEvent.setup();
    render(<CrewHome />);

    const banner = screen.getByRole("region", { name: "Project team setup" });
    expect(banner).toHaveTextContent("orbyn-engineering · New project — not set up yet");
    expect(banner).toHaveTextContent("Chief of Staff can scan this repository and propose roles.");

    await user.click(within(banner).getByRole("button", { name: "Set up with Chief of Staff" }));
    expect(window.location.hash).toBe("#/crew/setup?project=p-app");
    expect(useCrewProfiles.getState().getProjectProfile("p-app").status).toBe("unconfigured");
  });

  it("hides the setup banner when all projects are ready", () => {
    useCrewProfiles.getState().saveProjectProfile("p-app", { status: "ready" });
    useCrewProfiles.getState().saveProjectProfile("p-notes", { status: "ready" });
    render(<CrewHome />);
    expect(screen.queryByRole("region", { name: "Project team setup" })).toBeNull();
  });

  it("navigates to setup on Edit or + Add bot without mutating global roles", async () => {
    const user = userEvent.setup();
    render(<CrewHome />);
    const initialCount = useCrewProfiles.getState().global.roles.length;

    const firstCard = screen.getByRole("listitem", { name: "Chief of Staff" });
    await user.click(within(firstCard).getByRole("button", { name: "Edit Chief of Staff" }));
    expect(window.location.hash).toBe("#/crew/setup?project=p-app");

    window.location.hash = "#/crew/team";
    await user.click(screen.getByRole("button", { name: "+ Add bot" }));
    expect(window.location.hash).toBe("#/crew/setup?project=p-app");
    expect(useCrewProfiles.getState().global.roles).toHaveLength(initialCount);
  });

  it("condenses pending questions into a single compact Inbox summary without playing history", async () => {
    mock.reset("crew-inbox-question");
    render(<CrewHome />);
    const summary = await screen.findByText(/Which target wins when both next and returnTo are set\?/);
    const row = summary.closest(".ch-summary-row") as HTMLElement;
    expect(within(row).getByRole("button", { name: "Open Inbox" })).toBeVisible();
    expect(row.querySelector("[data-reaction]")).toBeNull();
    expect(row).toHaveTextContent("Is <b>x</b> shown as text?");
    expect(within(screen.getByRole("region", { name: "Needs you" })).getAllByRole("button")).toHaveLength(1);
  });

  it("takes a specific pending decision to its original inbox row without acting on it", async () => {
    const user = userEvent.setup();
    mock.reset("crew-manual-check");
    render(<CrewHome />);
    const title = "Check the redirect on a real phone";
    const request = (await screen.findByText(new RegExp(title))).closest(".ch-summary-row") as HTMLElement;
    const openInbox = within(request).getByRole("button", { name: "Open Inbox" });
    await user.click(openInbox);
    expect(window.location.hash).toBe("#/crew/inbox");
    await waitFor(() => expect(document.activeElement).toHaveAttribute("data-request-id"));
    expect(document.activeElement).toHaveTextContent(title);
  });

  it("keeps a picked project in shareable links across all three tabs", async () => {
    const user = userEvent.setup();
    render(<CrewHome />);
    const picker = screen.getByRole("button", { name: "Project" });
    await user.click(picker);
    await user.click(within(screen.getByRole("listbox", { name: "Project" })).getByRole("option", { name: "local-notes" }));
    expect(window.location.hash).toBe("#/crew/team?project=p-notes");
    for (const tab of ["Activity", "Inbox", "Team"]) {
      await user.click(screen.getByRole("tab", { name: new RegExp("^" + tab) }));
      expect(window.location.hash).toBe(`#/crew/${tab.toLowerCase()}?project=p-notes`);
      expect(picker).toHaveTextContent("local-notes");
    }
  });

  it("switches to Activity and Inbox tabs, displays plain status pills without raw IDs, and stops real tasks", async () => {
    const user = userEvent.setup();
    render(<CrewHome />);

    const activityTab = screen.getByRole("tab", { name: /^Activity/ });
    // Activity fetching is deferred while on Team; switching to Activity loads rows. Only Inbox counts decisions.
    await user.click(activityTab);
    expect(window.location.hash).toBe("#/crew/activity");

    const list = await screen.findByRole("list", { name: "Crew activity" });
    expect(await within(list).findByText("Use next in the auth redirect")).toBeVisible();
    expect(activityTab).toHaveAccessibleName("Activity");
    expect(within(list).getAllByText("Working").length).toBeGreaterThan(0);
    expect(within(list).getAllByText("Waiting on you").length).toBeGreaterThan(0);
    expect(within(list).getAllByText("Failed").length).toBeGreaterThan(0);
    expect(list).not.toHaveTextContent("crew-redirect-0001");
    expect(list).not.toHaveTextContent("crew-redirec");
    expect(list).not.toHaveTextContent("task-redirect");

    const stopButtons = within(list).getAllByRole("button", { name: /^Stop:/ });
    expect(stopButtons.length).toBeGreaterThan(0);

    const inboxTab = screen.getByRole("tab", { name: /^Inbox/ });
    await user.click(inboxTab);
    expect(window.location.hash).toBe("#/crew/inbox");
    expect(inboxTab).toHaveAttribute("aria-selected", "true");
    await waitFor(() =>
      expect(
        screen.queryByRole("list", { name: "Needs you" }) ??
          screen.queryByText("No pending requests"),
      ).not.toBeNull(),
    );
  });

  it("opens CrewTaskDetailDrawer from Activity, supports Escape/Close/404, restores focus, and keeps raw IDs collapsed", async () => {
    const user = userEvent.setup();
    render(<CrewHome initialTab="activity" />);

    const list = await screen.findByRole("list", { name: "Crew activity" });
    const titleBtn = await within(list).findByRole("button", {
      name: "Use next in the auth redirect",
    });
    await user.click(titleBtn);

    const dialog = await screen.findByRole("dialog", {
      name: "Use next in the auth redirect",
    });
    expect(dialog).toBeVisible();
    expect(await within(dialog).findByText("Use next when it points inside the app")).toBeVisible();
    expect(within(dialog).getByText("Progress")).toBeVisible();
    expect(within(dialog).getByText("Checks")).toBeVisible();
    expect(within(dialog).getByText("Working (2 of 3)")).toBeVisible();
    expect(within(dialog).getByRole("link", { name: "Team setup" })).toHaveAttribute(
      "href",
      "#/crew/setup?project=p-app",
    );
    const detailsEl = dialog.querySelector("details");
    expect(detailsEl).not.toBeNull();
    expect(detailsEl?.open).toBe(false);

    await user.keyboard("{Escape}");
    await waitFor(() =>
      expect(screen.queryByRole("dialog")).toBeNull(),
    );
    expect(titleBtn).toHaveFocus();

    const firstDetailsBtn = within(list).getAllByRole("button", { name: /^Details:/ })[0]!;
    await user.click(firstDetailsBtn);
    expect(await screen.findByRole("dialog")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(firstDetailsBtn).toHaveFocus();
  });

  it("handles 404 in CrewTaskDetailDrawer and makes zero calls when taskId is null", async () => {
    const user = userEvent.setup();
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    const { rerender } = render(
      <CrewTaskDetailDrawer
        taskId={null}
        projectId="p-app"
        onClose={() => undefined}
      />,
    );
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(fetchSpy).not.toHaveBeenCalled();

    const onClose = vi.fn();
    rerender(
      <CrewTaskDetailDrawer
        taskId="task-does-not-exist"
        projectId="p-app"
        onClose={onClose}
      />,
    );
    const dialog = await screen.findByRole("dialog");
    expect(await within(dialog).findByText("This task is no longer available")).toBeVisible();
    await user.click(within(dialog).getByRole("button", { name: "Back to Activity" }));
    expect(onClose).toHaveBeenCalledTimes(1);
    fetchSpy.mockRestore();
  });

  it("never calls runWrite cancel with crew.id on fallback crew rows without tasks", async () => {
    const fetchSpy = vi.spyOn(globalThis, "fetch");
    const crews: FlowCrewRow[] = [
      {
        id: "crew-raw-9999",
        label: "01m98bg098gk",
        tasks: 2,
        finished: 0,
        updated_at: "2026-11-07T14:00:00Z",
      },
    ];
    const items = buildActivityItems(crews, null);
    expect(items).toHaveLength(1);
    expect(items[0]!.taskId).toBeNull();
    expect(items[0]!.title).toBe("Active team run");
    expect(items[0]!.botName).toBe("Team");
    expect(items[0]!.plainStatus).toBe("working");

    const flowCrews: ReturnType<typeof useFlowCrews> = {
      status: "ready",
      data: crews,
      error: null,
      refreshing: false,
      reload: vi.fn(),
      reloadNow: vi.fn(),
      refreshQuietly: vi.fn(),
      setData: vi.fn(),
    };

    render(
      <CrewActivityTab
        project={project("p-app", "orbyn-engineering", true)}
        flowCrews={flowCrews}
        bgRead={null}
      />,
    );

    const list = await screen.findByRole("list", { name: "Crew activity" });
    expect(list).toHaveTextContent("Active team run");
    expect(list).not.toHaveTextContent("01m98bg098gk");
    expect(list).not.toHaveTextContent("crew-raw-9999");
    expect(within(list).queryByRole("button", { name: /^Stop\b/ })).toBeNull();
    expect(
      fetchSpy.mock.calls.some(([url]) => String(url).includes("/cancel")),
    ).toBe(false);
    fetchSpy.mockRestore();
  });

  it("builds Activity items with 2-arg compatibility and 3-arg flowTasksByCrew + threadBots", () => {
    const crew: FlowCrewRow = {
      id: "crew-1",
      label: "worker-3cda9f10",
      tasks: 1,
      finished: 0,
      updated_at: "2026-11-07T14:00:00Z",
    };
    const twoArg = buildActivityItems([crew], null);
    expect(twoArg[0]).toMatchObject({
      taskId: null,
      title: "Active team run",
      botName: "Team",
      statusLabel: "Working",
    });

    const task: FlowTaskRow = {
      id: "task-abc",
      name: "Tighten the redirect allow-list",
      kind: "implement",
      engine: "claude",
      owner: "worker-a369c52f",
      state: "running",
      could_not_start: false,
      resumed: false,
      round: 1,
      cells: [],
      created_at: "2026-11-07T14:00:00Z",
      updated_at: "2026-11-07T14:05:00Z",
    };
    const threeArg = buildActivityItems([crew], null, {
      flowTasksByCrew: { "crew-1": [task] },
      threadBots: {
        "thread-1": [
          {
            thread_id: "thread-1",
            bot_id: "build",
            bot_name: "Builder",
            role: "builder",
            face_shape: "hex",
            face_color: "blue",
            state: "executing",
            status_label: "Building app",
            active_task_id: "task-abc",
            queue_depth: 0,
          },
          {
            thread_id: "thread-1",
            bot_id: "review",
            bot_name: "worker-3cda9f10",
            role: "reviewer",
            face_shape: "arch",
            face_color: "emerald",
            state: "queued",
            status_label: "Queued",
            active_task_id: null,
            queue_depth: 1,
          },
        ],
      },
      threadTitles: { "thread-1": "Auth refactor v2" },
    });

    expect(threeArg).toHaveLength(2);
    expect(threeArg[0]).toMatchObject({
      taskId: "task-abc",
      threadId: "thread-1",
      title: "Tighten the redirect allow-list",
      botName: "Builder",
      plainStatus: "working",
      statusLabel: "Working",
    });
    expect(threeArg[1]).toMatchObject({
      taskId: null,
      threadId: "thread-1",
      title: "Auth refactor v2",
      botName: "Reviewer",
      plainStatus: "working",
    });
  });

  it("reads past a missing channel, names partial coverage and opens the right same-role bot", async () => {
    mock.reset("crew-empty");
    const user = userEvent.setup();
    const threads = Array.from({ length: 9 }, (_, i) => makeThread(`t-${i}`, "p-app", `Session ${i}`, {
      updated_at: `2026-11-08T10:0${8 - i}:00Z`,
    }));
    useWorkspace.setState({ threads: Object.fromEntries(threads.map((t) => [t.id, t])) });
    const original = globalThis.fetch;
    const seen: string[] = [];
    vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
      const id = String(input).match(/crew\/threads\/(t-\d+)\/bots/)?.[1];
      if (!id) return original(input, init);
      seen.push(id);
      if (id === "t-0") return new Response("{}", { status: 404 });
      if (id === "t-2" && seen.filter((one) => one === id).length === 1) return new Response("{}", { status: 503 });
      const bots = id === "t-1" || id === "t-8" ? ["b", "a"].map((bot) => ({
        bot_id: bot, bot_name: "Reviewer", role: "reviewer", thread_id: id,
        state: "dormant", status_label: id === "t-1" && bot === "a" ? "Failed" : "Done", queue_depth: 0, worker_thread_id: `worker-${bot}`,
        active_task_id: `task-${id}`,
        last_error: id === "t-1" && bot === "a" ? "Fixture mismatch" : null,
        last_summary: `Reviewed ${id} with ${bot}`, face_shape: "arch", face_color: "green",
      })) : [];
      return new Response(JSON.stringify({ thread_id: id, state: "idle", bots }), { status: 200 });
    });
    render(<CrewActivityTab project={project("p-app", "App")} bgRead={null} />);
    expect(await screen.findByText("Recent activity · 1 source unavailable")).toBeVisible();
    expect(seen).toContain("t-1");
    expect(seen).not.toContain("t-8");
    expect(screen.getByText("Reviewed t-1 with b")).toBeVisible();
    expect(screen.getByText("Fixture mismatch")).toBeVisible();
    expect(screen.getByText("Mixed outcomes")).toBeVisible();
    expect(screen.getByText("Finished 1")).toBeVisible();
    expect(screen.getByText("Blocked 1")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(screen.queryByText(/1 source unavailable/)).toBeNull());
    await user.click(screen.getByRole("button", { name: "Load older" }));
    expect(await screen.findByText("Reviewed t-8 with a")).toBeVisible();
    await waitFor(() => expect(seen.filter((id) => id === "t-1")).toHaveLength(3));
    act(() => useWorkspace.setState({ threads: {
      ...useWorkspace.getState().threads, "t-1": { ...threads[1]!, updated_at: "2026-11-08T10:09:00Z" },
    } }));
    expect(screen.getByText("Reviewed t-8 with a")).toBeVisible();
    await waitFor(() => expect(seen.filter((id) => id === "t-8")).toHaveLength(3));
    await waitFor(() => expect(screen.queryByText(/Updating activity/)).toBeNull());
    expect(screen.getByText("Reviewed t-8 with a")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Load older" })).toBeNull();
    await user.click(screen.getAllByRole("button", { name: "Open evidence for Reviewer 2" })[0]!);
    expect(useBotSessionFocus.getState().focused).toMatchObject({ id: "b", workerThreadId: "worker-b", parentThreadId: "t-1" });
    expect(window.location.hash).toBe("#/threads/t-1");
  });

  it("discovers an older goal past a missing channel and keeps its project and goal through reviewer filtering", async () => {
    mock.reset("crew-empty");
    const user = userEvent.setup();
    const threads = Array.from({ length: 9 }, (_, index) => makeThread(`lead-${index}`, "p-app", `Lead ${index}`, {
      updated_at: `2026-11-08T10:0${8 - index}:00Z`,
    }));
    useWorkspace.setState({ threads: Object.fromEntries(threads.map((thread) => [thread.id, thread])) });
    const goal = invoiceGoal();
    const original = globalThis.fetch;
    const read: string[] = [];
    vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
      const id = String(input).match(/crew\/threads\/(lead-\d+)\/bots/)?.[1];
      if (!id) return original(input, init);
      read.push(id);
      if (id === "lead-0") return new Response("{}", { status: 404 });
      if (id === "lead-1") return new Response("{}", { status: 503 });
      const bots = id === "lead-2" ? [{
        bot_id: "review-dates", bot_name: "Reviewer", role: "reviewer", thread_id: id, state: "dormant",
        status_label: "Done", queue_depth: 0, active_task_id: "review-task", worker_thread_id: "review-worker",
        last_summary: "Checked the export dates", face_shape: "arch", face_color: "green",
      }] : [];
      return new Response(JSON.stringify({ thread_id: id, state: "idle", bots, goal: id === "lead-8" ? goal : null }));
    });
    vi.spyOn(channel, "subscribeThreadChannel").mockReturnValue(() => {});
    window.history.replaceState(null, "", "#/crew/activity?project=p-app");
    const view = render(<CrewActivityTab project={project("p-app", "App")} bgRead={null} />);
    const older = await screen.findByRole("button", { name: "Load older" });
    await waitFor(() => expect(older).toBeEnabled());
    expect(screen.getByText("Recent activity · 1 source unavailable")).toBeVisible();
    expect(read).not.toContain("lead-8");
    expect(screen.queryByRole("region", { name: "Parallel runs" })).toBeNull();
    await user.click(older);
    expect(await screen.findByRole("heading", { name: "Improve invoice exports" })).toBeVisible();
    expect(read.filter((id) => id === "lead-1")).toHaveLength(1);
    window.history.replaceState(null, "", "#/crew/activity?repo=p-app&goal=lead-8");
    await user.click(screen.getByRole("button", { name: "Reviewer" }));
    expect(window.location.hash).toBe("#/crew/activity?filter=reviewer&project=p-app&goal=lead-8");
    expect(screen.getByRole("button", { name: "Open evidence for Reviewer" })).toBeVisible();
    expect(screen.getByText("Finished 1")).toBeVisible();
    expect(screen.queryByRole("region", { name: "Parallel runs" })).toBeNull();
    await user.click(screen.getByRole("button", { name: "All" }));
    expect(window.location.hash).toBe("#/crew/activity?project=p-app&goal=lead-8");
    expect(await screen.findByRole("heading", { name: "Improve invoice exports" })).toBeVisible();
    view.rerender(<CrewActivityTab project={project("p-notes", "Notes", false)} bgRead={null} />);
    expect(screen.queryByRole("region", { name: "Parallel runs" })).toBeNull();
  });

  it("follows the reported offset, keeps previous assignments, and deduplicates overlapping task pages", async () => {
    const user = userEvent.setup();
    const crew = { id: "flow", label: "Test team", tasks: 2, finished: 1, updated_at: "2026-11-08T10:00:00Z" };

    const task = (id: string): FlowTaskRow => ({
      id, name: `Inspect ${id}`, kind: "review", owner: "Dana", state: "passed", could_not_start: false,
      round: 1, resumed: false, cells: [], created_at: crew.updated_at, updated_at: crew.updated_at,
    });
    const read = vi.spyOn(flowApi, "tasks").mockImplementation(async ({ offset }) => ({
      crew: crew.id, counts: { all: 2, passed: 1, needs_you: 0, reviewing: 0, failed: 0 },
      tasks: offset === 0 ? [task("new")] : [task("new"), task("older")],
      next_offset: offset === 0 ? 17 : null, total: 2, truncated: false,
    }));
    window.history.replaceState(null, "", "#/crew/review?project=p-app");
    const view = (updated_at: string) => <CrewActivityTab project={project("p-app", "App")} bgRead={null} initialFilter="reviewer"
      flowCrews={{ status: "ready", data: [{ ...crew, updated_at }], error: null, refreshing: false,
        reload: vi.fn(), reloadNow: vi.fn(), refreshQuietly: vi.fn(), setData: vi.fn(),
      }} />;
    const { rerender } = render(view(crew.updated_at));
    const all = screen.getByRole("button", { name: "All" });
    const reviewer = screen.getByRole("button", { name: "Reviewer" });
    expect(await screen.findByText("No Reviewer runs in loaded activity")).toBeVisible();
    expect(reviewer).toHaveAttribute("aria-pressed", "true");
    expect(screen.queryByText("Inspect new")).toBeNull();
    await user.click(all);
    expect(all).toHaveAttribute("aria-pressed", "true");
    expect(window.location.hash).toBe("#/crew/activity?project=p-app");
    expect(await screen.findByText("Inspect new")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Load older" }));
    expect(await screen.findByText("Inspect older")).toBeVisible();
    expect(screen.getAllByText("Inspect new")).toHaveLength(1);
    expect(read.mock.calls.map(([query]) => query.offset)).toEqual([0, 17]);
    await user.click(reviewer);
    expect(screen.queryByText("Inspect older")).toBeNull();
    await user.click(all);
    expect(screen.getByText("Inspect older")).toBeVisible();
    expect(read.mock.calls.map(([query]) => query.offset)).toEqual([0, 17]);
    rerender(view("2026-11-08T10:10:00Z"));
    expect(screen.getByText("Inspect older")).toBeVisible();
    await waitFor(() => expect(read.mock.calls.map(([query]) => query.offset)).toEqual([0, 17, 0, 17]));
    await waitFor(() => expect(screen.queryByText(/Updating activity/)).toBeNull());
    expect(screen.getByText("Inspect older")).toBeVisible();
    expect(screen.queryByRole("button", { name: "Load older" })).toBeNull();
  });

  it("renders honest API error state instead of empty state when flowCrews fails, and shows partial error alert when rows exist", async () => {
    mock.reset("crew-empty");
    mock.fail("/api/crew/flow/crews", 4, 503, "unavailable", "Flow service unavailable.");
    const user = userEvent.setup();
    const { unmount } = render(<CrewHome initialTab="activity" />);

    expect(await screen.findByText("Can’t read crew activity")).toBeVisible();
    expect(screen.getByText("Flow service unavailable.")).toBeVisible();
    expect(screen.queryByText("No delegated runs yet")).toBeNull();
    expect(screen.getByRole("button", { name: "Retry" })).toBeVisible();
    unmount();

    const failingFlow: ReturnType<typeof useFlowCrews> = {
      status: "error",
      data: null,
      error: new ApiFailure("unavailable", "Flow read failed.", 503),
      refreshing: false,
      reload: vi.fn(),
      reloadNow: vi.fn(),
      refreshQuietly: vi.fn(),
      setData: vi.fn(),
    };

    const bgRead: BackgroundRead = {
      crews: [
        {
          id: "bg-rev",
          project_id: "p-app",
          name: "PR review gate",
          template: "fix_failing_ci",
          trigger: { kind: "ci_failure", workflow: "ci.yml", branch: "main" },
          budget: { turns: 40, minutes: 60 },
          daily: { runs: 2, turns: 80 },
          enabled: true,
          state: "running",
          reviews_waiting: 0,
          daily_budget_reached: false,
          created_at: "2026-11-01T10:00:00Z",
          updated_at: "2026-11-07T14:00:00Z",
        },
      ],
      total: 1,
      runs: {
        "bg-rev": [
          {
            id: "run-1",
            crew_id: "bg-rev",
            state: "running",
            turns_spent: 2,
            minutes_spent: 3,
            budget: { turns: 40, minutes: 60 },
            review_waiting: false,
            daily_budget_reached: false,
            started_at: "2026-11-07T14:00:00Z",
            updated_at: "2026-11-07T14:03:00Z",
          },
        ],
      },
      watches: {},
    };

    render(
      <CrewActivityTab
        project={project("p-app", "orbyn-engineering", true)}
        flowCrews={failingFlow}
        bgRead={bgRead}
      />,
    );

    expect(screen.getByText("Flow read failed.")).toBeVisible();
    expect(screen.getByText("PR review gate")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(failingFlow.reload).toHaveBeenCalledTimes(1);
  });

  it("shows Reviewer ledger, filters to Reviewer, and surfaces Fix Reviewer model on failed runs", async () => {
    const user = userEvent.setup();
    window.location.hash = "#/crew/activity?filter=reviewer";
    const bgRead: BackgroundRead = {
      crews: [
        {
          id: "bg-rev",
          project_id: "p-app",
          name: "PR review gate",
          template: "fix_failing_ci",
          trigger: { kind: "ci_failure", workflow: "ci.yml", branch: "main" },
          budget: { turns: 40, minutes: 60 },
          daily: { runs: 2, turns: 80 },
          enabled: true,
          state: "stopped",
          reviews_waiting: 1,
          daily_budget_reached: false,
          created_at: "2026-11-01T10:00:00Z",
          updated_at: "2026-11-07T14:00:00Z",
        },
      ],
      total: 1,
      runs: {
        "bg-rev": [
          {
            id: "run-rev-err",
            crew_id: "bg-rev",
            state: "stopped",
            stop_reason: "engine_error",
            turns_spent: 1,
            minutes_spent: 1,
            budget: { turns: 40, minutes: 60 },
            review_waiting: false,
            review_reason: "Reviewer model opus-unknown is not available.",
            daily_budget_reached: false,
            started_at: "2026-11-07T14:00:00Z",
            updated_at: "2026-11-07T14:01:00Z",
          },
        ],
      },
      watches: {},
    };

    render(
      <CrewActivityTab
        project={project("p-app", "orbyn-engineering", true)}
        bgRead={bgRead}
      />,
    );

    expect(screen.getByRole("button", { name: "Reviewer" })).toHaveAttribute("aria-pressed", "true");
    const ledger = screen.getByRole("region", { name: "Reviewer ledger" });
    expect(ledger).toHaveTextContent("Needs attention 1");
    expect(screen.getByText("Reviewer model opus-unknown is not available.")).toBeVisible();
    expect(screen.getByRole("link", { name: /^Fix Reviewer model:/ })).toHaveAttribute(
      "href",
      "#/crew/setup?project=p-app",
    );

    await user.click(screen.getByRole("button", { name: "All" }));
    expect(window.location.hash).toBe("#/crew/activity");
  });

  it("shows a graceful empty state on Activity when no runs exist", async () => {
    mock.reset("crew-empty");
    const user = userEvent.setup();
    render(<CrewHome />);
    await user.click(screen.getByRole("tab", { name: "Activity" }));
    expect(await screen.findByText("No delegated runs yet")).toBeVisible();
  });

  it("persists crew profile store changes and safely recovers from corrupted storage", async () => {
    useCrewProfiles.getState().setGlobal({ maxParallelBots: 5 });
    const raw = window.localStorage.getItem(CREW_PROFILES_STORAGE_KEY);
    expect(raw).not.toBeNull();
    expect(raw).toContain('"maxParallelBots":5');

    window.localStorage.setItem(CREW_PROFILES_STORAGE_KEY, "{not valid json");
    await useCrewProfiles.persist.rehydrate();
    expect(useCrewProfiles.getState().global.roles).toHaveLength(DEFAULT_CREW_ROLES.length);

    window.localStorage.setItem(
      CREW_PROFILES_STORAGE_KEY,
      JSON.stringify({ state: { global: { maxParallelBots: "bad", roles: "invalid" }, projects: null }, version: 0 }),
    );
    await useCrewProfiles.persist.rehydrate();
    expect(useCrewProfiles.getState().global.roles).toHaveLength(DEFAULT_CREW_ROLES.length);
  });

  it.each([["failed", "Failed"], ["stopped", "Stopped"]])("labels a %s task and only offers Retry for a refused start", async (state, label) => {
    const failedDetail: FlowTaskDetail = {
      crew: "crew-1",
      row: {
        id: "task-failed-only",
        name: "Build",
        kind: "implement",
        engine: "claude",
        owner: "Builder",
        state,
        could_not_start: false,
        resumed: false,
        round: 1,
        cells: [],
        created_at: "2026-11-07T10:00:00Z",
        updated_at: "2026-11-07T10:05:00Z",
      },
      brief: { purpose: "Fix tests", files: [], budget_turns: 20, budget_minutes: 15 },
      lanes: [],
      findings: [],
      gates: [],
      rounds: [],
      truncated: false,
    };
    const refusedDetail: FlowTaskDetail = {
      ...failedDetail,
      row: {
        ...failedDetail.row,
        id: "task-refused-start",
        name: "Refused task",
        state: "needs_person",
        could_not_start: true,
      },
    };
    const origFetch = globalThis.fetch;
    vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
      if (String(input).endsWith("/api/crew/flow/tasks/task-failed-only")) {
        return new Response(JSON.stringify(failedDetail), { status: 200 });
      }
      if (String(input).endsWith("/api/crew/flow/tasks/task-refused-start")) {
        return new Response(JSON.stringify(refusedDetail), { status: 200 });
      }
      return origFetch(input, init);
    });

    const { rerender } = render(
      <CrewTaskDetailDrawer
        taskId="task-failed-only" projectId="p-app"
        onClose={() => undefined}
      />,
    );
    expect(await screen.findByText("Fix tests")).toBeVisible();
    expect(screen.getByText(label, { exact: true })).toBeVisible();
    expect(screen.queryByRole("button", { name: "Retry" })).toBeNull();

    rerender(
      <CrewTaskDetailDrawer
        taskId="task-refused-start"
        projectId="p-app"
        onClose={() => undefined}
      />,
    );
    expect(await screen.findByRole("button", { name: "Retry" })).toBeVisible();
  });

  it("shows 'This task is no longer available' when reload returns 404 after prior data load", async () => {
    const user = userEvent.setup();
    render(
      <CrewTaskDetailDrawer
        taskId="task-redirect"
        projectId="p-app"
        onClose={() => undefined}
      />,
    );
    const dialog = await screen.findByRole("dialog", { name: "Use next in the auth redirect" });
    expect(await within(dialog).findByText("Use next when it points inside the app")).toBeVisible();

    mock.fail("/api/crew/flow/tasks/task-redirect", 1, 404, "not_found", "Missing task");
    await user.click(within(dialog).getByRole("button", { name: "Stop" }));

    expect(await within(dialog).findByText("This task is no longer available")).toBeVisible();
    expect(within(dialog).queryByText("Use next when it points inside the app")).toBeNull();
  });

  it("surfaces a partial failure for 503 and labels missing task sources without exposing raw 404s", async () => {
    mock.fail("/api/crew/flow/tasks", 2, 503, "unavailable", "Task service unavailable.");
    const first = render(
      <CrewActivityTab
        project={project("p-app", "orbyn-engineering", true)}
        bgRead={null}
      />,
    );
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Task service unavailable.");
    expect(within(alert).getByRole("button", { name: "Try again" })).toBeVisible();
    expect((await screen.findAllByText("Active team run")).length).toBeGreaterThan(0);
    first.unmount();

    mock.reset("crew");
    mock.fail("/api/crew/flow/tasks", 2, 404, "not_found", "Not found");
    render(
      <CrewActivityTab
        project={project("p-app", "orbyn-engineering", true)}
        bgRead={null}
      />,
    );
    expect((await screen.findAllByText("Active team run")).length).toBeGreaterThan(0);
    expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
    expect(screen.getByText(/sources? unavailable/)).toBeVisible();
  });

  it("disables Stop and Retry when remote === true with remote tooltip and aria-description", async () => {
    useConnection.setState({ crewPreview: true, remote: true });
    const refusedDetail: FlowTaskDetail = {
      crew: "crew-1",
      row: {
        id: "task-remote-test",
        name: "Remote check",
        kind: "implement",
        engine: "claude",
        owner: "Builder",
        state: "running",
        could_not_start: true,
        resumed: false,
        round: 1,
        cells: [],
        created_at: "2026-11-07T10:00:00Z",
        updated_at: "2026-11-07T10:05:00Z",
      },
      brief: { purpose: "Check remote disable", files: [], budget_turns: 20, budget_minutes: 15 },
      lanes: [],
      findings: [],
      gates: [],
      rounds: [],
      truncated: false,
    };
    const origFetch = globalThis.fetch;
    vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
      if (String(input).endsWith("/api/crew/flow/tasks/task-remote-test")) {
        return new Response(JSON.stringify(refusedDetail), { status: 200 });
      }
      return origFetch(input, init);
    });

    const tab = render(
      <CrewActivityTab
        project={project("p-app", "orbyn-engineering", true)}
        bgRead={null}
      />,
    );
    const list = await screen.findByRole("list", { name: "Crew activity" });
    const listStop = (await within(list).findAllByRole("button", { name: /^Stop:/ }))[0]!;
    expect(listStop).toBeDisabled();
    expect(listStop).toHaveAttribute("title", "Not available from another computer");
    expect(listStop).toHaveAttribute("aria-description", "Not available from another computer");
    tab.unmount();

    render(
      <CrewTaskDetailDrawer
        taskId="task-remote-test"
        projectId="p-app"
        onClose={() => undefined}
      />,
    );
    const dialog = await screen.findByRole("dialog", { name: "Remote check" });
    const drawerStop = within(dialog).getByRole("button", { name: "Stop" });
    const drawerRetry = within(dialog).getByRole("button", { name: "Retry" });
    expect(drawerStop).toBeDisabled();
    expect(drawerStop).toHaveAttribute("title", "Not available from another computer");
    expect(drawerStop).toHaveAttribute("aria-description", "Not available from another computer");
    expect(drawerRetry).toBeDisabled();
    expect(drawerRetry).toHaveAttribute("title", "Not available from another computer");
    expect(drawerRetry).toHaveAttribute("aria-description", "Not available from another computer");
  });

  it("renders qa and designer BotFace data-role attributes for tester and designer thread bots", async () => {
    const parent = makeThread("t-bots-1", "p-app", "Design and QA pass");
    useWorkspace.setState({ threads: { [parent.id]: parent } });
    const botsPayload: ThreadBotsResponse = {
      thread_id: parent.id,
      state: "dispatched",
      bots: [
        {
          thread_id: parent.id,
          bot_id: "bot-qa",
          bot_name: "QA",
          role: "tester",
          face_shape: "hex",
          face_color: "teal",
          state: "executing",
          status_label: "Running checks",
          active_task_id: null,
          queue_depth: 0,
        },
        {
          thread_id: parent.id,
          bot_id: "bot-des",
          bot_name: "Designer",
          role: "designer",
          face_shape: "squircle",
          face_color: "pink",
          state: "executing",
          status_label: "Polishing layout",
          active_task_id: null,
          queue_depth: 0,
        },
      ],
    };
    const origFetch = globalThis.fetch;
    vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
      if (String(input).endsWith(`/api/crew/threads/${parent.id}/bots`)) {
        return new Response(JSON.stringify(botsPayload), { status: 200 });
      }
      return origFetch(input, init);
    });

    const { container } = render(
      <CrewActivityTab
        project={project("p-app", "orbyn-engineering", true)}
        bgRead={null}
      />,
    );
    await waitFor(() => {
      expect(container.querySelector('.bf-root[data-role="qa"]')).not.toBeNull();
      expect(container.querySelector('.bf-root[data-role="designer"]')).not.toBeNull();
    });
  });

  it("includes settled and failed channel bots without giving Activity a second count", async () => {
    const parent = makeThread("t-settled", "p-app", "Ship login fix");
    useWorkspace.setState({ threads: { [parent.id]: parent } });
    mock.reset("crew-empty");
    const botsPayload: ThreadBotsResponse = {
      thread_id: parent.id,
      state: "idle",
      bots: [
        {
          thread_id: parent.id,
          bot_id: "build",
          bot_name: "Builder",
          role: "builder",
          face_shape: "hex",
          face_color: "blue",
          state: "dormant",
          status_label: "Done",
          active_task_id: null,
          queue_depth: 0,
          last_summary: "Implemented login redirect allow-list.",
          last_error: null,
        },
        {
          thread_id: parent.id,
          bot_id: "review",
          bot_name: "Reviewer",
          role: "reviewer",
          face_shape: "arch",
          face_color: "emerald",
          state: "dormant",
          status_label: "Failed",
          active_task_id: null,
          queue_depth: 0,
          last_summary: null,
          last_error: "Codex auth expired",
        },
        {
          thread_id: parent.id,
          bot_id: "research",
          bot_name: "Researcher",
          role: "researcher",
          face_shape: "circle",
          face_color: "violet",
          state: "executing",
          status_label: "Waiting on approval",
          active_task_id: null,
          queue_depth: 0,
          last_summary: null,
          last_error: null,
        },
        {
          thread_id: parent.id,
          bot_id: "chief",
          bot_name: "Chief of Staff",
          role: "architect",
          face_shape: "diamond",
          face_color: "amber",
          state: "dormant",
          status_label: "Idle",
          active_task_id: null,
          queue_depth: 0,
          last_summary: null,
          last_error: null,
        },
      ],
    };
    const built = buildActivityItems([], null, {
      threadBots: { [parent.id]: botsPayload.bots },
      threadTitles: { [parent.id]: parent.title },
    });
    expect(built).toHaveLength(3);
    expect(built.find((i) => i.botName === "Builder")).toMatchObject({
      plainStatus: "done",
      statusLabel: "Done",
      errorMessage: null,
    });
    expect(built.find((i) => i.botName === "Reviewer")).toMatchObject({
      plainStatus: "failed",
      statusLabel: "Failed",
      botState: "failed",
      errorMessage: "Codex auth expired",
    });
    expect(built.find((i) => i.botName === "Researcher")).toMatchObject({
      plainStatus: "waiting",
      statusLabel: "Waiting on you",
      botState: "waiting",
    });

    const origFetch = globalThis.fetch;
    vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
      if (String(input).endsWith(`/api/crew/threads/${parent.id}/bots`)) {
        return new Response(JSON.stringify(botsPayload), { status: 200 });
      }
      return origFetch(input, init);
    });

    const user = userEvent.setup();
    render(<CrewHome />);
    const activityTab = screen.getByRole("tab", { name: /^Activity/ });
    await user.click(activityTab);
    expect(activityTab).toHaveAccessibleName("Activity");

    const list = await screen.findByRole("list", { name: "Crew activity" });
    await waitFor(() => expect(within(list).getAllByRole("listitem")).toHaveLength(3));
    expect(within(list).getByText("Codex auth expired")).toBeVisible();
  });

  it("renders SemReviewCertificate in CrewActivityTab for git projects and omits it for non-git projects", async () => {
    vi.spyOn(semApi, "semCertify").mockResolvedValue({
      available: true,
      local_only: true,
      version: "0.30.1",
      range: "HEAD~1..HEAD",
      summary: { file_count: 1, added: 0, modified: 1, deleted: 0, renamed: 0, moved: 0, reordered: 0, total: 1 },
      changed_entities: [
        {
          entity_id: "e1",
          change_type: "modified",
          entity_type: "function",
          entity_name: "validateNextUrl",
          file_path: "web/src/auth/redirect.ts",
          old_file_path: null,
          old_entity_name: null,
          start_line: 14,
          end_line: 48,
          old_start_line: 14,
          old_end_line: 46,
          structural_change: true,
        },
      ],
      untouched_callers: [],
      affected_tests: ["web/src/auth/redirect.test.ts"],
      no_test_reaches: false,
      limits: null,
      fallback_reason: null,
    });

    const { rerender } = render(
      <CrewActivityTab
        project={project("p-app", "orbyn-engineering", true)}
        bgRead={null}
        bgError={null}
        activityData={{ items: [], flowTasksError: null, unavailable: 0, loading: false,
          hasMore: false, truncated: false, loadOlder: () => {}, reload: () => {} }}
      />,
    );

    const cert = await screen.findByRole("article", { name: "Review Certificate" });
    expect(await within(cert).findByText("validateNextUrl")).toBeInTheDocument();

    rerender(
      <CrewActivityTab
        project={project("p-notes", "local-notes", false)}
        bgRead={null}
        bgError={null}
        activityData={{ items: [], flowTasksError: null, unavailable: 0, loading: false,
          hasMore: false, truncated: false, loadOlder: () => {}, reload: () => {} }}
      />,
    );

    expect(screen.queryByRole("article", { name: "Review Certificate" })).toBeNull();
  });
});
