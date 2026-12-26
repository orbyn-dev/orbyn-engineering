import { act, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { EngineModels, EngineStatus, Project, Thread } from "../../../api/types";
import { useConnection } from "../../../product/state/connection";
import { DRAFT_KEY, useDraftStore } from "../../../product/state/draftStore";
import { useModelStore } from "../../../product/state/modelStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { DEFAULT_CREW_GLOBAL, useCrewProfiles } from "../../crew/home/crewProfileStore";
import { toWireProjectProfile } from "../../crew/home/crewProfileCodec";
import { readDraftCrewState } from "../../crew";
import { clearInitialThreadModes, getRememberedThreadMode } from "../../thread";
import { api } from "../api";
import { useDraftCrewControls } from "./DraftCrewControls";
import { DraftView } from "./index";

describe("DraftCrewControls", () => {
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

  it("hides Chief avatar and toggle when crew is disabled or in scratch, and renders them when crewEnabled", async () => {
    function Scratch() { return useDraftCrewControls(null, false).modeToggle; }
    const scratch = render(<Scratch />);
    expect(scratch.container.querySelector('[data-role="chief_of_staff"]')).toBeNull();
    expect(screen.queryByTitle("Chief of Staff")).toBeNull();
    expect(screen.queryByRole("tab")).toBeNull();
    expect(fetch).not.toHaveBeenCalled();
    scratch.unmount();

    useConnection.setState({ crewPreview: false });
    function Disabled() { return useDraftCrewControls("a", false).modeToggle; }
    const disabled = render(<Disabled />);
    expect(disabled.container.querySelector('[data-role="chief_of_staff"]')).toBeNull();
    expect(fetch).not.toHaveBeenCalled();
    disabled.unmount();

    useConnection.setState({ crewPreview: true });
    vi.mocked(fetch).mockResolvedValueOnce(Response.json({ project_id: "a", state: "unconfigured" }));
    function Enabled() { return useDraftCrewControls("a", false).modeToggle; }
    const enabled = render(<Enabled />);
    expect(enabled.container.querySelector('[data-role="chief_of_staff"]')).toHaveAccessibleName("Chief of Staff");
    expect(await screen.findByRole("tab", { name: "Solo" })).toBeVisible();
  });

  it("styles setupBanner with inline banner classes and a small Button for Retry", async () => {
    let fail = true;
    vi.mocked(fetch).mockImplementation(async () => {
      if (fail) throw new Error("offline");
      return Response.json({ project_id: "a", state: "unconfigured" });
    });
    function Banner() { return useDraftCrewControls("a", false).setupBanner; }
    render(<Banner />);
    const status = await screen.findByRole("status");
    await waitFor(() => expect(status).toHaveClass("draft-crew-banner", "draft-crew-banner-error"));
    const retry = within(status).getByRole("button", { name: "Retry" });
    expect(retry).toHaveClass("btn", "btn-small");
    fail = false;
    await userEvent.setup().click(retry);
    await waitFor(() => expect(screen.queryByRole("status")).toBeNull());
  });

  it("refreshes a configured solo Chief before submit and rejects a disabled Chief", async () => {
    const bot = { id: "ChiEf", provider: "codex", model: "m1", effort: "medium", enabled: true };
    vi.mocked(fetch).mockImplementation(async (url) => String(url).includes("/preferences")
      ? Response.json([{ key: "disabled_engines", value: [] }]) : Response.json({
      project_id: "a", state: "ready", default_thread_mode: "solo", roster: [bot],
    }));
    const { result } = renderHook(() => useDraftCrewControls("a", false));
    await waitFor(() => expect(result.current.chief?.model).toBe("m1"));
    expect(result.current.mode).toBe("solo");
    bot.model = "m2";
    await act(async () => expect(await result.current.preflightCheck("draft", true)).toMatch(/changed/));
    expect(result.current.chief?.model).toBe("m2");
    bot.enabled = false;
    await act(async () => expect(await result.current.preflightCheck("draft", true)).toMatch(/unavailable/));
    expect(result.current.setupBlocked).toBe(true);
  });

  it("discards late project reads, retaining standalone defaults for unconfigured projects", async () => {
    let release!: (response: Response) => void;
    vi.mocked(fetch).mockImplementationOnce(() => new Promise((resolve) => { release = resolve; }))
      .mockImplementation(async () => Response.json({ project_id: "b", state: "unconfigured" }));
    const { result, rerender } = renderHook((id) => useDraftCrewControls(id, false), { initialProps: "a" });
    expect(result.current.setupBlocked).toBe(true);
    rerender("b");
    await waitFor(() => expect(result.current.setupBlocked).toBe(false));
    await act(async () => release(Response.json({ project_id: "a", state: "stale" })));
    expect(result.current.chief).toBeNull();
    expect(result.current.mode).toBe("solo");
    expect(await result.current.preflightCheck("@Builder hello", false)).toBeNull();
  });

  it("keeps a draft on a setup gate and sends a literal mention with attachments to Chief once", async () => {
    vi.restoreAllMocks();
    const mock = installMockFetch();
    const project: Project = {
      id: "p-app",
      name: "orbyn-app",
      path: "/repo",
      trusted: true,
      is_git: false,
      created_at: "2026-12-08T00:00:00Z",
      managed: false,
      scratch: false,
    };
    const engine: EngineStatus = {
      id: "claude",
      name: "Claude Code",
      installed: true,
      capabilities: { managed: true, permission_modes: ["supervised", "full_access"] },
    } as unknown as EngineStatus;
    const madeThread: Thread = {
      id: "th-created-1",
      project_id: project.id,
      title: "New thread",
      engine: "claude",
      model: "sonnet-4-6", effort: "medium", options: { speed: "auto" },
      cwd: "/repo",
      worktree: null,
      skill_profile: null,
      active_run: null,
      last_run_state: null,
      created_at: "2026-12-08T00:00:00Z",
      updated_at: "2026-12-08T00:00:00Z",
      scratch: false,
    };

    const readyProfile = {
      ...useCrewProfiles.getState().getProjectProfile(project.id),
      status: "ready" as const,
    };
    mock.crewChannel.handle(
      "PUT",
      `/api/crew/projects/${project.id}/profile`,
      { ...toWireProjectProfile(readyProfile, DEFAULT_CREW_GLOBAL), default_thread_mode: "team",
        roster: [{ id: "chief", enabled: true, provider: "claude", model: "sonnet-4-6", effort: "high" }] },
    );
    useConnection.setState({ crewPreview: true });
    useWorkspace.setState({
      projects: { data: [project], error: null, loading: false },
      engines: { data: [engine], error: null, loading: false },
      threads: {},
    });
    useCrewProfiles.setState({
      global: structuredClone(DEFAULT_CREW_GLOBAL),
      projects: { [project.id]: readyProfile },
    });
    const file = new File(["hello"], "spec.txt", { type: "text/plain" });
    useDraftStore.setState({ files: [file], snapShots: [] });
    useUi.getState().setDraft(DRAFT_KEY, "Run check");

    const createSpy = vi.spyOn(api, "createThread").mockResolvedValue(madeThread);
    const deleteSpy = vi.spyOn(api, "deleteThread").mockResolvedValue(undefined);
    const uploadSpy = vi.spyOn(api, "uploadAttachment");
    const startRunSpy = vi.spyOn(api, "startRun");
    const baseFetch = globalThis.fetch;
    let channelDecision: unknown = {
      thread_id: madeThread.id,
      state: "setup_gate",
      target: { kind: "setup_gate" },
      llm_routing_calls: 0,
      stale_reasons: ["Builder provider signed out"],
      delegated_bots: [],
    };
    vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.includes("/channel/post")) {
        return new Response(JSON.stringify(channelDecision), {
          status: 200,
          headers: { "content-type": "application/json" },
        });
      }
      return baseFetch(input, init);
    });

    const user = userEvent.setup();
    const { unmount } = render(<DraftView projectId={project.id} />);
    const sendBtn = await screen.findByRole("button", { name: "Send" });
    await waitFor(() => expect(sendBtn).toBeEnabled());
    await user.click(sendBtn);

    await waitFor(() => expect(deleteSpy).toHaveBeenCalledWith(madeThread.id));
    expect(createSpy).toHaveBeenCalledTimes(1);
    expect(uploadSpy).not.toHaveBeenCalled();
    expect(startRunSpy).not.toHaveBeenCalled();
    expect(useWorkspace.getState().threads[madeThread.id]).toBeUndefined();
    expect(useDraftStore.getState().files).toHaveLength(1);
    unmount();

    // An accepted retry starts the parent with the persisted settings.
    createSpy.mockClear();
    deleteSpy.mockClear();
    mock.crewChannel.handle(
      "PUT",
      `/api/crew/projects/${project.id}/profile`,
      { ...toWireProjectProfile(readyProfile, DEFAULT_CREW_GLOBAL), default_thread_mode: "team",
        roster: [{ id: "chief", enabled: true, provider: "claude", model: "sonnet-4-6", effort: "high" }] },
    );
    useCrewProfiles.setState({
      projects: { [project.id]: { ...readyProfile, staleReasons: [] } },
    });
    useDraftStore.setState({ files: [file], snapShots: [] });
    useUi.getState().setDraft(DRAFT_KEY, "@Builder check");
    channelDecision = { target: { kind: "cos_direct" }, stale_reasons: [] };
    startRunSpy.mockResolvedValue({ id: "run" } as Awaited<ReturnType<typeof api.startRun>>);
    uploadSpy.mockResolvedValue({ id: "file" } as Awaited<ReturnType<typeof api.uploadAttachment>>);
    render(<DraftView projectId={project.id} />);
    const sendBtn2 = await screen.findByRole("button", { name: "Send" });
    await waitFor(() => expect(sendBtn2).toBeEnabled());
    await user.click(sendBtn2);
    await waitFor(() => expect(startRunSpy).toHaveBeenCalledTimes(1));
    expect(createSpy).toHaveBeenCalledWith(expect.objectContaining({ engine: "claude", model: "sonnet-4-6", effort: "high" }));
    expect(startRunSpy).toHaveBeenCalledWith(madeThread.id, "@Builder check", ["file"],
      expect.objectContaining({ effort: "medium", options: { speed: "auto" } }));
    expect(uploadSpy).toHaveBeenCalledTimes(1);
    expect(deleteSpy).not.toHaveBeenCalled();
  });

  it("renders interactive model/effort pickers and Team/Solo toggle when Chief is ready, submits overrides, and persists toggled mode", async () => {
    vi.restoreAllMocks();
    clearInitialThreadModes();
    const mock = installMockFetch();
    const project: Project = {
      id: "p-app", name: "orbyn-app", path: "/repo", trusted: true,
      is_git: false, created_at: "2026-12-08T00:00:00Z", managed: false, scratch: false,
    };
    const claude = {
      id: "claude", name: "Claude Code", installed: true, auth: "logged_in",
      capabilities: { managed: true, permission_modes: ["supervised", "full_access"] },
    } as unknown as EngineStatus;
    const codex = {
      id: "codex", name: "Codex", installed: true, auth: "logged_in",
      capabilities: { managed: true, permission_modes: ["supervised", "full_access"] },
    } as unknown as EngineStatus;
    const effortOption = {
      id: "effort", label: "Effort",
      values: [
        { id: "medium", label: "Medium", default: true },
        { id: "high", label: "High", default: false },
      ],
    };
    const claudeModels: EngineModels = {
      favorites: [],
      engine: "claude", source: "engine", checked_at: "fixture", error: null, fallback: false,
      models: [{ id: "sonnet-4-6", label: "Sonnet 4.6", description: null, is_default: true, custom: false, options: [effortOption] }],
    };
    const codexModels: EngineModels = {
      favorites: [],
      engine: "codex", source: "engine", checked_at: "fixture", error: null, fallback: false,
      models: [{ id: "gpt-5", label: "GPT-5", description: null, is_default: true, custom: false, options: [effortOption] }],
    };
    mock.setEngineModels("claude", claudeModels);
    mock.setEngineModels("codex", codexModels);
    useModelStore.setState({ byEngine: { claude: claudeModels, codex: codexModels }, loading: {}, errors: {} });

    const readyProfile = {
      ...useCrewProfiles.getState().getProjectProfile(project.id),
      status: "ready" as const,
      defaultThreadMode: "team" as const,
    };
    mock.crewChannel.handle("PUT", `/api/crew/projects/${project.id}/profile`, {
      ...toWireProjectProfile(readyProfile, DEFAULT_CREW_GLOBAL),
      default_thread_mode: "team",
      roster: [{ id: "chief", enabled: true, provider: "claude", model: "sonnet-4-6", effort: "high" }],
    });
    useConnection.setState({ crewPreview: true });
    useWorkspace.setState({
      projects: { data: [project], error: null, loading: false },
      engines: { data: [claude, codex], error: null, loading: false },
      threads: {},
    });
    useCrewProfiles.setState({
      global: structuredClone(DEFAULT_CREW_GLOBAL),
      projects: { [project.id]: readyProfile },
    });
    useDraftStore.setState({ files: [], snapShots: [] });
    useUi.getState().setDraft(DRAFT_KEY, "Override test");

    const madeThread: Thread = {
      id: "th-ovr-1", project_id: project.id, title: "New thread", engine: "codex",
      model: "gpt-5", effort: "high", options: {}, cwd: "/repo", worktree: null,
      skill_profile: null, active_run: null, last_run_state: null,
      created_at: "2026-12-08T00:00:00Z", updated_at: "2026-12-08T00:00:00Z", scratch: false,
    };
    const createSpy = vi.spyOn(api, "createThread").mockResolvedValue(madeThread);
    const startRunSpy = vi.spyOn(api, "startRun").mockResolvedValue({ id: "run-1" } as Awaited<ReturnType<typeof api.startRun>>);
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
    const teamTab = await screen.findByRole("tab", { name: "Team" });
    const soloTab = screen.getByRole("tab", { name: "Solo" });
    expect(teamTab).toHaveAttribute("aria-selected", "true");
    expect(soloTab).toHaveAttribute("aria-selected", "false");

    const modelBtn = document.querySelector("[data-model-trigger]") as HTMLElement;
    expect(modelBtn).toBeVisible();
    expect(document.querySelector("[data-effort-trigger]")).toBeVisible();

    await user.click(soloTab);
    expect(soloTab).toHaveAttribute("aria-selected", "true");

    await user.click(modelBtn);
    const picker = await screen.findByRole("dialog", { name: "Choose a model" });
    await user.click(within(picker).getByRole("button", { name: "Codex" }));
    await user.click(within(picker).getByRole("option", { name: /GPT-5/ }));

    const effortBtn = document.querySelector("[data-effort-trigger]") as HTMLElement;
    await user.click(effortBtn);
    await user.click(await screen.findByRole("menuitemradio", { name: /Medium/ }));

    const sendBtn = screen.getByRole("button", { name: "Send" });
    await waitFor(() => expect(sendBtn).toBeEnabled());
    await user.click(sendBtn);

    await waitFor(() => expect(startRunSpy).toHaveBeenCalledTimes(1));
    expect(createSpy).toHaveBeenCalledWith(expect.objectContaining({
      engine: "codex", model: "gpt-5", effort: "medium",
    }));
    expect(startRunSpy).toHaveBeenCalledWith(madeThread.id, "Override test", [], expect.objectContaining({
      effort: "medium",
    }));
    expect(channelBodies[0]).toMatchObject({ mode: "solo" });
    expect(getRememberedThreadMode(madeThread.id)).toBe("solo");
  });

  it.each(["unconfigured", "proposed", "probing", "stale"])("returns from %s setup with the same Solo draft until Team is chosen", async (state) => {
    const user = userEvent.setup();
    useDraftStore.setState({ soloSetupProject: null });
    useUi.getState().setDraft(DRAFT_KEY, "Keep this draft");
    let ready = false;
    vi.mocked(fetch).mockImplementation(async () => Response.json(ready ? {
      project_id: "a", state: "ready", default_thread_mode: "team",
      roster: [{ id: "chief", provider: "codex", model: "m1", effort: "medium", enabled: true }],
    } : { project_id: "a", state }));
    function Draft({ busy = false }) {
      const crew = useDraftCrewControls("a", busy);
      return <>{crew.modeToggle}{crew.setupBanner}</>;
    }
    const view = render(<Draft busy />);
    expect(await screen.findByRole("tab", { name: "Solo" })).toBeDisabled();
    expect(screen.queryByRole("link", { name: "Team setup" })).toBeNull();
    view.rerender(<Draft />);
    const setup = screen.getByRole("link", { name: "Team setup" });
    expect(setup).toHaveAttribute("href", "#/crew/setup?project=a");
    await user.click(setup);
    view.unmount();
    ready = true;
    render(<Draft />);
    const team = await screen.findByRole("tab", { name: "Team" });
    expect(useUi.getState().drafts[DRAFT_KEY]).toBe("Keep this draft");
    expect(screen.getByRole("tab", { name: "Solo" })).toHaveAttribute("aria-selected", "true");
    expect(screen.queryByRole("link", { name: "Team setup" })).toBeNull();
    await user.click(team);
    expect(team).toHaveAttribute("aria-selected", "true");
    useUi.getState().setDraft(DRAFT_KEY, "");
  });

  it("disables Team and allows Solo when project is unconfigured or stale", async () => {
    vi.mocked(fetch).mockImplementation(async () => Response.json({ project_id: "p-stale", state: "stale" }));
    function DraftToggle() { return useDraftCrewControls("p-stale", false).modeToggle; }
    const { unmount } = render(<DraftToggle />);
    const solo = await screen.findByRole("tab", { name: "Solo" });
    const team = screen.getByRole("tab", { name: "Team" });
    expect(solo).toBeEnabled();
    expect(solo).toHaveAttribute("aria-selected", "true");
    expect(team).toBeDisabled();
    expect(team).toHaveAttribute("title", "Finish Crew setup for this project to use Team mode");
    unmount();

    vi.mocked(fetch).mockImplementation(async () => Response.json({ project_id: "p-unconf", state: "unconfigured" }));
    function UnconfToggle() { return useDraftCrewControls("p-unconf", false).modeToggle; }
    render(<UnconfToggle />);
    const unconfTeam = await screen.findByRole("tab", { name: "Team" });
    expect(unconfTeam).toBeDisabled();
    expect(unconfTeam).toHaveAttribute("title", "Set up Crew for this project to use Team mode");
  });

  it("reads v2 Chief selection (opaque effort + options) in readDraftCrewState and seeds/sends them in DraftView without leaking across providers", async () => {
    vi.restoreAllMocks();
    clearInitialThreadModes();
    const mock = installMockFetch();
    const project: Project = {
      id: "p-app", name: "orbyn-app", path: "/repo", trusted: true,
      is_git: false, created_at: "2026-12-08T00:00:00Z", managed: false, scratch: false,
    };
    const deepseek = {
      id: "deepseek", name: "DeepSeek", installed: true, auth: "logged_in",
      capabilities: { managed: true, permission_modes: ["supervised", "full_access"] },
    } as unknown as EngineStatus;
    const codex = {
      id: "codex", name: "Codex", installed: true, auth: "logged_in",
      capabilities: { managed: true, permission_modes: ["supervised", "full_access"] },
    } as unknown as EngineStatus;
    const deepseekModels: EngineModels = {
      favorites: [],
      engine: "deepseek", source: "engine", checked_at: "fixture", error: null, fallback: false,
      models: [{
        id: "deepseek-chat", label: "DeepSeek Chat", description: null, is_default: true, custom: false,
        options: [
          {
            id: "effort", label: "Effort",
            values: [
              { id: "off", label: "Off", default: false },
              { id: "medium", label: "Medium", default: true },
            ],
          },
          {
            id: "service_tier", label: "Service tier",
            values: [
              { id: "auto", label: "Auto", default: true },
              { id: "priority", label: "Priority", default: false },
            ],
          },
        ],
      }],
    };
    const codexModels: EngineModels = {
      favorites: [],
      engine: "codex", source: "engine", checked_at: "fixture", error: null, fallback: false,
      models: [{ id: "gpt-5", label: "GPT-5", description: null, is_default: true, custom: false, options: [] }],
    };
    mock.setEngineModels("deepseek", deepseekModels);
    mock.setEngineModels("codex", codexModels);
    useModelStore.setState({ byEngine: { deepseek: deepseekModels, codex: codexModels }, loading: {}, errors: {} });

    const readyProfile = {
      ...useCrewProfiles.getState().getProjectProfile(project.id),
      status: "ready" as const,
      defaultThreadMode: "team" as const,
    };
    mock.crewChannel.handle("PUT", `/api/crew/projects/${project.id}/profile`, {
      ...toWireProjectProfile(readyProfile, DEFAULT_CREW_GLOBAL),
      default_thread_mode: "team",
      roster: [{ id: "chief", enabled: true, provider: "deepseek", model: "deepseek-chat", effort: "default" }],
    });
    const savedSelection = mock.crewChannel.handle("PUT", `/api/crew/projects/${project.id}/bots/chief/selection`, {
      selection: {
        version: 2,
        provider: "deepseek",
        model: "deepseek-chat",
        effort: { id: "off", label: "Off" },
        options: { service_tier: "priority" },
      },
    });
    expect(savedSelection?.status).toBe(200);

    const resolvedState = await readDraftCrewState(project.id);
    expect(resolvedState).toEqual({
      status: "ready",
      chief: {
        mode: "team",
        engine: "deepseek",
        model: "deepseek-chat",
        effort: "off",
        options: { service_tier: "priority" },
      },
    });

    useConnection.setState({ crewPreview: true });
    useWorkspace.setState({
      projects: { data: [project], error: null, loading: false },
      engines: { data: [deepseek, codex], error: null, loading: false },
      threads: {},
    });
    useCrewProfiles.setState({
      global: structuredClone(DEFAULT_CREW_GLOBAL),
      projects: { [project.id]: readyProfile },
    });
    useDraftStore.setState({ files: [], snapShots: [] });
    useUi.getState().setDraft(DRAFT_KEY, "Use Chief v2 options");

    const madeThread: Thread = {
      id: "th-v2-1", project_id: project.id, title: "New thread", engine: "deepseek",
      model: "deepseek-chat", effort: "off", options: { service_tier: "priority" }, cwd: "/repo",
      worktree: null, skill_profile: null, active_run: null, last_run_state: null,
      created_at: "2026-12-08T00:00:00Z", updated_at: "2026-12-08T00:00:00Z", scratch: false,
    };
    const createSpy = vi.spyOn(api, "createThread").mockResolvedValue(madeThread);
    const startRunSpy = vi.spyOn(api, "startRun").mockResolvedValue({ id: "run-v2-1" } as Awaited<ReturnType<typeof api.startRun>>);
    const baseFetch = globalThis.fetch;
    vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.includes("/channel/post")) {
        return Response.json({ target: { kind: "cos_direct" }, stale_reasons: [] });
      }
      return baseFetch(input, init);
    });

    const user = userEvent.setup();
    const { unmount } = render(<DraftView projectId={project.id} />);
    const sendBtn = await screen.findByRole("button", { name: "Send" });
    await waitFor(() => expect(sendBtn).toBeEnabled());
    await user.click(sendBtn);

    await waitFor(() => expect(startRunSpy).toHaveBeenCalledTimes(1));
    expect(createSpy).toHaveBeenCalledWith(expect.objectContaining({
      engine: "deepseek",
      model: "deepseek-chat",
      effort: "off",
      options: { service_tier: "priority" },
    }));
    expect(startRunSpy).toHaveBeenCalledWith(madeThread.id, "Use Chief v2 options", [], expect.objectContaining({
      effort: "off",
      options: { service_tier: "priority" },
    }));
    unmount();

    // Switching off Chief's provider drops Chief's options and never sends effort: "" or model: "default".
    createSpy.mockClear();
    startRunSpy.mockClear();
    useDraftStore.setState({ files: [], snapShots: [] });
    useUi.getState().setDraft(DRAFT_KEY, "Switch to Codex");
    render(<DraftView projectId={project.id} />);
    const sendBtn2 = await screen.findByRole("button", { name: "Send" });
    await waitFor(() => expect(sendBtn2).toBeEnabled());
    await user.click(document.querySelector("[data-model-trigger]") as HTMLElement);
    const picker = await screen.findByRole("dialog", { name: "Choose a model" });
    await user.click(within(picker).getByRole("button", { name: "Codex" }));
    await user.click(within(picker).getByRole("option", { name: /GPT-5/ }));
    await waitFor(() => expect(sendBtn2).toBeEnabled());
    await user.click(sendBtn2);

    await waitFor(() => expect(startRunSpy).toHaveBeenCalledTimes(1));
    const createCall = createSpy.mock.calls[0]![0]!;
    expect(createCall.engine).toBe("codex");
    expect(createCall.model).toBe("gpt-5");
    expect(createCall.effort).toBeUndefined();
    expect(createCall.options).toBeUndefined();
  });
});
