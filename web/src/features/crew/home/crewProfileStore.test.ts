import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createCrewChannelMock } from "../../../../mock/crewChannel";
import {
  subscribeThreadChannel,
  ThreadChannelSseParser,
} from "./crewChannelApi";
import { fromWireProvider, toWireProvider } from "./crewProfileCodec";
import {
  DEFAULT_CREW_GLOBAL,
  useCrewProfiles,
} from "./crewProfileStore";

function jsonResponse(body: unknown, status = 200): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { "Content-Type": "application/json" },
  });
}

describe("crewProfileStore live API hydration, persistence, and offline fallback", () => {
  beforeEach(() => {
    useCrewProfiles.setState({
      global: structuredClone(DEFAULT_CREW_GLOBAL),
      projects: {},
    });
  });

  afterEach(() => {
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
          model: "Opus 4.6",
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
          model: "Opus 4.6",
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

  it("gracefully falls back to local Zustand state when offline", async () => {
    vi.spyOn(globalThis, "fetch").mockRejectedValue(new Error("Network unreachable"));

    await expect(useCrewProfiles.getState().hydrateGlobal()).resolves.toBeUndefined();
    useCrewProfiles.getState().setGlobal({ defaultThreadMode: "solo" });
    expect(useCrewProfiles.getState().global.defaultThreadMode).toBe("solo");

    const local = await useCrewProfiles.getState().hydrateProject("proj-offline");
    expect(local.projectId).toBe("proj-offline");
    expect(local.status).toBe("unconfigured");
  });

  it("translates UI provider labels to lowercase Rust engine IDs and back, and skips illegal unconfigured PUT on reset", async () => {
    expect(toWireProvider("Claude SDK")).toBe("claude");
    expect(toWireProvider("Codex")).toBe("codex");
    expect(toWireProvider("OpenCode")).toBe("opencode");
    expect(toWireProvider("Gemini CLI")).toBe("gemini");
    expect(fromWireProvider("claude")).toBe("Claude SDK");
    expect(fromWireProvider("codex")).toBe("Codex");
    expect(fromWireProvider("opencode")).toBe("OpenCode");
    expect(fromWireProvider("gemini")).toBe("Gemini CLI");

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

    useCrewProfiles.getState().saveProjectProfile("proj-codec", { status: "ready" });
    await vi.waitFor(() => {
      expect(bodies.some((b) => b.path === "/api/crew/projects/proj-codec/profile")).toBe(true);
    });
    const putBody = bodies.find((b) => b.path === "/api/crew/projects/proj-codec/profile")?.body as {
      roster: Array<{ provider: string }>;
    };
    expect(putBody.roster.map((r) => r.provider)).toEqual(["claude", "codex", "claude", "opencode"]);

    const countBeforeReset = bodies.length;
    useCrewProfiles.getState().resetProjectToDefaults("proj-codec");
    expect(useCrewProfiles.getState().projects["proj-codec"]?.status).toBe("unconfigured");
    expect(bodies.length).toBe(countBeforeReset);
  });

  it("ThreadChannelSseParser and subscribeThreadChannel keep snapshot/update aligned across keep-alive frames and abort cleanly", async () => {
    const parser = new ThreadChannelSseParser();
    const frames = parser.push(
      ": keep-alive\n\n: another\n\nevent: snapshot\ndata: {\"thread_id\":\"t1\",\"state\":\"idle\",\"bots\":[],\"timestamp\":\"2026-01-01T00:00:00Z\"}\n\n: ping\n\nevent: update\ndata: {\"thread_id\":\"t1\",\"state\":\"dispatched\",\"bots\":[],\"timestamp\":\"2026-01-01T00:00:01Z\"}\n\n",
    );
    expect(frames.map((f) => f.kind)).toEqual(["snapshot", "update"]);

    const snapshots: string[] = [];
    const updates: string[] = [];
    const encoder = new TextEncoder();
    const stream = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(encoder.encode(": keep-alive\n\nevent: snapshot\ndata: {\"thread_id\":\"t1\",\"state\":\"idle\",\"bots\":[],\"timestamp\":\"2026-01-01T00:00:00Z\"}\n\n"));
        controller.enqueue(encoder.encode(": keep-alive\n\nevent: update\ndata: {\"thread_id\":\"t1\",\"state\":\"dispatched\",\"bots\":[],\"timestamp\":\"2026-01-01T00:00:01Z\"}\n\n"));
        controller.close();
      },
    });
    vi.spyOn(globalThis, "fetch").mockResolvedValue(
      new Response(stream, { status: 200, headers: { "Content-Type": "text/event-stream" } }),
    );

    const stop = subscribeThreadChannel("t1", {
      onSnapshot: (e) => snapshots.push(e.state),
      onUpdate: (e) => updates.push(e.state),
    });
    await vi.waitFor(() => {
      expect(snapshots).toEqual(["idle"]);
      expect(updates).toEqual(["dispatched"]);
    });
    stop();
  });
});
