// @vitest-environment node
import { expect, it } from "vitest";
import type { Thread } from "../../../src/generated/Thread";
import { createMockApi } from "../../api";

it("keeps a supervised side conversation in the family while its parent awaits approval", () => {
  const api = createMockApi();
  const path = "/api/threads/t-approval";
  const before = structuredClone(api.handle("GET", path).body) as Thread;
  expect(before.active_run).toBeTruthy();
  const side = api.handle("POST", path + "/fork", { side: true }).body as Thread;
  expect(side).toMatchObject({
    active_run: null,
    lifecycle: { parent_thread_id: before.id, relation: "side_chat", permission_mode: "supervised" },
  });
  const child = "/api/threads/" + side.id;
  expect(api.handle("POST", child + "/fork", { side: true }).status).toBe(400);
  const engine = before.engine === "codex" ? "claude" : "codex";
  expect(api.handle("POST", child + "/switch-engine", { engine, model: null }).body).toMatchObject({ engine });
  expect(api.handle("GET", path).body).toEqual(before);
  expect(api.handle("GET", "/api/threads").body).toContainEqual(expect.objectContaining({ id: side.id }));
  for (const member of [path, child]) {
    expect(api.handle("GET", member + "/family").body).toMatchObject({
      root_thread_id: before.id,
      threads: expect.arrayContaining([expect.objectContaining({ id: side.id, engine })]),
    });
  }
});
