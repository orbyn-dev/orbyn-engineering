import { act, render, renderHook, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { EngineStatus, Project, Thread } from "../../../api/types";
import { useConnection } from "../../../product/state/connection";
import { DRAFT_KEY, useDraftStore } from "../../../product/state/draftStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { DEFAULT_CREW_GLOBAL, useCrewProfiles } from "../../crew/home/crewProfileStore";
import { toWireProjectProfile } from "../../crew/home/crewProfileCodec";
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

  it("shows Chief in scratch without any recipient switch or project request", () => {
    function Scratch() { return useDraftCrewControls(null, false).modeToggle; }
    const { container } = render(<Scratch />);
    expect(container.querySelector('[data-role="chief_of_staff"]')).toHaveAccessibleName("Chief of Staff");
    expect(screen.getByTitle("Chief of Staff")).toBeVisible();
    expect(screen.queryByRole("tab")).toBeNull();
    expect(fetch).not.toHaveBeenCalled();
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
});
