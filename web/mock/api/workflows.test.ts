import { beforeEach, describe, expect, it } from "vitest";
import { createMockApi, type MockApi } from "../api.ts";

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
