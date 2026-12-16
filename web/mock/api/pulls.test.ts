// @vitest-environment node
import { expect, it } from "vitest";
import { createMockApi } from "../api";

it("returns matching approval files, counts and linked conversations for both project identifiers", () => {
  const api = createMockApi();
  for (const project of ["p-app", "orbyn-engineering-app"]) {
    const path = "/api/projects/" + project + "/pulls/42";
    const read = (part = "") => api.handle("GET", path + part).body;
    expect(read()).toMatchObject({ changed_files: 3, additions: 42, deletions: 3 });
    expect(read("/files")).toMatchObject([
      { path: "crates/orbyn-core/src/approvals.rs", additions: 14, deletions: 2 },
      { path: "crates/orbyn-core/src/run_owner.rs", additions: 6, deletions: 1 },
      { path: expect.stringContaining("approval_expiry"), additions: 22, deletions: 0 },
    ]);
    expect(read("/comments")).toMatchObject({ threads: [
      { path: "crates/orbyn-core/src/approvals.rs" }, { path: expect.stringContaining("approval_expiry") },
    ] });
    expect(read("/breakdown")).toEqual({ files: 3, modified: 2, added: 1, deleted: 0, renamed: 0, additions: 42, deletions: 3 });
    expect(read("/linked-threads")).toMatchObject([{ id: "t-approval", project_id: "p-app" }]);
  }
  expect(api.handle("GET", "/api/projects/p-site/pulls/42/linked-threads").status).toBe(404);
});

it("serves review scenarios including partial progress, listed pulls and closed rows", () => {
  const api = createMockApi();
  api.reset("pulls-resume");
  for (const number of [202, 139, 1142]) {
    const path = "/api/projects/p-app/pulls/" + number;
    expect(api.handle("GET", path).body).toMatchObject({ pull: { number }, changed_files: 2 });
    expect(api.handle("GET", path + "/files").body).toMatchObject([{ viewed: true }, { viewed: false }]);
    expect(api.handle("GET", path + "/breakdown").body).toMatchObject({ files: 2, modified: 2, additions: 4, deletions: 3 });
    expect(api.handle("GET", path + "/linked-threads").body).toEqual([]);
  }
});
