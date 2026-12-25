import { render, renderHook, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import type { Project, Thread } from "../../../../api/types";
import type { DelegatedBotSummary as WireDelegatedBotSummary } from "../../../../generated/DelegatedBotSummary";
import { useConnection } from "../../../../product/state/connection";
import { useModelStore } from "../../../../product/state/modelStore";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { BotSessionPanel } from "../../../thread/crew/BotSessionPanel";
import { ThreadDelegationCard } from "../../../thread/crew/ThreadDelegationCard";
import { useThreadBotPanelTabs } from "../../../thread/crew/useThreadBotPanelTabs";
import { useThreadBots } from "../../../workspace/sidebar/threadBots";
import { useBotSessionFocus } from "../../bot-faces";
import { CrewSetupRoleTable } from "../../home/CrewSetupRoleTable";
import { CrewTeamTab } from "../../home/CrewTeamTab";
import { fromWireGlobalSettings, fromWireProjectProfile, toWireGlobalSettings, toWireProjectProfile } from "../../home/crewProfileCodec";
import { sanitizeGlobal } from "../../home/crewProfileSanitize";
import {
  CREW_PROFILES_STORAGE_KEY,
  DEFAULT_CREW_GLOBAL,
  DEFAULT_CREW_MODEL,
  buildDefaultProjectProfile,
  resolveConfiguredFaceStyle,
  useCrewProfiles,
  useCrewProfileWrites,
} from "../../home/crewProfileStore";
import type { TeamSnapshot } from "../../home/useCrewTeamPresence";
import { CrewSettingsPage } from "../CrewSettingsPage";

const makeProject = (id: string, name: string): Project => ({
  id,
  name,
  path: `/workspace/${name}`,
  trusted: true,
  is_git: true,
  created_at: "2026-01-01T00:00:00Z",
  managed: false,
  scratch: false,
});

const emptyTeam: TeamSnapshot = {
  presence: {},
  sessions: [],
  lastActivity: [],
  results: [],
  reactions: {},
  connection: null,
  pending: false,
  unavailable: false,
  retry: () => undefined,
};

let mock: MockApi;

beforeEach(() => {
  mock = installMockFetch();
  mock.reset("crew");
  window.localStorage.removeItem(CREW_PROFILES_STORAGE_KEY);
  useCrewProfileWrites.setState(new Map(), true);
  useModelStore.setState({ byEngine: {}, loading: {}, errors: {} });
  useUi.setState({ botFaceStyle: "mochi", botAnimations: true, botAnimMode: "subtle" });
  useCrewProfiles.setState({
    global: {
      ...DEFAULT_CREW_GLOBAL,
      roles: DEFAULT_CREW_GLOBAL.roles.map((role) => ({ ...role })),
    },
    projects: {},
  });
  useWorkspace.setState({
    projects: {
      data: [makeProject("p-app", "orbyn-app")],
      error: null,
      loading: false,
    },
    engines: { data: [], error: null, loading: false },
  });
});

describe("Crew bot face style persistence & pickers", () => {
  it("defaults to mochi, persists defaultFaceStyle via PUT /api/crew/settings, syncs useUi, updates uncustomized roles, preserves per-bot overrides, and applies to new bots", async () => {
    const user = userEvent.setup();
    expect(useCrewProfiles.getState().global.defaultFaceStyle).toBe("mochi");
    expect(useUi.getState().botFaceStyle).toBe("mochi");

    // Pre-customize Builder to "pixel" while others remain "mochi"
    useCrewProfiles.getState().updateGlobalRole("build", { faceStyle: "pixel" });

    render(<CrewSettingsPage />);
    const picker = screen.getByRole("radiogroup", { name: "Bot face style" });
    await user.click(within(picker).getByRole("radio", { name: "Ahoge" }));

    await waitFor(() => {
      expect(useCrewProfiles.getState().global.defaultFaceStyle).toBe("ahoge");
      expect(useUi.getState().botFaceStyle).toBe("ahoge");
    });

    const rolesAfter = useCrewProfiles.getState().global.roles;
    expect(rolesAfter.find((r) => r.id === "chief")?.faceStyle).toBe("ahoge");
    expect(rolesAfter.find((r) => r.id === "review")?.faceStyle).toBe("ahoge");
    // Builder kept its explicit per-bot override
    expect(rolesAfter.find((r) => r.id === "build")?.faceStyle).toBe("pixel");

    await waitFor(() => {
      const wire = mock.crewChannel.handle("GET", "/api/crew/settings")?.body as Record<string, unknown>;
      expect(wire.default_face_style).toBe("ahoge");
    });

    await user.click(screen.getByRole("button", { name: "+ Add custom role" }));
    await user.click(screen.getByRole("button", { name: "Add role" }));
    const added = useCrewProfiles.getState().global.roles.at(-1);
    expect(added?.faceStyle).toBe("ahoge");
  });

  it("updates per-bot faceStyle via BotFaceStyleButton in CrewTemplateTable and marks project overrides in wireMatchesDefaults", async () => {
    const user = userEvent.setup();
    render(<CrewSettingsPage />);

    // Select per-project scope
    const scopeBar = screen.getByRole("region", { name: "Settings scope" });
    await user.click(within(scopeBar).getByRole("button", { name: "Applying settings for" }));
    await user.click(screen.getByRole("option", { name: "orbyn-app" }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Save team setup" })).toBeEnabled());

    const trigger = screen.getByRole("button", { name: /Change face style for Builder/ });
    await user.click(trigger);
    const dialog = screen.getByRole("dialog", { name: "Face style for Builder" });
    await user.click(within(dialog).getByRole("radio", { name: "Cap Baby" }));
    await user.click(screen.getByRole("button", { name: "Save team setup" }));

    await waitFor(() => {
      const proj = useCrewProfiles.getState().projects["p-app"];
      expect(proj?.useGlobalDefaults).toBe(false);
      expect(proj?.roles.find((r) => r.id === "build")?.faceStyle).toBe("cap_baby");
    });

    // Verify wire round-trip preserves useGlobalDefaults: false when only face_style differs from global
    const customProfile = useCrewProfiles.getState().projects["p-app"]!;
    const wire = toWireProjectProfile(customProfile, DEFAULT_CREW_GLOBAL);
    expect(wire.roster.find((b) => b.id === "build")?.face_style).toBe("cap_baby");
    const decoded = fromWireProjectProfile(wire, DEFAULT_CREW_GLOBAL);
    expect(decoded.useGlobalDefaults).toBe(false);
    expect(decoded.roles.find((r) => r.id === "build")?.faceStyle).toBe("cap_baby");
  });

  it("updates role faceStyle via BotFaceStyleButton in CrewSetupRoleTable", async () => {
    const user = userEvent.setup();
    const updates: Array<{ id: string; faceStyle?: string }> = [];
    render(
      <CrewSetupRoleTable
        roles={DEFAULT_CREW_GLOBAL.roles}
        providerOptions={["Claude SDK", "Codex"]}
        byEngine={{}}
        animated={false}
        liveModelsFor={() => undefined}
        onUpdateRole={(id, patch) => updates.push({ id, faceStyle: patch.faceStyle })}
        onRemoveRole={() => undefined}
      />,
    );

    await user.click(screen.getByRole("button", { name: /Change face style for Chief of Staff/ }));
    const dialog = screen.getByRole("dialog", { name: "Face style for Chief of Staff" });
    await user.click(within(dialog).getByRole("radio", { name: "Coffee Hoodie" }));
    expect(updates).toEqual([{ id: "chief", faceStyle: "coffee_hoodie" }]);
  });

  it("propagates configured faceStyle through CrewTeamTab, BotSessionPanel, and ThreadDelegationCard", () => {
    const profile = buildDefaultProjectProfile("p-app", DEFAULT_CREW_GLOBAL, "ready");
    profile.useGlobalDefaults = false;
    profile.roles = profile.roles.map((r) =>
      r.id === "chief" ? { ...r, faceStyle: "baby_boss" } : r.id === "build" ? { ...r, faceStyle: "doodle" } : r,
    );
    useCrewProfiles.setState({ projects: { "p-app": profile } });

    const { container: teamContainer } = render(
      <CrewTeamTab
        projectId="p-app"
        projects={[makeProject("p-app", "orbyn-app")]}
        team={emptyTeam}
        needs={undefined}
        onReviewRequest={() => undefined}
        onOpenSession={() => undefined}
        onEditRole={() => undefined}
        onSetupProject={() => undefined}
      />,
    );
    expect(teamContainer.querySelector('.bf-root[data-role="chief_of_staff"]')).toHaveAttribute("data-face-style", "baby_boss");
    expect(teamContainer.querySelector('.bf-root[data-role="builder"]')).toHaveAttribute("data-face-style", "doodle");

    const bot: WireDelegatedBotSummary = {
      thread_id: "t-1",
      bot_id: "build",
      bot_name: "Builder",
      role: "builder",
      face_shape: "hex",
      face_style: "peek_a_boo",
      face_color: "blue",
      state: "executing",
      status_label: "Building",
      queue_depth: 0,
    };

    const { container: panelContainer } = render(
      <BotSessionPanel bot={bot} threadId="t-1" projectId="p-app" />,
    );
    expect(panelContainer.querySelector('.bf-root[data-role="builder"]')).toHaveAttribute("data-face-style", "peek_a_boo");

    const { container: cardContainer } = render(
      <ThreadDelegationCard bots={[bot]} onSelectBot={() => undefined} />,
    );
    expect(cardContainer.querySelector('.bf-root[data-role="builder"]')).toHaveAttribute("data-face-style", "peek_a_boo");

    // Omitted wire face_style normalizes to "mochi" even if global ui botFaceStyle is non-mochi
    useUi.setState({ botFaceStyle: "ahoge" });
    const omittedStyleBot: WireDelegatedBotSummary = { ...bot, face_style: undefined };
    const { container: omittedCard } = render(
      <ThreadDelegationCard bots={[omittedStyleBot]} onSelectBot={() => undefined} />,
    );
    expect(omittedCard.querySelector('.bf-root[data-role="builder"]')).toHaveAttribute("data-face-style", "mochi");
  });

  it("respects !useGlobalDefaults when reverting project profiles to global styles across BotSessionPanel, useThreadBotPanelTabs, and buildSubagentSnapshot", () => {
    useConnection.setState({ crewPreview: true });
    useBotSessionFocus.getState().clear();
    const globalWithAhoge = {
      ...DEFAULT_CREW_GLOBAL,
      defaultFaceStyle: "ahoge" as const,
      roles: DEFAULT_CREW_GLOBAL.roles.map((r) => ({ ...r, faceStyle: "ahoge" as const })),
    };
    const projectWithOverride = {
      ...buildDefaultProjectProfile("p-app", globalWithAhoge, "ready"),
      useGlobalDefaults: false,
      roles: globalWithAhoge.roles.map((r) =>
        r.id === "build" ? { ...r, faceStyle: "pixel" as const } : r,
      ),
    };
    useCrewProfiles.setState({
      global: globalWithAhoge,
      projects: { "p-app": projectWithOverride },
    });

    const parentThread: Thread = {
      id: "parent-1",
      project_id: "p-app",
      title: "Parent",
      engine: "claude",
      model: "default",
      created_at: "2026-01-01T00:00:00Z",
      updated_at: "2026-01-01T00:00:00Z",
      active_run: null,
      last_run_state: null,
    } as unknown as Thread;
    const childThread: Thread = {
      ...parentThread,
      id: "child-build",
      title: "Crew @build",
      lifecycle: { relation: "subagent", parent_thread_id: "parent-1" },
    } as unknown as Thread;
    useWorkspace.setState({ threads: { "parent-1": parentThread, "child-build": childThread } });

    const { result: sidebarBots, rerender: rerenderSidebar } = renderHook(
      ({ threads }: { threads: readonly Thread[] }) => useThreadBots(threads, true),
      { initialProps: { threads: [parentThread, childThread] } },
    );
    expect(sidebarBots.current.byThread.get("parent-1")?.find((b) => b.id === "build")?.faceStyle).toBe("pixel");

    const { result: panelTabs } = renderHook(() =>
      useThreadBotPanelTabs({
        threadId: "parent-1",
        thread: parentThread,
        bots: [],
        onRefreshThread: async () => undefined,
      }),
    );
    const tabIcon = panelTabs.current.botTabMeta("build")?.icon;
    const { container: tabIconBefore } = render(<>{tabIcon}</>);
    expect(tabIconBefore.querySelector(".bf-root")).toHaveAttribute("data-face-style", "pixel");

    // Reset project back to useGlobalDefaults: true while stale project.roles still hold "pixel"
    useCrewProfiles.setState((state) => ({
      projects: {
        ...state.projects,
        "p-app": { ...projectWithOverride, useGlobalDefaults: true },
      },
    }));

    expect(resolveConfiguredFaceStyle(useCrewProfiles.getState().global, useCrewProfiles.getState().projects["p-app"], "builder", "build")).toBe("ahoge");
    rerenderSidebar({ threads: [parentThread, childThread] });
    expect(sidebarBots.current.byThread.get("parent-1")?.find((b) => b.id === "build")?.faceStyle).toBe("ahoge");
    const { container: tabIconAfter } = render(<>{panelTabs.current.botTabMeta("build")?.icon}</>);
    expect(tabIconAfter.querySelector(".bf-root")).toHaveAttribute("data-face-style", "ahoge");

    const omittedBot: WireDelegatedBotSummary = {
      thread_id: "parent-1",
      bot_id: "build",
      bot_name: "Builder",
      role: "builder",
      face_shape: "hex",
      face_color: "blue",
      state: "executing",
      status_label: "Building",
      queue_depth: 0,
    };
    const { container: panelAfter } = render(
      <BotSessionPanel bot={omittedBot} threadId="parent-1" projectId="p-app" />,
    );
    expect(panelAfter.querySelector('.bf-root[data-role="builder"]')).toHaveAttribute("data-face-style", "ahoge");
  });

  it("falls back to global defaultFaceStyle in fromWireProjectProfile and sanitizeGlobal", () => {
    const globalWithDoodle = {
      ...DEFAULT_CREW_GLOBAL,
      defaultFaceStyle: "doodle" as const,
      roles: DEFAULT_CREW_GLOBAL.roles.map((r) => ({ ...r, faceStyle: "doodle" as const })),
    };
    const wire = toWireProjectProfile(buildDefaultProjectProfile("p-app", globalWithDoodle, "ready"), globalWithDoodle);
    wire.roster = wire.roster.map((b) => ({ ...b, face_style: undefined }));
    const decoded = fromWireProjectProfile(wire, globalWithDoodle);
    expect(decoded.roles.every((r) => r.faceStyle === "doodle")).toBe(true);

    const sanitized = sanitizeGlobal(
      {
        defaultFaceStyle: "cap_baby",
        roles: [{ id: "chief", role: "chief", name: "Chief", provider: "Claude SDK", model: "default" }],
      },
      DEFAULT_CREW_GLOBAL,
      () => DEFAULT_CREW_MODEL,
    );
    expect(sanitized.defaultFaceStyle).toBe("cap_baby");
    expect(sanitized.roles[0]?.faceStyle).toBe("cap_baby");
  });

  it("preserves user-selected baby_boss across wire hydration and localStorage rehydration", () => {
    useCrewProfiles.getState().setGlobal({ defaultFaceStyle: "baby_boss" });
    const chosen = useCrewProfiles.getState().global;
    expect(chosen.defaultFaceStyle).toBe("baby_boss");
    expect(chosen.defaultFaceStyleExplicit).toBe(true);

    const hydrated = fromWireGlobalSettings(toWireGlobalSettings(chosen), DEFAULT_CREW_GLOBAL);
    expect(hydrated.defaultFaceStyle).toBe("baby_boss");
    expect(hydrated.roles.every((r) => r.faceStyle === "baby_boss")).toBe(true);

    const rehydrated = sanitizeGlobal(hydrated, DEFAULT_CREW_GLOBAL, () => DEFAULT_CREW_MODEL);
    expect(rehydrated.defaultFaceStyle).toBe("baby_boss");
    expect(rehydrated.roles.every((r) => r.faceStyle === "baby_boss")).toBe(true);
  });
});
