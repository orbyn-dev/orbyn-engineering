import { act, render, screen, waitFor, within } from "@testing-library/react";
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

function Harness({ projectId, prompt }: { projectId: string | null; prompt?: string }) {
  const controls = useDraftCrewControls(projectId, false, prompt);
  return (
    <div>
      <span data-testid="mode">{controls.mode}</span>
      <span data-testid="blocked">{String(controls.setupBlocked)}</span>
      {controls.setupBanner}
      {controls.modeToggle}
    </div>
  );
}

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

  it("keeps a new project quiet until Team is requested, including via a direct mention", async () => {
    const user = userEvent.setup();
    const view = render(<Harness projectId="new" prompt="" />);
    expect(screen.getByRole("tab", { name: "Solo" })).toHaveAttribute("aria-selected", "true");
    expect(screen.queryByRole("status", { name: "Set up team" })).toBeNull();
    view.rerender(<Harness projectId="new" prompt="@Builder check the changes" />);
    expect(screen.getByRole("tab", { name: "Team" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("status", { name: "Set up team" })).toBeVisible();
    view.rerender(<Harness projectId="new" prompt="Plain request" />);
    expect(screen.queryByRole("status", { name: "Set up team" })).toBeNull();
    await user.click(screen.getByRole("tab", { name: "Team" }));
    expect(screen.getByRole("status", { name: "Set up team" })).toBeVisible();
  });

  it.each(["ready", "stale"] as const)("uses the configured Team default for a %s project", (status) => {
    useCrewProfiles.getState().saveProjectProfile("configured", {
      status, defaultThreadMode: "team", staleReasons: status === "stale" ? ["Provider unavailable"] : [],
    });
    render(<Harness projectId="configured" prompt="" />);
    expect(screen.getByRole("tab", { name: "Team" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByTestId("blocked")).toHaveTextContent(String(status === "stale"));
  });

  it("renders Team | Solo toggle and Set up team banner for unconfigured/stale projects", async () => {
    const user = userEvent.setup();
    render(<Harness projectId="proj-new" />);

    expect(screen.getByTestId("mode")).toHaveTextContent("team");
    expect(screen.getByTestId("blocked")).toHaveTextContent("true");
    const banner = screen.getByRole("status", { name: "Set up team" });
    expect(within(banner).getByText("Set up team for this project")).toBeInTheDocument();

    await user.click(within(banner).getByRole("button", { name: "Set up team" }));
    expect(window.location.hash).toBe("#/crew/setup?project=proj-new");

    await user.click(within(banner).getByRole("button", { name: "Run Solo once" }));
    expect(screen.getByTestId("mode")).toHaveTextContent("solo");
    expect(screen.getByTestId("blocked")).toHaveTextContent("false");
    expect(screen.queryByRole("status", { name: "Set up team" })).toBeNull();
  });

  it("does not render Team | Solo toggle on scratch drafts", () => {
    render(<Harness projectId={null} />);
    expect(screen.queryByRole("tablist", { name: "Reply scope" })).toBeNull();
    expect(screen.getByTestId("blocked")).toHaveTextContent("false");
  });

  it("hides Set up team banner when project profile is ready", () => {
    useCrewProfiles.getState().saveProjectProfile("proj-ready", { status: "ready" });
    render(<Harness projectId="proj-ready" />);

    expect(screen.getByRole("tablist", { name: "Reply scope" })).toBeInTheDocument();
    expect(screen.queryByRole("status", { name: "Set up team" })).toBeNull();
  });

  it("blocks stale projects and unconfigured @mentions, while allowing plain unconfigured prompts", () => {
    useCrewProfiles.getState().saveProjectProfile("proj-stale", {
      status: "stale",
      staleReasons: ["Builder model unavailable"],
    });
    const staleRef: { current: ReturnType<typeof useDraftCrewControls> | null } = { current: null };
    function StaleProbe() {
      staleRef.current = useDraftCrewControls("proj-stale", false);
      return null;
    }
    const { unmount } = render(<StaleProbe />);
    expect(staleRef.current!.isBlockedFor("fix the login bug")).toBe(true);
    unmount();

    const uncfgRef: { current: ReturnType<typeof useDraftCrewControls> | null } = { current: null };
    function UncfgProbe() {
      uncfgRef.current = useDraftCrewControls("proj-uncfg", false);
      return null;
    }
    render(<UncfgProbe />);
    expect(uncfgRef.current!.isBlockedFor("hello")).toBe(false);
    expect(uncfgRef.current!.isBlockedFor("check @README.md")).toBe(false);
    expect(uncfgRef.current!.isBlockedFor("@Builder fix it")).toBe(true);
    expect(uncfgRef.current!.preLaunchBlockReason("@Builder fix it", true)).toBeTruthy();
    expect(uncfgRef.current!.preLaunchBlockReason("check @README.md", true)).toBeNull();
  });

  it("routes @mention posts via postThreadChannel on ready Team drafts", async () => {
    useCrewProfiles.getState().saveProjectProfile("proj-ready", { status: "ready" });
    vi.restoreAllMocks();
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation((input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.includes("/channel/post")) {
        return Promise.resolve(
          new Response(
            JSON.stringify({
              target: { kind: "direct_bot", bot_id: "build" },
              stale_reasons: [],
              enqueued_task_ids: ["task-1"],
            }),
            { status: 200, headers: { "content-type": "application/json" } },
          ),
        );
      }
      return Promise.reject(new Error("offline"));
    });
    const ref: { current: ReturnType<typeof useDraftCrewControls> | null } = { current: null };
    function Probe() {
      ref.current = useDraftCrewControls("proj-ready", false);
      return null;
    }
    render(<Probe />);
    const setError = vi.fn();
    const outcome = await ref.current!.routeChannelPost("th-1", "@Builder check this", false, setError);
    expect(outcome).toBe("dispatched");
    expect(fetchSpy).toHaveBeenCalled();
    expect(setError).not.toHaveBeenCalled();
  });

  it("gates proposed and probing profiles in SetupGate without overwriting proposed to unconfigured", async () => {
    useCrewProfiles.getState().saveProjectProfile("proj-proposed", { status: "proposed" });
    vi.restoreAllMocks();
    vi.spyOn(globalThis, "fetch").mockImplementation((input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.includes("/channel/post")) {
        return Promise.resolve(
          new Response(
            JSON.stringify({
              thread_id: "th-prop",
              state: "setup_gate",
              target: { kind: "setup_gate" },
              llm_routing_calls: 0,
              stale_reasons: [],
              delegated_bots: [],
            }),
            { status: 200, headers: { "content-type": "application/json" } },
          ),
        );
      }
      return Promise.reject(new Error("offline"));
    });
    const ref: { current: ReturnType<typeof useDraftCrewControls> | null } = { current: null };
    function Probe() {
      ref.current = useDraftCrewControls("proj-proposed", false);
      return <div>{ref.current.setupBanner}</div>;
    }
    render(<Probe />);
    expect(ref.current!.setupBlocked).toBe(true);
    expect(ref.current!.isBlockedFor("plain prompt")).toBe(true);
    expect(screen.getByRole("status", { name: "Set up team" })).toBeInTheDocument();

    const setError = vi.fn();
    const outcome = await ref.current!.routeChannelPost("th-prop", "plain prompt", false, setError);
    expect(outcome).toBe("blocked");
    expect(setError).toHaveBeenCalled();
    expect(useCrewProfiles.getState().projects["proj-proposed"]?.status).toBe("proposed");
  });

  it("sends mode=solo with run_solo_once=false to backend when user explicitly toggles Solo", async () => {
    useCrewProfiles.getState().saveProjectProfile("proj-ready", { status: "ready" });
    vi.restoreAllMocks();
    const postedBodies: unknown[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation((input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.includes("/channel/post")) {
        if (typeof init?.body === "string") postedBodies.push(JSON.parse(init.body));
        return Promise.resolve(
          new Response(
            JSON.stringify({
              thread_id: "th-solo",
              state: "cos_direct",
              target: { kind: "cos_direct" },
              llm_routing_calls: 0,
              stale_reasons: [],
              delegated_bots: [],
            }),
            { status: 200, headers: { "content-type": "application/json" } },
          ),
        );
      }
      return Promise.reject(new Error("offline"));
    });

    const user = userEvent.setup();
    const ref: { current: ReturnType<typeof useDraftCrewControls> | null } = { current: null };
    function Probe() {
      ref.current = useDraftCrewControls("proj-ready", false);
      return <div>{ref.current.modeToggle}</div>;
    }
    render(<Probe />);

    await user.click(screen.getByRole("tab", { name: "Solo" }));
    expect(ref.current!.mode).toBe("solo");

    const setError = vi.fn();
    const outcome = await ref.current!.routeChannelPost("th-solo", "Fix this directly", false, setError);
    expect(outcome).toBe("admit");
    expect(postedBodies).toEqual([
      expect.objectContaining({
        project_id: "proj-ready",
        text: "Fix this directly",
        mode: "solo",
        run_solo_once: false,
      }),
    ]);
  });

  it("gates proposed and probing profiles in SetupTeamBanner and isBlockedFor", () => {
    for (const status of ["proposed", "probing"] as const) {
      useCrewProfiles.setState({
        projects: {
          "proj-gate": {
            ...useCrewProfiles.getState().getProjectProfile("proj-gate"),
            status,
          },
        },
      });
      const ref: { current: ReturnType<typeof useDraftCrewControls> | null } = { current: null };
      function GateProbe() {
        ref.current = useDraftCrewControls("proj-gate", false);
        return (
          <div>
            <span data-testid="blocked">{String(ref.current.setupBlocked)}</span>
            {ref.current.setupBanner}
          </div>
        );
      }
      const { unmount } = render(<GateProbe />);
      expect(screen.getByTestId("blocked")).toHaveTextContent("true");
      expect(screen.getByRole("status", { name: "Set up team" })).toBeInTheDocument();
      expect(ref.current!.isBlockedFor("Review my code")).toBe(true);
      unmount();
    }
  });

  it("DraftView deletes created thread without uploading attachments when channel routing returns blocked, and preserves attachments on non-mention dispatch", async () => {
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
      model: "sonnet-4-6",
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
      toWireProjectProfile(readyProfile, DEFAULT_CREW_GLOBAL),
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

    // Non-mention dispatched response with attachments preserves files and warns instead of discarding.
    createSpy.mockClear();
    deleteSpy.mockClear();
    mock.crewChannel.handle(
      "PUT",
      `/api/crew/projects/${project.id}/profile`,
      toWireProjectProfile(readyProfile, DEFAULT_CREW_GLOBAL),
    );
    useCrewProfiles.setState({
      projects: { [project.id]: { ...readyProfile, staleReasons: [] } },
    });
    useDraftStore.setState({ files: [file], snapShots: [] });
    useUi.getState().setDraft(DRAFT_KEY, "continue");
    channelDecision = {
      thread_id: madeThread.id,
      state: "dispatched",
      target: { kind: "continue", task_id: "task-1", bot_id: "build" },
      llm_routing_calls: 0,
      stale_reasons: [],
      delegated_bots: [],
    };

    const pushToastSpy = vi.spyOn(useUi.getState(), "pushToast");
    render(<DraftView projectId={project.id} />);
    const sendBtn2 = await screen.findByRole("button", { name: "Send" });
    await waitFor(() => expect(sendBtn2).toBeEnabled());
    await act(async () => {
      await user.click(sendBtn2);
    });
    await waitFor(() =>
      expect(pushToastSpy).toHaveBeenCalledWith(expect.stringContaining("without forwarding attachments")),
    );
    expect(useDraftStore.getState().files).toHaveLength(1);
    expect(uploadSpy).not.toHaveBeenCalled();
  });
});
