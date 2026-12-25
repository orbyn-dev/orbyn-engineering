import { beforeEach, describe, expect, it } from "vitest";
import { createMockApi, type MockApi } from "../api.ts";
import { createPhotoConversionMock } from "../attachments.ts";
import { resolveMockSelection } from "../crew/selection.ts";
import { RESTORE_CANDIDATES } from "../crew/sessionViewShared.ts";
import { createCrewChannelMock } from "../crewChannel.ts";
import { createCrewDashboardMock } from "../crewDashboard.ts";
import { escapeReportOf } from "../escapeReport.ts";
import { createLibraryMock } from "../library.ts";
import { createReposMock } from "../repos.ts";

let api: MockApi;
beforeEach(() => {
  api = createMockApi({ stepMs: 0 });
  api.reset("crew");
});

const list = (project: string) => api.handle("GET", "/api/crew/projects/" + project + "/workflows");
const remove = (project: string, id: string) => api.handle("DELETE", "/api/crew/projects/" + project + "/workflows/" + id);

interface Row { id: string; project_id: string; name: string; step_count: number; counts: { work: number; check: number; review: number; delivery: number }; steps: Array<{ id: string; label: string; kind: string; role: string; depends_on: string[]; review: boolean; review_kind?: string; check?: { kind: string; commands: string[] }; prompt_template?: string }>; created_at: string; updated_at: string; }

describe("R17 reusable Crew workflows mock (W2 contract v1)", () => {
  it("serves the three saved workflows sorted by name with inline steps, counts and prompts", () => {
    const answer = list("p-app");
    expect(answer.status).toBe(200);
    const body = answer.body as { project_id: string; workflows: Row[] };
    expect(body.project_id).toBe("p-app");
    expect(body.workflows.map((row) => row.name)).toEqual(["Bug fix", "Changelog only", "Release"]);
    const bug = body.workflows[0]!;
    expect(bug).toMatchObject({
      id: "wf-qa-1", project_id: "p-app", name: "Bug fix", step_count: 3,
      counts: { work: 1, check: 1, review: 1, delivery: 0 },
    });
    expect(bug.steps.map((step) => [step.id, step.kind, step.role, step.depends_on, step.review])).toEqual([
      ["step-fix", "work", "builder", [], false],
      ["step-check", "check", "tester", ["step-fix"], false],
      ["step-review", "review", "reviewer", ["step-fix", "step-check"], true],
    ]);
    expect(bug.steps[1]!.check).toEqual({ kind: "command", commands: ["npm test -- approval"] });
    expect(bug.steps[2]!.review_kind).toBe("independent");
    expect(bug.steps.every((step) => (step.prompt_template ?? "").includes("{objective}"))).toBe(true);

    const release = body.workflows[2]!;
    expect(release).toMatchObject({
      id: "wf-qa-2", name: "Release", step_count: 4,
      counts: { work: 1, check: 1, review: 1, delivery: 1 },
    });
    expect(release.steps[3]).toMatchObject({ id: "step-deliver", kind: "delivery", role: "lead", label: "Open the release PR" });
    expect(release.steps[3]!.depends_on).toEqual(["step-notes", "step-checks", "step-review"]);

    // Changelog only has no prompt templates, so the UI shows no Prompts indicator.
    const changelog = body.workflows[1]!;
    expect(changelog.id).toBe("wf-qa-3");
    expect(changelog.steps.every((step) => step.prompt_template === undefined)).toBe(true);
    expect(bug.created_at).toBe("2026-12-16T10:00:00Z");
    expect(bug.updated_at).toBe("2026-12-16T10:00:00Z");
    expect(release.updated_at).toBe("2026-12-15T10:00:00Z");
    expect(release.steps.every((step) => step.prompt_template === undefined)).toBe(true);
    expect(release.steps[1]!.check).toEqual({ kind: "project", commands: [] });
  });

  it("deletes a workflow once (200 null), then returns 404; deletion persists until reset", () => {
    expect(remove("p-app", "wf-qa-3").status).toBe(200);
    expect((list("p-app").body as { workflows: Row[] }).workflows.map((row) => row.id)).toEqual(["wf-qa-1", "wf-qa-2"]);
    const second = remove("p-app", "wf-qa-3");
    expect(second.status).toBe(404);
    expect(second.body).toEqual({ code: "not_found", message: "workflow wf-qa-3 not found" });
    api.reset("crew");
    expect((list("p-app").body as { workflows: Row[] }).workflows).toHaveLength(3);
  });

  it("serves an empty list on crew-empty, 404 for an unknown project, 403 for locked, and no Person save route", () => {
    api.reset("crew-empty");
    expect(list("p-app").body).toEqual({ project_id: "p-app", workflows: [] });
    api.reset("crew");
    expect(list("p-nope").status).toBe(404);
    expect(remove("p-nope", "wf-qa-1").status).toBe(404);
    const locked = list("locked");
    expect(locked.status).toBe(403);
    expect(locked.body).toEqual({ code: "forbidden", message: "You can't manage workflows in this project." });
    expect(remove("locked", "wf-qa-1").status).toBe(403);
    // There is no Person save/use route: POST/PUT/PATCH leave the route unanswered (404 at the edge).
    for (const method of ["POST", "PUT", "PATCH"]) {
      expect(api.handle(method, "/api/crew/projects/p-app/workflows", { name: "Fake" }).status).toBe(404);
    }
    // Preview off: the route is absent outside the crew scenarios.
    api.reset("default");
    expect(list("p-app").status).toBe(404);
  });
});

describe("mock parity and edge-case regressions", () => {
  it("attachments mock rejects an already-aborted AbortSignal", async () => {
    const controller = new AbortController();
    controller.abort();
    const mock = createPhotoConversionMock({ delayMs: 5 });
    const file = new File([new Uint8Array([1, 2, 3])], "photo.png", { type: "image/png" });
    await expect(mock.convert("t1", file, controller.signal)).rejects.toMatchObject({ name: "AbortError" });
  });

  it("crew selection mock normalizes provider aliases in both recordResolved and resolveMockSelection", () => {
    const baseBot = {
      id: "build",
      name: "Builder",
      role: "builder",
      face_shape: "hex",
      face_color: "blue",
      provider: "Claude SDK",
      model: "default",
      worktree_isolated: true,
      enabled: true,
    } as const;
    // "xhigh" is in ALL_EFFORTS but NOT offered by Claude's default model (sonnet-4.6),
    // so legacy resolution must flag it ambiguous only when "Claude SDK" normalizes to "claude".
    const legacy = resolveMockSelection({ ...baseBot, effort: "xhigh" }, undefined);
    expect(legacy.resolved).toMatchObject({ ambiguous: true, legacy_original: "Extra high" });
    expect(legacy.resolved.effort).toBeUndefined();

    // "ultracode" is offered ONLY by Claude's default model (sonnet-4.6) and NOT in ALL_EFFORTS,
    // so recordResolved accepts it only when "Claude SDK" normalizes to "claude".
    const fromRecord = resolveMockSelection(
      { ...baseBot, effort: "default" },
      {
        version: 1,
        provider: "Claude SDK",
        model: "default",
        effort: { id: "ultracode" },
        options: {},
      },
    );
    expect(fromRecord.resolved).toMatchObject({ effort: "ultracode", ambiguous: false, from_record: true });
  });

  it("restoreDigest produces 64-character hex digests for all restore candidates", () => {
    for (const candidate of RESTORE_CANDIDATES) {
      expect(candidate.source_digest).toMatch(/^[0-9a-f]{64}$/);
    }
  });

  it("crewChannel stop-bot and stop-all preserve thread goal", () => {
    const crew = createCrewChannelMock();
    crew.reset(true);
    const initial = crew.handle("GET", "/api/crew/threads/t-done/bots");
    expect(initial?.status).toBe(200);
    const goal = (initial?.body as { goal?: { id: string } }).goal;
    expect(goal?.id).toBeTruthy();

    const stopOne = crew.handle("POST", "/api/crew/threads/t-done/bots/build/stop", {});
    expect(stopOne?.status).toBe(200);
    expect((stopOne?.body as { goal?: { id: string } }).goal?.id).toBe(goal!.id);

    const stopAll = crew.handle("POST", "/api/crew/threads/t-done/stop-all", {});
    expect(stopAll?.status).toBe(200);
    expect((stopAll?.body as { goal?: { id: string } }).goal?.id).toBe(goal!.id);
  });

  it("crewDashboard gate rejects immediately when init.never is true and signal is already aborted", async () => {
    const controller = new AbortController();
    controller.abort();
    const mock = createCrewDashboardMock({ never: true });
    await expect(mock.trust("orbyn-engineering", controller.signal)).rejects.toMatchObject({ name: "AbortError" });
  });

  it("escapeReport quiet 60-day weeks sum to 14 matching base and by_engine breakdown", () => {
    const report = escapeReportOf("quiet", 60, 1_760_000_000);
    expect(report.merges).toBe(14);
    expect(report.by_engine.rows.map((r) => r.merges)).toEqual([9, 5]);
    expect(report.by_area.rows.map((r) => r.merges)).toEqual([14]);
  });

  it("library mock updateEnvSet enforces case-insensitive uniqueness", async () => {
    const mock = createLibraryMock();
    const created = await mock.createEnvSet({ name: "Staging", description: "", keys: ["A"] });
    const second = await mock.createEnvSet({ name: "Prod", description: "", keys: ["B"] });
    await expect(
      mock.updateEnvSet(second.id, { name: "staging", description: "", keys: ["B"] }, second.revision),
    ).rejects.toMatchObject({ code: "name_taken" });
    const same = await mock.updateEnvSet(created.id, { name: "Staging", description: "ok", keys: ["A"] }, created.revision);
    expect(same.name).toBe("Staging");
  });

  it("provider behavior GET route returns 404 for unknown engineId instead of crashing", () => {
    const mockApi = createMockApi();
    const res = mockApi.handle("GET", "/api/engines/nonexistent/behavior");
    expect(res.status).toBe(404);
  });

  it("repos mock startThread generates unique default branch names per thread", async () => {
    const mock = createReposMock();
    const view = await mock.list("p1");
    const trustedGit = view!.repositories.filter((r) => r.trusted && r.is_git && r.clone === null);
    const choices = trustedGit.slice(0, 2).map((r) => ({ repo_id: r.id, base_branch: r.branches[0] ?? "main" }));
    const first = await mock.startThread("p1", { repos: choices, engine: "claude", model: null, permission_mode: "supervised", message: "one" });
    const second = await mock.startThread("p1", { repos: choices, engine: "claude", model: null, permission_mode: "supervised", message: "two" });
    const firstRepos = await mock.threadRepos(first.id);
    const secondRepos = await mock.threadRepos(second.id);
    expect(firstRepos![0]!.branch).not.toBe(secondRepos![0]!.branch);
  });

  it("secrets mock masks UTF-16 match spans accurately after non-BMP characters", () => {
    const mockApi = createMockApi();
    const res = mockApi.handle("POST", "/api/settings/secrets/patterns/test", {
      kind: "literal",
      pattern: "secret",
      sample: "😀secret!",
    });
    expect(res.status).toBe(200);
    expect((res.body as { masked: string }).masked).toBe("😀••••••!");
  });
});
