import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { resetStreamHub, withoutSharedStream } from "../../../api/streamHub";
import type { EngineModels, ModelInfo } from "../../../api/types";
import { createCrewChannelMock } from "../../../../mock/crewChannel";
import type { ProjectCrewProfile as WireProjectCrewProfile } from "../../../generated/ProjectCrewProfile";
import {
  subscribeThreadChannel,
  ThreadChannelSseParser,
} from "./crewChannelApi";
import {
  effortFromModelOptionId,
  fromWireEffort,
  fromWireProvider,
  toWireBot,
  toWireEffort,
  toWireProvider,
} from "./crewProfileCodec";
import {
  CREW_PROFILES_STORAGE_KEY,
  DEFAULT_CREW_GLOBAL,
  DEFAULT_CREW_MODEL,
  DEFAULT_CREW_ROLES,
  PROVIDER_MODELS,
  buildProposedProfile,
  defaultEffortForModel,
  defaultModelForProvider,
  effortOptionsForModel,
  formatCrewModelLabel,
  isAuthoritativeEngineModels,
  isDefaultCrewModel,
  modelOptionsForProvider,
  modelsForProvider,
  useCrewProfiles,
  useCrewProfileWrites,
} from "./crewProfileStore";
import { normalizeProviderName } from "./crewProfileModel";

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

describe("crewProfileStore live API hydration, persistence, and offline fallback", () => {
  beforeEach(() => {
    useCrewProfileWrites.setState(new Map(), true);
    useCrewProfiles.setState({
      global: structuredClone(DEFAULT_CREW_GLOBAL),
      projects: {},
    });
  });

  afterEach(() => {
    resetStreamHub();
    vi.restoreAllMocks();
  });

  it("hydrates global settings and project profiles from live /api/crew/* endpoints", async () => {
    const mock = createCrewChannelMock();
    mock.handle("PUT", "/api/crew/settings", {
      default_thread_mode: "solo",
      auto_setup_new_projects: false,
      bot_animations: "full",
      default_roster: [
        {
          id: "chief",
          name: "Chief of Staff",
          role: "architect",
          face_shape: "diamond",
          face_color: "amber",
          provider: "Claude SDK",
          model: "claude-opus-4-6",
          effort: "high",
          worktree_isolated: false,
          enabled: true,
        },
      ],
      max_parallel_bots: 5,
      turn_budget: 60,
      cleanup_worktrees: false,
    });
    mock.handle("PUT", "/api/crew/projects/proj-live/profile", {
      project_id: "proj-live",
      state: "stale",
      stale_reasons: ["Reviewer provider signed out"],
      default_thread_mode: "team",
      roster: [
        {
          id: "review",
          name: "Reviewer",
          role: "reviewer",
          face_shape: "arch",
          face_color: "emerald",
          provider: "Claude SDK",
          model: "claude-opus-4-6",
          effort: "high",
          worktree_isolated: false,
          enabled: true,
        },
      ],
      max_parallel_bots: 4,
      turn_budget: 50,
      cleanup_worktrees: true,
      max_depth: 1,
      checks: ["cargo test"],
      detected_stack: ["Rust"],
      updated_at: null,
    });

    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const method = init?.method ?? "GET";
      const parsed = new URL(url, "http://localhost");
      const body = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
      const res = mock.handle(method, parsed.pathname, body);
      return jsonResponse(res?.body ?? {}, res?.status ?? 404);
    });

    await useCrewProfiles.getState().hydrateGlobal();
    expect(useCrewProfiles.getState().global.defaultThreadMode).toBe("solo");
    expect(useCrewProfiles.getState().global.botAnimations).toBe("expressive");
    expect(useCrewProfiles.getState().global.maxParallelBots).toBe(5);
    expect(useCrewProfiles.getState().global.worktreeCleanup).toBe("manual");

    const profile = await useCrewProfiles.getState().hydrateProject("proj-live");
    expect(profile.status).toBe("stale");
    expect(profile.staleReasons).toEqual(["Reviewer provider signed out"]);
    expect(profile.checks).toEqual(["cargo test"]);
    expect(profile.defaultThreadMode).toBe("team");
  });

  it.each([null, "proj-race"])("keeps a newer PUT queued while hydration waits for %s", async (project) => {
    const mock = createCrewChannelMock();
    let release!: () => void;
    const first = new Promise<void>((resolve) => { release = resolve; });
    const writes: number[] = [];
    const methods: string[] = [];
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const method = init?.method ?? "GET";
      methods.push(method);
      const body = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
      if (method === "PUT") {
        writes.push(body.max_parallel_bots);
        if (writes.length === 1) await first;
      }
      const res = mock.handle(method, new URL(url, "http://localhost").pathname, body);
      return jsonResponse(res?.body ?? {}, res?.status ?? 404);
    });
    const store = useCrewProfiles.getState();
    const edit = (maxParallelBots: number) => project
      ? store.saveProjectProfile(project, { status: "ready", maxParallelBots })
      : store.setGlobal({ maxParallelBots });
    edit(4);
    await vi.waitFor(() => expect(writes).toEqual([4]));
    const hydration = project ? store.hydrateProject(project) : store.hydrateGlobal();
    edit(5);
    release();
    await hydration;
    await vi.waitFor(() => expect(useCrewProfileWrites.getState().get(project)?.state).toBe("saved"));
    expect(methods).toEqual(["PUT", "PUT"]);
    expect(writes).toEqual([4, 5]);
    const latest = useCrewProfiles.getState();
    expect((project ? latest.getProjectProfile(project) : latest.global).maxParallelBots).toBe(5);
  });

  it("persists global and project mutations via PUT and probe via POST", async () => {
    const calls: Array<{ method: string; path: string }> = [];
    const mock = createCrewChannelMock();
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const method = init?.method ?? "GET";
      const parsed = new URL(url, "http://localhost");
      calls.push({ method, path: parsed.pathname });
      const body = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
      const res = mock.handle(method, parsed.pathname, body);
      return jsonResponse(res?.body ?? {}, res?.status ?? 404);
    });

    useCrewProfiles.getState().setGlobal({ maxParallelBots: 4 });
    useCrewProfiles.getState().saveProjectProfile("proj-save", { status: "ready", checks: ["npm test"] });
    useCrewProfiles.getState().probeProject("proj-probe");

    await vi.waitFor(() => {
      expect(calls.some((c) => c.method === "PUT" && c.path === "/api/crew/settings")).toBe(true);
      expect(calls.some((c) => c.method === "PUT" && c.path === "/api/crew/projects/proj-save/profile")).toBe(true);
      expect(calls.some((c) => c.method === "POST" && c.path === "/api/crew/projects/proj-probe/profile/probe")).toBe(true);
    });
  });

  it("persists workMode through PUT, reconcile, and reload instead of keeping it device-local", async () => {
    const calls: Array<{ method: string; path: string }> = [];
    const mock = createCrewChannelMock();
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const method = init?.method ?? "GET";
      const parsed = new URL(url, "http://localhost");
      calls.push({ method, path: parsed.pathname });
      const body = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
      const res = mock.handle(method, parsed.pathname, body);
      return jsonResponse(res?.body ?? {}, res?.status ?? 404);
    });

    useCrewProfiles.getState().saveProjectProfile("proj-work-mode", {
      status: "ready",
      workMode: "parallel",
    });

    await vi.waitFor(() => {
      expect(
        calls.some((c) => c.method === "PUT" && c.path === "/api/crew/projects/proj-work-mode/profile"),
      ).toBe(true);
    });

    // Simulate an old device-local value; the persisted server value wins on reload.
    useCrewProfiles.setState((state) => ({
      projects: {
        ...state.projects,
        "proj-work-mode": { ...state.projects["proj-work-mode"]!, workMode: "isolated" },
      },
    }));
    const reloaded = await useCrewProfiles.getState().hydrateProject("proj-work-mode");
    expect(reloaded.workMode).toBe("parallel");
    expect(useCrewProfiles.getState().projects["proj-work-mode"]?.workMode).toBe("parallel");
  });

  it("keeps the project workMode when the probe response carries parallel", async () => {
    const calls: Array<{ method: string; path: string }> = [];
    const mock = createCrewChannelMock();
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const method = init?.method ?? "GET";
      const parsed = new URL(url, "http://localhost");
      calls.push({ method, path: parsed.pathname });
      const body = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
      const res = mock.handle(method, parsed.pathname, body);
      return jsonResponse(res?.body ?? {}, res?.status ?? 404);
    });

    useCrewProfiles.getState().saveProjectProfile("proj-probe-work-mode", {
      status: "proposed",
      workMode: "parallel",
    });
    await vi.waitFor(() => {
      expect(
        calls.some(
          (c) =>
            c.method === "PUT" && c.path === "/api/crew/projects/proj-probe-work-mode/profile",
        ),
      ).toBe(true);
    });

    const probed = await useCrewProfiles.getState().probeProject("proj-probe-work-mode");
    expect(probed.status).toBe("proposed");
    expect(probed.workMode).toBe("parallel");
    expect(useCrewProfiles.getState().projects["proj-probe-work-mode"]?.workMode).toBe("parallel");
  });

  it("tracks pending and failed project saves independently, including a failed reset", async () => {
    const requests = vi.spyOn(globalThis, "fetch").mockRejectedValue(new Error("Offline"));
    const store = useCrewProfiles.getState();
    store.saveProjectProfile("p-edit", { status: "ready", defaultThreadMode: "solo" });
    store.resetProjectToDefaults("p-reset");
    const status = (id: string) => useCrewProfileWrites.getState().get(id);
    expect(status("p-edit")?.state).toBe("saving");
    expect(status("p-reset")?.state).toBe("saving");
    await vi.waitFor(() => expect(status("p-edit")?.state).toBe("failed"));
    await vi.waitFor(() => expect(status("p-reset")?.state).toBe("failed"));
    const failure = status("p-reset");
    if (failure?.state !== "failed") throw new Error("Expected a failed reset");
    const mock = createCrewChannelMock();
    requests.mockImplementation(async () => jsonResponse(mock.handle("DELETE", "/api/crew/projects/p-reset/profile")!.body));
    failure.retry();
    await vi.waitFor(() => expect(status("p-reset")?.state).toBe("saved"));
    expect(requests.mock.calls.at(-1)?.[1]?.method).toBe("DELETE");
    expect(status("p-edit")?.state).toBe("failed");
    expect(store.getProjectProfile("p-edit").defaultThreadMode).toBe("solo");
  });

  it("gracefully falls back to local Zustand state when offline", async () => {
    vi.spyOn(globalThis, "fetch").mockRejectedValue(new Error("Network unreachable"));

    await expect(useCrewProfiles.getState().hydrateGlobal()).resolves.toBeUndefined();
    useCrewProfiles.getState().setGlobal({ defaultThreadMode: "solo" });
    expect(useCrewProfiles.getState().global.defaultThreadMode).toBe("solo");

    const local = await useCrewProfiles.getState().hydrateProject("proj-offline");
    expect(local.projectId).toBe("proj-offline");
    expect(local.status).toBe("unconfigured");
  });

  it("translates UI provider labels to lowercase Rust engine IDs and back, and resets a project via DELETE", async () => {
    expect(toWireProvider("Claude SDK")).toBe("claude");
    expect(toWireProvider("Codex")).toBe("codex");
    expect(toWireProvider("OpenCode")).toBe("opencode");
    expect(toWireProvider("Gemini CLI")).toBe("gemini");
    expect(toWireProvider("Antigravity")).toBe("antigravity");
    expect(toWireProvider("agy")).toBe("antigravity");
    expect(fromWireProvider("claude")).toBe("Claude SDK");
    expect(fromWireProvider("codex")).toBe("Codex");
    expect(fromWireProvider("opencode")).toBe("OpenCode");
    expect(fromWireProvider("gemini")).toBe("Gemini CLI");
    expect(fromWireProvider("antigravity")).toBe("Antigravity");

    const bodies: Array<{ method: string; path: string; body: unknown }> = [];
    const mock = createCrewChannelMock();
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const method = init?.method ?? "GET";
      const parsed = new URL(url, "http://localhost");
      const body = typeof init?.body === "string" ? JSON.parse(init.body) : undefined;
      bodies.push({ method, path: parsed.pathname, body });
      const res = mock.handle(method, parsed.pathname, body);
      return jsonResponse(res?.body ?? {}, res?.status ?? 404);
    });

    useCrewProfiles.getState().saveProjectProfile("proj-codec", {
      status: "ready",
      useGlobalDefaults: false,
      maxParallelBots: 6,
    });
    await vi.waitFor(() => {
      expect(bodies.some((b) => b.path === "/api/crew/projects/proj-codec/profile")).toBe(true);
    });
    const putBody = bodies.find((b) => b.path === "/api/crew/projects/proj-codec/profile")?.body as {
      roster: Array<{ provider: string }>;
      max_parallel_bots: number;
    };
    expect(putBody.roster.map((r) => r.provider)).toEqual(["claude", "codex", "claude", "opencode"]);
    expect(putBody.max_parallel_bots).toBe(6);

    const countBeforeReset = bodies.length;
    useCrewProfiles.getState().resetProjectToDefaults("proj-codec");
    expect(useCrewProfiles.getState().projects["proj-codec"]?.useGlobalDefaults).toBe(true);
    expect(useCrewProfiles.getState().projects["proj-codec"]?.maxParallelBots).toBe(
      DEFAULT_CREW_GLOBAL.maxParallelBots,
    );
    await vi.waitFor(() => {
      expect(bodies.length).toBeGreaterThan(countBeforeReset);
    });
    const resetDelete = bodies.slice(countBeforeReset).find((entry) => entry.method === "DELETE");
    expect(resetDelete?.path).toBe("/api/crew/projects/proj-codec/profile");
    expect(resetDelete?.body).toBeUndefined();

    // Re-hydrating from backend does not resurrect the old custom override.
    const rehydrated = await useCrewProfiles.getState().hydrateProject("proj-codec");
    expect(rehydrated.useGlobalDefaults).toBe(true);
    expect(rehydrated.maxParallelBots).toBe(DEFAULT_CREW_GLOBAL.maxParallelBots);
  });

  it("applySetupGate preserves proposed and probing statuses instead of overwriting them to unconfigured", () => {
    useCrewProfiles.setState({
      projects: {
        "proj-prop": {
          ...useCrewProfiles.getState().getProjectProfile("proj-prop"),
          status: "proposed",
        },
        "proj-probe": {
          ...useCrewProfiles.getState().getProjectProfile("proj-probe"),
          status: "probing",
        },
      },
    });
    useCrewProfiles.getState().applySetupGate("proj-prop", []);
    useCrewProfiles.getState().applySetupGate("proj-probe", []);
    expect(useCrewProfiles.getState().projects["proj-prop"]?.status).toBe("proposed");
    expect(useCrewProfiles.getState().projects["proj-probe"]?.status).toBe("probing");

    useCrewProfiles.getState().applySetupGate("proj-prop", ["Codex signed out"]);
    expect(useCrewProfiles.getState().projects["proj-prop"]?.status).toBe("stale");
    expect(useCrewProfiles.getState().projects["proj-prop"]?.staleReasons).toEqual(["Codex signed out"]);
  });

  it("ThreadChannelSseParser and subscribeThreadChannel keep snapshot/update aligned, deduplicate legacy streams, and multiplex over streamHub", async () => {
    const parser = new ThreadChannelSseParser();
    const frames = parser.push(
      ": keep-alive\n\n: another\n\nevent: snapshot\ndata: {\"thread_id\":\"t1\",\"state\":\"idle\",\"bots\":[],\"timestamp\":\"2026-01-01T00:00:00Z\"}\n\n: ping\n\nevent: update\ndata: {\"thread_id\":\"t1\",\"state\":\"dispatched\",\"bots\":[],\"timestamp\":\"2026-01-01T00:00:01Z\"}\n\n",
    );
    expect(frames.map((f) => f.kind)).toEqual(["snapshot", "update"]);

    // Legacy fallback: two concurrent subscribers on one thread share a single HTTP stream.
    withoutSharedStream();
    const snapshotsA: string[] = [];
    const updatesA: string[] = [];
    const snapshotsB: string[] = [];
    const updatesB: string[] = [];
    const encoder = new TextEncoder();
    const stream = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(encoder.encode(": keep-alive\n\nevent: snapshot\ndata: {\"thread_id\":\"t1\",\"state\":\"idle\",\"bots\":[],\"timestamp\":\"2026-01-01T00:00:00Z\"}\n\n"));
        controller.enqueue(encoder.encode(": keep-alive\n\nevent: update\ndata: {\"thread_id\":\"t1\",\"state\":\"dispatched\",\"bots\":[],\"timestamp\":\"2026-01-01T00:00:01Z\"}\n\n"));
      },
    });
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(stream, { status: 200, headers: { "Content-Type": "text/event-stream" } }),
    );

    const stopA = subscribeThreadChannel("t1", {
      onSnapshot: (e) => snapshotsA.push(e.state),
      onUpdate: (e) => updatesA.push(e.state),
    });
    const stopB = subscribeThreadChannel("t1", {
      onSnapshot: (e) => snapshotsB.push(e.state),
      onUpdate: (e) => updatesB.push(e.state),
    });
    await vi.waitFor(() => {
      expect(snapshotsA).toEqual(["idle"]);
      expect(updatesA).toEqual(["dispatched"]);
      expect(snapshotsB).toEqual(["idle"]);
      expect(updatesB).toEqual(["dispatched"]);
    });
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    stopA();
    stopB();

    // Shared streamHub multiplexing: subscribes to crew-channel:<id> on /api/stream.
    resetStreamHub();
    fetchSpy.mockReset();
    const subscribedTopics: string[] = [];
    let muxController: ReadableStreamDefaultController<Uint8Array> | null = null;
    const muxStream = new ReadableStream<Uint8Array>({
      start(controller) {
        muxController = controller;
        controller.enqueue(encoder.encode('event: hello\ndata: {"stream_id":"s-1","version":1}\n\n'));
      },
    });
    fetchSpy.mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.endsWith("/api/stream")) {
        return new Response(muxStream, { status: 200, headers: { "Content-Type": "text/event-stream" } });
      }
      if (url.includes("/api/stream/s-1/subscribe")) {
        const parsed = JSON.parse(String(init?.body ?? "{}")) as { topic?: string };
        if (parsed.topic) subscribedTopics.push(parsed.topic);
        return new Response(null, { status: 204 });
      }
      return new Response(null, { status: 204 });
    });

    const muxSnaps: string[] = [];
    const muxUpdates: string[] = [];
    const stopMux = subscribeThreadChannel("t-mux", {
      onSnapshot: (e) => muxSnaps.push(e.state),
      onUpdate: (e) => muxUpdates.push(e.state),
    });
    await vi.waitFor(() => {
      expect(subscribedTopics).toContain("crew-channel:t-mux");
    });
    muxController!.enqueue(
      encoder.encode(
        'event: topic\ndata: {"topic":"crew-channel:t-mux","seq":null,"event":{"kind":"snapshot","event":{"thread_id":"t-mux","state":"idle","bots":[],"timestamp":"2026-01-01T00:00:00Z"}}}\n\n',
      ),
    );
    muxController!.enqueue(
      encoder.encode(
        'event: topic\ndata: {"topic":"crew-channel:t-mux","seq":null,"event":{"kind":"update","event":{"thread_id":"t-mux","state":"dispatched","bots":[],"timestamp":"2026-01-01T00:00:01Z"}}}\n\n',
      ),
    );
    await vi.waitFor(() => {
      expect(muxSnaps).toEqual(["idle"]);
      expect(muxUpdates).toEqual(["dispatched"]);
    });
    stopMux();
  });

  it("uses 'default' for built-in roles, removes fake display labels, and normalizes sentinel defaults on wire", () => {
    expect(DEFAULT_CREW_ROLES.every((r) => r.model === DEFAULT_CREW_MODEL)).toBe(true);
    expect(Object.values(PROVIDER_MODELS).every((list) => list.length === 0)).toBe(true);

    expect(isDefaultCrewModel(undefined)).toBe(true);
    expect(isDefaultCrewModel(null)).toBe(true);
    expect(isDefaultCrewModel("")).toBe(true);
    expect(isDefaultCrewModel("   ")).toBe(true);
    expect(isDefaultCrewModel("default")).toBe(true);
    expect(isDefaultCrewModel("Default")).toBe(true);
    expect(isDefaultCrewModel("antigravity-default")).toBe(true);
    expect(isDefaultCrewModel("claude-sonnet-4-6")).toBe(false);

    const baseRole = DEFAULT_CREW_ROLES[0]!;
    expect(toWireBot({ ...baseRole, model: "" }).model).toBe("default");
    expect(toWireBot({ ...baseRole, model: "Default" }).model).toBe("default");
    expect(toWireBot({ ...baseRole, model: "antigravity-default" }).model).toBe("default");
    expect(toWireBot({ ...baseRole, model: " claude-opus-4-6 " }).model).toBe("claude-opus-4-6");
  });

  it("checks authoritative engine catalogs, formats labels, and builds model dropdown options", () => {
    const liveModels: ModelInfo[] = [
      { id: "claude-sonnet-4-6", label: "Claude Sonnet 4.6", description: null, is_default: true, custom: false, options: [] },
      { id: "claude-opus-4-6", label: "Claude Opus 4.6", description: null, is_default: false, custom: false, options: [] },
    ];
    const engineEntry: EngineModels = {
      favorites: [],
      engine: "claude",
      source: "engine",
      models: liveModels,
      error: null,
      checked_at: "2026-12-08T00:00:00Z",
      fallback: false,
    };

    expect(isAuthoritativeEngineModels(engineEntry)).toBe(true);
    expect(isAuthoritativeEngineModels({ ...engineEntry, source: "documented" })).toBe(false);
    expect(isAuthoritativeEngineModels({ ...engineEntry, fallback: true })).toBe(false);
    expect(isAuthoritativeEngineModels({ ...engineEntry, error: "offline" })).toBe(false);
    expect(isAuthoritativeEngineModels({ ...engineEntry, models: [] })).toBe(false);

    expect(defaultModelForProvider(undefined)).toBe("default");
    expect(defaultModelForProvider([])).toBe("default");
    expect(defaultModelForProvider(liveModels)).toBe("claude-sonnet-4-6");
    expect(defaultModelForProvider([{ ...liveModels[1]!, is_default: false }])).toBe("claude-opus-4-6");

    expect(modelOptionsForProvider("Claude SDK")).toEqual([
      { value: "default", label: "Provider default" },
    ]);
    expect(modelOptionsForProvider("Claude SDK", "legacy-model")).toEqual([
      { value: "legacy-model", label: "legacy-model", unrecognized: false },
      { value: "default", label: "Provider default" },
    ]);
    expect(modelOptionsForProvider("Claude SDK", "legacy-model", liveModels)).toEqual([
      { value: "legacy-model", label: "legacy-model (unrecognized)", unrecognized: true },
      { value: "default", label: "Provider default" },
      { value: "claude-sonnet-4-6", label: "Claude Sonnet 4.6" },
      { value: "claude-opus-4-6", label: "Claude Opus 4.6" },
    ]);
    expect(modelsForProvider("Claude SDK", "claude-opus-4-6", liveModels)).toEqual([
      "default",
      "claude-sonnet-4-6",
      "claude-opus-4-6",
    ]);

    expect(formatCrewModelLabel("default", liveModels)).toBe("Default");
    expect(formatCrewModelLabel("antigravity-default", liveModels)).toBe("Default");
    expect(formatCrewModelLabel("claude-opus-4-6", liveModels)).toBe("Claude Opus 4.6");
    expect(formatCrewModelLabel("claude-opus-4-6")).toBe("claude-opus-4-6");
  });

  it("buildProposedProfile reconciles defaults, labels, and unrecognized models only against authoritative engine catalogs", () => {
    const claudeLive: EngineModels = {
      favorites: [],
      engine: "claude",
      source: "engine",
      fallback: false,
      error: null,
      checked_at: "2026-12-08T00:00:00Z",
      models: [
        { id: "claude-sonnet-4-6", label: "Claude Sonnet 4.6", description: null, is_default: true, custom: false, options: [] },
        { id: "claude-opus-4-6", label: "Claude Opus 4.6", description: null, is_default: false, custom: false, options: [] },
      ],
    };
    const opencodeDoc: EngineModels = {
      favorites: [],
      engine: "opencode",
      source: "documented",
      fallback: false,
      error: null,
      checked_at: "2026-12-08T00:00:00Z",
      models: [
        { id: "opencode/big-pickle", label: "Big Pickle", description: null, is_default: true, custom: false, options: [] },
      ],
    };

    const customRoles = DEFAULT_CREW_ROLES.map((role) => {
      if (role.id === "chief") return { ...role, model: "default" };
      if (role.id === "build") return { ...role, provider: "Codex", model: "gpt-5.3-codex" };
      if (role.id === "review") return { ...role, model: "claude opus 4.6" };
      return { ...role, model: "DeepSeek V4" };
    });
    const customGlobal = { ...DEFAULT_CREW_GLOBAL, roles: customRoles };

    const proposed = buildProposedProfile(
      "proj-models",
      undefined,
      customGlobal,
      ["Claude SDK", "OpenCode"],
      { claude: claudeLive, opencode: opencodeDoc },
    );

    expect(proposed.roles.find((r) => r.id === "chief")?.model).toBe("claude-sonnet-4-6");
    // Codex not installed -> falls back to installed Claude SDK with authoritative default
    expect(proposed.roles.find((r) => r.id === "build")).toMatchObject({
      provider: "Claude SDK",
      model: "claude-sonnet-4-6",
    });
    // Case-insensitive unique label match resolves to real ID
    expect(proposed.roles.find((r) => r.id === "review")?.model).toBe("claude-opus-4-6");
    // OpenCode catalog is non-authoritative ("documented") so existing non-default model is preserved
    expect(proposed.roles.find((r) => r.id === "research")?.model).toBe("DeepSeek V4");

    // When OpenCode catalog is authoritative, unrecognized display label is replaced with live default
    const proposedAuth = buildProposedProfile(
      "proj-models-auth",
      undefined,
      customGlobal,
      ["Claude SDK", "OpenCode"],
      { claude: claudeLive, opencode: { ...opencodeDoc, source: "engine" } },
    );
    expect(proposedAuth.roles.find((r) => r.id === "research")?.model).toBe("opencode/big-pickle");
  });

  it("persist merge preserves saved role models and defaults missing models to 'default'", async () => {
    window.localStorage.setItem(
      CREW_PROFILES_STORAGE_KEY,
      JSON.stringify({
        state: {
          global: {
            ...DEFAULT_CREW_GLOBAL,
            roles: [
              { ...DEFAULT_CREW_ROLES[0]!, model: "claude-opus-4-6" },
              { ...DEFAULT_CREW_ROLES[1]!, model: "" },
            ],
          },
          projects: {},
        },
        version: 0,
      }),
    );
    await useCrewProfiles.persist.rehydrate();
    const roles = useCrewProfiles.getState().global.roles;
    expect(roles[0]?.model).toBe("claude-opus-4-6");
    expect(roles[1]?.model).toBe("default");
  });

  it("round-trips designer, tester, and custom wire roles and honors empty wire checks", async () => {
    const { fromWireProjectProfile, toWireProjectProfile, toWireRole, fromWireRole } = await import(
      "./crewProfileCodec"
    );
    const { buildDefaultProjectProfile } = await import("./crewProfileStore");
    expect(fromWireRole(toWireRole("design"), "design")).toBe("design");
    expect(fromWireRole(toWireRole("qa"), "qa")).toBe("qa");
    expect(fromWireRole(toWireRole("custom"), "spec-1")).toBe("custom");
    const existing = buildDefaultProjectProfile("proj-checks", DEFAULT_CREW_GLOBAL, "ready");
    existing.checks = ["npm test"];
    const hydrated = fromWireProjectProfile(
      {
        project_id: "proj-checks",
        state: "ready",
        stale_reasons: [],
        default_thread_mode: "solo",
        work_mode: "parallel",
        roster: [
          {
            id: "des-1",
            name: "Designer",
            role: "designer",
            face_shape: "squircle",
            face_color: "pink",
            provider: "claude",
            model: "default",
            effort: "medium",
            worktree_isolated: true,
            enabled: true,
          },
          {
            id: "qa-1",
            name: "QA",
            role: "tester",
            face_shape: "pill",
            face_color: "teal",
            provider: "codex",
            model: "default",
            effort: "high",
            worktree_isolated: true,
            enabled: true,
          },
          {
            id: "custom-1",
            name: "Docs Bot",
            role: "custom",
            face_shape: "squircle",
            face_color: "indigo",
            provider: "opencode",
            model: "default",
            effort: "default",
            worktree_isolated: false,
            enabled: true,
          },
        ],
        max_parallel_bots: 2,
        turn_budget: 25,
        cleanup_worktrees: false,
        max_depth: 1,
        checks: [],
        detected_stack: [],
        updated_at: null,
      },
      DEFAULT_CREW_GLOBAL,
      existing,
    );
    expect(hydrated.checks).toEqual([]);
    expect(hydrated.turnLimit).toBe(25);
    expect(hydrated.worktreeCleanup).toBe("manual");
    expect(hydrated.workMode).toBe("parallel");
    expect(hydrated.roles.map((r) => r.role)).toEqual(["design", "qa", "custom"]);

    const wireOut = toWireProjectProfile(hydrated, DEFAULT_CREW_GLOBAL);
    expect(wireOut.turn_budget).toBe(25);
    expect(wireOut.cleanup_worktrees).toBe(false);
    expect(wireOut.work_mode).toBe("parallel");
    expect(wireOut.roster.map((b) => b.role)).toEqual(["designer", "tester", "custom"]);
    expect(wireOut.roster.map((b) => b.worktree_isolated)).toEqual([true, true, false]);

    // A profile saved before work_mode existed still reads as isolated.
    const legacyWire = { ...wireOut } as unknown as WireProjectCrewProfile;
    delete (legacyWire as { work_mode?: WireProjectCrewProfile["work_mode"] }).work_mode;
    expect(
      fromWireProjectProfile(legacyWire, DEFAULT_CREW_GLOBAL, undefined, false).workMode,
    ).toBe("isolated");

    // work_mode is a per-project choice, not a global default: parallel alone must
    // not flip useGlobalDefaults.
    const defaultWire = toWireProjectProfile(
      buildDefaultProjectProfile("proj-defaults", DEFAULT_CREW_GLOBAL, "proposed"),
      DEFAULT_CREW_GLOBAL,
    );
    expect(
      fromWireProjectProfile(
        { ...defaultWire, work_mode: "parallel" },
        DEFAULT_CREW_GLOBAL,
        undefined,
        false,
      ).useGlobalDefaults,
    ).toBe(true);

    // Project overrides omitted -> falls back to global turnLimit and worktreeCleanup on wire.
    const fallbackProfile = buildDefaultProjectProfile("proj-fallback", DEFAULT_CREW_GLOBAL, "ready");
    const wireFallback = toWireProjectProfile(fallbackProfile, {
      ...DEFAULT_CREW_GLOBAL,
      turnLimit: 60,
      worktreeCleanup: "manual",
    });
    expect(wireFallback.turn_budget).toBe(60);
    expect(wireFallback.cleanup_worktrees).toBe(false);
  });

  it("persist rehydration clamps fractional turnLimit (0.1 -> 1) and preserves project worktreeCleanup and design/qa/custom roles", async () => {
    window.localStorage.setItem(
      CREW_PROFILES_STORAGE_KEY,
      JSON.stringify({
        state: {
          global: {
            ...DEFAULT_CREW_GLOBAL,
            turnLimit: 0.1,
          },
          projects: {
            "proj-rehydrate": {
              projectId: "proj-rehydrate",
              status: "ready",
              useGlobalDefaults: false,
              workMode: "parallel",
              maxParallelBots: 4,
              checks: ["npm test"],
              turnLimit: 0.1,
              worktreeCleanup: "on_complete",
              defaultThreadMode: "solo",
              roles: [
                {
                  id: "r-design",
                  role: "design",
                  name: "Designer",
                  responsibility: "Designs UI",
                  provider: "Claude SDK",
                  model: "default",
                  effort: "Medium",
                  enabled: true,
                },
                {
                  id: "r-qa",
                  role: "qa",
                  name: "QA",
                  responsibility: "Tests release",
                  provider: "Codex",
                  model: "default",
                  effort: "High",
                  isolatedWorktree: true,
                  enabled: true,
                },
                {
                  id: "r-custom",
                  role: "custom",
                  name: "Specialist",
                  responsibility: "Focused tasks",
                  provider: "OpenCode",
                  model: "default",
                  effort: "Default",
                  isolatedWorktree: false,
                  enabled: true,
                },
              ],
            },
          },
        },
        version: 0,
      }),
    );

    await useCrewProfiles.persist.rehydrate();
    expect(useCrewProfiles.getState().global.turnLimit).toBe(1);
    const project = useCrewProfiles.getState().projects["proj-rehydrate"];
    expect(project).toBeDefined();
    expect(project?.turnLimit).toBe(1);
    expect(project?.worktreeCleanup).toBe("on_complete");
    expect(project?.defaultThreadMode).toBe("solo");
    expect(project?.workMode).toBe("parallel");
    expect(project?.roles.map((r) => [r.role, r.isolatedWorktree])).toEqual([
      ["design", true],
      ["qa", true],
      ["custom", false],
    ]);
  });

  it("maps effort aliases, round-trips wire efforts, and sanitizes persisted effort values", async () => {
    expect(DEFAULT_CREW_ROLES.find((r) => r.id === "research")?.effort).toBe("Default");

    expect(effortFromModelOptionId("")).toBe("Default");
    expect(effortFromModelOptionId("default")).toBe("Default");
    expect(effortFromModelOptionId("low")).toBe("Low");
    expect(effortFromModelOptionId("medium")).toBe("Medium");
    expect(effortFromModelOptionId("high")).toBe("High");
    expect(effortFromModelOptionId("xhigh")).toBe("Extra high");
    expect(effortFromModelOptionId("extra_high")).toBe("Extra high");
    expect(effortFromModelOptionId("extra high")).toBe("Extra high");
    expect(effortFromModelOptionId("max")).toBe("Max");
    expect(effortFromModelOptionId("unknown")).toBeNull();
    expect(effortFromModelOptionId(null)).toBeNull();
    expect(effortFromModelOptionId(undefined)).toBeNull();

    const pairs = [
      ["Default", "default"],
      ["Low", "low"],
      ["Medium", "medium"],
      ["High", "high"],
      ["Extra high", "xhigh"],
      ["Max", "max"],
    ] as const;
    for (const [ui, wire] of pairs) {
      expect(toWireEffort(ui)).toBe(wire);
      expect(fromWireEffort(wire as Parameters<typeof fromWireEffort>[0])).toBe(ui);
    }

    window.localStorage.setItem(
      CREW_PROFILES_STORAGE_KEY,
      JSON.stringify({
        state: {
          global: {
            ...DEFAULT_CREW_GLOBAL,
            roles: [
              { ...DEFAULT_CREW_ROLES[0]!, effort: "max" },
              { ...DEFAULT_CREW_ROLES[1]!, effort: "extra_high" },
              { ...DEFAULT_CREW_ROLES[2]!, effort: "nonsense" },
              { ...DEFAULT_CREW_ROLES[3]!, effort: 42 },
            ],
          },
          projects: {},
        },
        version: 0,
      }),
    );
    await useCrewProfiles.persist.rehydrate();
    const roles = useCrewProfiles.getState().global.roles;
    expect(roles.map((r) => r.effort)).toEqual(["Max", "Extra high", "Default", "Default"]);
  });

  it("derives model-aware effort options, preserves unsupported persisted values, and resets on incompatible switch", () => {
    const claudeCatalog: EngineModels = {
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
          is_default: true,
          custom: false,
          options: [
            {
              id: "effort",
              label: "Effort",
              values: [
                { id: "low", label: "Low", default: false },
                { id: "medium", label: "Medium", default: true },
                { id: "high", label: "High", default: false },
                { id: "max", label: "Max", default: false },
              ],
            },
          ],
        },
      ],
    };
    const codexCatalog: EngineModels = {
      favorites: [],
      engine: "codex",
      source: "engine",
      fallback: false,
      error: null,
      checked_at: "2026-12-08T00:00:00Z",
      models: [
        {
          id: "gpt-5.3-codex",
          label: "GPT-5.3 Codex",
          description: null,
          is_default: true,
          custom: false,
          options: [
            {
              id: "effort",
              label: "Effort",
              values: [
                { id: "low", label: "Low", default: false },
                { id: "medium", label: "Medium", default: false },
                { id: "high", label: "High", default: true },
                { id: "xhigh", label: "Extra high", default: false },
              ],
            },
          ],
        },
      ],
    };
    const opencodeCatalog: EngineModels = {
      favorites: [],
      engine: "opencode",
      source: "engine",
      fallback: false,
      error: null,
      checked_at: "2026-12-08T00:00:00Z",
      models: [
        {
          id: "opencode/big-pickle",
          label: "Big Pickle",
          description: null,
          is_default: true,
          custom: false,
          options: [],
        },
      ],
    };

    expect(effortOptionsForModel("OpenCode", "opencode/big-pickle", undefined, opencodeCatalog)).toEqual([
      { value: "Default", label: "Default" },
    ]);
    expect(effortOptionsForModel("OpenCode", "opencode/big-pickle", "High", opencodeCatalog)).toEqual([
      { value: "High", label: "High (unsupported)", unsupported: true },
      { value: "Default", label: "Default" },
    ]);
    expect(effortOptionsForModel("Claude SDK", "default", undefined, claudeCatalog).map((o) => o.value)).toEqual([
      "Default",
      "Low",
      "Medium",
      "High",
      "Max",
    ]);
    expect(effortOptionsForModel("Codex", "gpt-5.3-codex", undefined, codexCatalog).map((o) => o.value)).toEqual([
      "Default",
      "Low",
      "Medium",
      "High",
      "Extra high",
    ]);

    // Fallback when no authoritative catalog is loaded
    expect(effortOptionsForModel("OpenCode").map((o) => o.value)).toEqual(["Default"]);
    expect(effortOptionsForModel("Codex").map((o) => o.value)).toEqual([
      "Default",
      "Low",
      "Medium",
      "High",
      "Extra high",
    ]);

    // defaultEffortForModel keeps supported current effort, else picks model default or "Default"
    expect(defaultEffortForModel("OpenCode", "opencode/big-pickle", "High", opencodeCatalog)).toBe("Default");
    expect(defaultEffortForModel("Codex", "gpt-5.3-codex", "Max", codexCatalog)).toBe("High");
    expect(defaultEffortForModel("Codex", "gpt-5.3-codex", "Extra high", codexCatalog)).toBe("Extra high");
    expect(defaultEffortForModel("Claude SDK", "claude-opus-4-6", "Max", claudeCatalog)).toBe("Max");

    const proposed = buildProposedProfile(
      "proj-effort",
      undefined,
      {
        ...DEFAULT_CREW_GLOBAL,
        roles: DEFAULT_CREW_ROLES.map((r) =>
          r.id === "research" ? { ...r, effort: "High" } : { ...r },
        ),
      },
      ["Claude SDK", "Codex", "OpenCode"],
      { claude: claudeCatalog, codex: codexCatalog, opencode: opencodeCatalog },
    );
    expect(proposed.roles.find((r) => r.id === "research")?.effort).toBe("Default");
  });

  it("applySetupGate preserves proposed and probing states when stale_reasons is empty", () => {
    useCrewProfiles.getState().saveProjectProfile("proj-prop", { status: "proposed" });
    useCrewProfiles.getState().applySetupGate("proj-prop", []);
    expect(useCrewProfiles.getState().projects["proj-prop"]?.status).toBe("proposed");

    useCrewProfiles.getState().saveProjectProfile("proj-probe", { status: "probing" });
    useCrewProfiles.getState().applySetupGate("proj-probe", []);
    expect(useCrewProfiles.getState().projects["proj-probe"]?.status).toBe("probing");

    // Non-empty stale reasons always transition to stale.
    useCrewProfiles.getState().applySetupGate("proj-prop", ["Codex signed out"]);
    expect(useCrewProfiles.getState().projects["proj-prop"]?.status).toBe("stale");
    expect(useCrewProfiles.getState().projects["proj-prop"]?.staleReasons).toEqual(["Codex signed out"]);
  });

  it("normalizes DeepSeek provider names, maps wire aliases, and resolves ACP config:reasoning_effort options", () => {
    expect(PROVIDER_MODELS).toHaveProperty("Antigravity");
    expect(PROVIDER_MODELS).not.toHaveProperty("Gemini CLI");
    expect(normalizeProviderName("antigravity")).toBe("Antigravity");
    expect(normalizeProviderName("agy")).toBe("Antigravity");
    expect(normalizeProviderName("gemini")).toBe("Gemini CLI");
    expect(PROVIDER_MODELS).toHaveProperty("DeepSeek");
    expect(normalizeProviderName("deepseek")).toBe("DeepSeek");
    expect(normalizeProviderName("DeepSeek Harness")).toBe("DeepSeek");
    expect(normalizeProviderName("dsh")).toBe("DeepSeek");
    expect(normalizeProviderName({ id: "deepseek", name: "DeepSeek", installed: true } as Parameters<typeof normalizeProviderName>[0])).toBe("DeepSeek");

    expect(toWireProvider("DeepSeek")).toBe("deepseek");
    expect(toWireProvider("DeepSeek Harness")).toBe("deepseek");
    expect(toWireProvider("dsh")).toBe("deepseek");
    expect(fromWireProvider("deepseek")).toBe("DeepSeek");

    // Fallback effort list when no authoritative catalog is loaded
    expect(effortOptionsForModel("DeepSeek").map((o) => o.value)).toEqual(["Default", "Low", "Medium", "High", "Extra high", "Max"]);

    const deepseekCatalog: EngineModels = {
      favorites: [],
      engine: "deepseek",
      source: "engine",
      fallback: false,
      error: null,
      checked_at: "2026-12-13T00:00:00Z",
      models: [
        {
          id: "deepseek-reasoner",
          label: "DeepSeek Reasoner",
          description: null,
          is_default: true,
          custom: false,
          options: [],
        },
      ],
      options: [
        {
          id: "config:reasoning_effort",
          label: "Reasoning effort",
          values: [
            { id: "low", label: "Low", default: false },
            { id: "medium", label: "Medium", default: true },
            { id: "high", label: "High", default: false },
            { id: "max", label: "Max", default: false },
          ],
        },
      ],
    };

    expect(effortOptionsForModel("DeepSeek", "deepseek-reasoner", undefined, deepseekCatalog).map((o) => o.value)).toEqual(["Default", "Low", "Medium", "High", "Max"]);
    expect(defaultEffortForModel("DeepSeek", "deepseek-reasoner", "Extra high", deepseekCatalog)).toBe("Medium");
    expect(defaultEffortForModel("DeepSeek", "deepseek-reasoner", "High", deepseekCatalog)).toBe("High");
  });
});
