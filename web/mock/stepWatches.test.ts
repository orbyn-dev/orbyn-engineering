// @vitest-environment node
import { expect, it } from "vitest";
import type { StepWatch } from "../src/generated/StepWatch";
import { createMockApi } from "./api";

const inbox = "/api/step-watches/needs-you";
const history = "/api/projects/p-app/step-watches";
const thread = "/api/threads/t-done/step-watches";
const review = "/api/threads/t-done/pulls/184/step-watch/review";

it("keeps the three watch reads empty by default and shares one scoped failure across them", () => {
  const api = createMockApi();
  for (const path of [inbox, history, thread, thread + "?repo_id=p-site"]) {
    expect(api.handle("GET", path)).toEqual({ status: 200, body: [] });
  }
  api.reset("crew-step-watch-failed");
  expect(api.handle("GET", "/api/crew/background").body).toMatchObject({ crews: [] });
  expect(api.handle("GET", "/api/crew/autopilot/review").body).toMatchObject({ items: [] });
  const [card] = api.handle("GET", inbox).body as StepWatch[];
  expect(card).toMatchObject({ status: "failing", number: 184, step: { revision: 3, step_id: "verify" } });
  for (const path of [history, thread]) expect(api.handle("GET", path).body).toEqual([card]);
  for (const path of ["/api/projects/p-site/step-watches", thread + "?repo_id=p-site", "/api/threads/t-empty/step-watches"]) {
    expect(api.handle("GET", path).body).toEqual([]);
  }
  expect(api.handle("POST", review, { id: card!.id, head: card!.head }).body).toEqual(card);
  expect(api.handle("POST", review, { id: card!.id, head: "changed" }).status).toBe(409);
  api.reset("crew-step-watch-activity");
  expect(api.handle("GET", history).body).toMatchObject([{ status: "passing" }, { status: "superseded" }]);
  expect(api.handle("GET", inbox).body).toEqual([]);
  api.reset("default");
  expect(api.handle("GET", history).body).toEqual([]);
});

it("keeps the legacy watch and an obsolete binding distinct from the current plan", () => {
  const api = createMockApi();
  api.reset("crew-step-watch-conflict");
  expect(api.handle("GET", "/api/threads/t-done/watches").body).toMatchObject([{ number: 184 }]);
  expect(api.handle("GET", thread).body).toEqual([]);
  api.reset("crew-step-watch-stale");
  expect(api.handle("GET", thread).body).toMatchObject([{ coverage: "stale", step: { revision: 3 } }]);
  expect(api.handle("GET", "/api/threads/t-done/session-plan").body).toMatchObject({ revision: 4 });
});
