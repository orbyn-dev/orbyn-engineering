import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { EngineStatus, Project, Thread } from "../../../../api/types";
import { useConnection } from "../../../../product/state/connection";
import { DRAFT_KEY, useDraftStore } from "../../../../product/state/draftStore";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { toWireProjectProfile } from "../../../crew/home/crewProfileCodec";
import { DEFAULT_CREW_GLOBAL, useCrewProfiles } from "../../../crew/home/crewProfileStore";
import { readDraftCrewState } from "../../../crew";
import { clearInitialThreadModes } from "../../../thread";
import { api } from "../../api";
import { useDraftCrewControls } from "../DraftCrewControls";
import { DraftView } from "../index";

describe("DraftCrew missing Chief and specialist-only Solo", () => {
  beforeEach(() => {
    window.location.hash = "#/";
    vi.spyOn(globalThis, "fetch").mockRejectedValue(new Error("offline"));
    useConnection.setState({ crewPreview: true });
    useCrewProfiles.setState({
      global: structuredClone(DEFAULT_CREW_GLOBAL),
      projects: {},
    });
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("offers Solo for specialist-only ready projects while keeping failed, invalid, and disabled Chief distinct", async () => {
    const specialistOnly = {
      project_id: "p-spec",
      state: "ready",
      default_thread_mode: "team",
      roster: [{ id: "builder", enabled: true, provider: "codex", model: "default", effort: "high" }],
    };
    vi.mocked(fetch).mockImplementation(async () => Response.json(specialistOnly));
    expect(await readDraftCrewState("p-spec")).toEqual({ status: "ready", chief: null });

    function SpecControls() {
      const crew = useDraftCrewControls("p-spec", false);
      return <>{crew.modeToggle}{crew.setupBanner}<span data-testid="blocked">{String(crew.setupBlocked)}</span></>;
    }
    const view = render(<SpecControls />);
    const solo = await screen.findByRole("tab", { name: "Solo" });
    expect(solo).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tab", { name: "Team" })).toBeDisabled();
    expect(screen.getByRole("tab", { name: "Team" })).toHaveAttribute("title", "Configure Chief of Staff for this project to use Team mode");
    expect(screen.queryByRole("status")).toBeNull();
    expect(screen.getByTestId("blocked")).toHaveTextContent("false");
    view.unmount();

    for (const bad of [
      { ...specialistOnly, roster: [] },
      { ...specialistOnly, roster: [{ id: "builder", enabled: true, provider: "   ", model: "default", effort: "high" }] },
      { ...specialistOnly, roster: [{ id: "builder", enabled: true, provider: "codex" }] },
      { ...specialistOnly, roster: [{ enabled: true, provider: "codex", model: "default", effort: "high" }] },
      { ...specialistOnly, roster: "invalid" },
      { ...specialistOnly, state: "invalid" },
      { ...specialistOnly, project_id: "other" },
      { ...specialistOnly, roster: [{ id: "chief", enabled: false, provider: "claude", model: "sonnet", effort: "high" }, ...specialistOnly.roster] },
    ]) {
      vi.mocked(fetch).mockResolvedValueOnce(Response.json(bad));
      await expect(readDraftCrewState("p-spec")).rejects.toThrow(/unavailable/);
    }
    vi.mocked(fetch).mockRejectedValueOnce(new Error("offline"));
    await expect(readDraftCrewState("p-spec")).rejects.toThrow();

    // Failed reads and a disabled Chief show an error banner that blocks sending, not matching Solos.
    vi.mocked(fetch).mockRejectedValueOnce(new Error("offline"));
    const failed = render(<SpecControls />);
    expect(await screen.findByRole("status")).toHaveTextContent(/Chief of Staff is unavailable/);
    expect(within(screen.getByRole("status")).getByRole("button", { name: "Retry" })).toBeVisible();
    expect(screen.getByTestId("blocked")).toHaveTextContent("true");
    failed.unmount();

    // A disabled Chief is an error banner that blocks sending, not a missing-Chief Solo roster.
    vi.mocked(fetch).mockResolvedValue(Response.json({
      ...specialistOnly,
      roster: [{ id: "chief", enabled: false, provider: "claude", model: "sonnet", effort: "high" }, ...specialistOnly.roster],
    }));
    const blocked = render(<SpecControls />);
    expect(await screen.findByRole("status")).toHaveTextContent(/Chief of Staff is unavailable/);
    expect(screen.getByTestId("blocked")).toHaveTextContent("true");
    expect(screen.queryByRole("tab", { name: "Team" })).toBeNull();
    blocked.unmount();
  });

  it("sends a new thread in Solo mode for a ready specialist-only project without a Chief", async () => {
    vi.restoreAllMocks();
    clearInitialThreadModes();
    const mock = installMockFetch();
    const project: Project = {
      id: "p-app", name: "orbyn-app", path: "/repo", trusted: true,
      is_git: false, created_at: "2026-12-08T00:00:00Z", managed: false, scratch: false,
    };
    const claude = { id: "claude", name: "Claude Code", installed: true, auth: "logged_in", capabilities: { managed: true, permission_modes: ["supervised", "full_access"] } } as unknown as EngineStatus;
    const readyProfile = { ...useCrewProfiles.getState().getProjectProfile(project.id), status: "ready" as const, defaultThreadMode: "team" as const };
    mock.crewChannel.handle("PUT", `/api/crew/projects/${project.id}/profile`, {
      ...toWireProjectProfile(readyProfile, DEFAULT_CREW_GLOBAL),
      default_thread_mode: "team",
      roster: [{ id: "builder", name: "Builder", role: "builder", enabled: true, provider: "claude", model: "sonnet-4-6", effort: "high", worktree_isolated: true }],
    });
    useConnection.setState({ crewPreview: true });
    useWorkspace.setState({ projects: { data: [project], error: null, loading: false }, engines: { data: [claude], error: null, loading: false }, threads: {} });
    useCrewProfiles.setState({ global: structuredClone(DEFAULT_CREW_GLOBAL), projects: { [project.id]: readyProfile } });
    useDraftStore.setState({ files: [], snapShots: [] });
    useUi.getState().setDraft(DRAFT_KEY, "Ship solo");
    const madeThread: Thread = {
      id: "th-solo-1", project_id: project.id, title: "New thread", engine: "claude",
      model: "sonnet-4-6", effort: "high", options: {}, cwd: "/repo", worktree: null,
      skill_profile: null, active_run: null, last_run_state: null,
      created_at: "2026-12-08T00:00:00Z", updated_at: "2026-12-08T00:00:00Z", scratch: false,
    };
    const createSpy = vi.spyOn(api, "createThread").mockResolvedValue(madeThread);
    const startRunSpy = vi.spyOn(api, "startRun").mockResolvedValue({ id: "run-solo-1" } as Awaited<ReturnType<typeof api.startRun>>);
    const channelBodies: unknown[] = [];
    const baseFetch = globalThis.fetch;
    vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.includes("/channel/post")) {
        channelBodies.push(init?.body ? JSON.parse(String(init.body)) : null);
        return Response.json({ target: { kind: "cos_direct" }, stale_reasons: [] });
      }
      return baseFetch(input, init);
    });
    const user = userEvent.setup();
    render(<DraftView projectId={project.id} />);
    const sendBtn = await screen.findByRole("button", { name: "Send" });
    await waitFor(() => expect(sendBtn).toBeEnabled());
    expect(screen.getByRole("tab", { name: "Team" })).toBeDisabled();
    expect(screen.getByRole("tab", { name: "Solo" })).toHaveAttribute("aria-selected", "true");
    expect(screen.queryByRole("status")).toBeNull();
    await user.click(sendBtn);
    await waitFor(() => expect(startRunSpy).toHaveBeenCalledTimes(1));
    expect(createSpy).toHaveBeenCalledWith(expect.objectContaining({ engine: "claude" }));
    expect(channelBodies[0]).toMatchObject({ mode: "solo" });
    expect(startRunSpy).toHaveBeenCalledWith(madeThread.id, "Ship solo", [], expect.anything());
  });

  it("stops pending Team send for review without rerouting or losing draft text or attachments when Chief disappears", async () => {
    vi.restoreAllMocks();
    const mock = installMockFetch();
    const project: Project = {
      id: "p-app", name: "orbyn-app", path: "/repo", trusted: true,
      is_git: false, created_at: "2026-12-08T00:00:00Z", managed: false, scratch: false,
    };
    const claude = { id: "claude", name: "Claude Code", installed: true, auth: "logged_in", capabilities: { managed: true, permission_modes: ["supervised", "full_access"] } } as unknown as EngineStatus;
    const readyProfile = { ...useCrewProfiles.getState().getProjectProfile(project.id), status: "ready" as const, defaultThreadMode: "team" as const };
    const chiefWire = { ...toWireProjectProfile(readyProfile, DEFAULT_CREW_GLOBAL), default_thread_mode: "team" as const, roster: [{ id: "chief", enabled: true, provider: "claude", model: "sonnet-4-6", effort: "high" }] };
    mock.crewChannel.handle("PUT", `/api/crew/projects/${project.id}/profile`, chiefWire);
    useConnection.setState({ crewPreview: true });
    useWorkspace.setState({ projects: { data: [project], error: null, loading: false }, engines: { data: [claude], error: null, loading: false }, threads: {} });
    useCrewProfiles.setState({ global: structuredClone(DEFAULT_CREW_GLOBAL), projects: { [project.id]: readyProfile } });
    const file = new File(["keep"], "plan.md", { type: "text/markdown" });
    useDraftStore.setState({ files: [file], snapShots: [] });
    useUi.getState().setDraft(DRAFT_KEY, "Ship with team");
    const createSpy = vi.spyOn(api, "createThread");
    const user = userEvent.setup();
    render(<DraftView projectId={project.id} />);
    await waitFor(() => expect(screen.getByRole("tab", { name: "Team" })).toHaveAttribute("aria-selected", "true"));
    mock.crewChannel.handle("PUT", `/api/crew/projects/${project.id}/profile`, {
      ...chiefWire,
      roster: [{ id: "builder", name: "Builder", role: "builder", enabled: true, provider: "claude", model: "sonnet-4-6", effort: "high", worktree_isolated: true }],
    });
    await user.click(screen.getByRole("button", { name: "Send" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/Chief of Staff.*Review/i);
    expect(createSpy).not.toHaveBeenCalled();
    expect(useUi.getState().drafts[DRAFT_KEY]).toBe("Ship with team");
    expect(useDraftStore.getState().files).toEqual([file]);
    expect(screen.getByRole("tab", { name: "Solo" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("tab", { name: "Team" })).toBeDisabled();
  });
});
