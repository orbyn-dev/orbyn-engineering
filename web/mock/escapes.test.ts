import { expect, it } from "vitest";
import { createMockApi } from "./api";

const write = (api: ReturnType<typeof createMockApi>, id: string, act: string, seen: { state: string; gap: string | null }, extra: object = {}) =>
  api.handle("POST", `/api/crew/escapes/${id}/${act}`, { project: "p-app", seen, ...extra });

it("answers the same confirm twice with 200, as the service answers an unchanged repeat before it checks stale", () => {
  const api = createMockApi();
  api.reset("crew-escapes");
  const seen = { state: "possible", gap: null };
  expect(write(api, "esc-cookie", "confirm", seen).status).toBe(200);
  expect(write(api, "esc-cookie", "confirm", seen).status).toBe(200);
});

it("answers the same dismiss twice with 200", () => {
  const api = createMockApi();
  api.reset("crew-escapes");
  const seen = { state: "possible", gap: null };
  expect(write(api, "esc-shortcut", "dismiss", seen).status).toBe(200);
  expect(write(api, "esc-shortcut", "dismiss", seen).status).toBe(200);
});

it("counts a same gap as unchanged only when a person set it; else a stale view is refused", () => {
  const api = createMockApi();
  api.reset("crew-escapes");
  const seen = { state: "confirmed", gap: null };
  expect(write(api, "esc-session", "gap", seen, { gap: "test_gap" }).status).toBe(200);
  expect(write(api, "esc-session", "gap", seen, { gap: "test_gap" }).status).toBe(200);
  expect(write(api, "esc-session", "gap", seen, { gap: "tooling_gap" }).status).toBe(409);
});

it("escape-route-counts: answers one area's engines busiest first with the three states apart, and an empty area honestly", () => {
  const api = createMockApi();
  api.reset("crew-escapes");
  const auth = api.handle("GET", "/api/crew/escapes/counts?project=p-app&area=web%2Fauth", undefined);
  expect(auth.status).toBe(200);
  const body = auth.body as { merges: number; truncated: boolean; engines: { engine: string; merges: number; confirmed: number; possible: number; low_sample: boolean }[] };
  expect(body.engines.map((one) => one.engine)).toEqual(["claude", "codex"]);
  expect(body.engines[0]).toMatchObject({ merges: 14, confirmed: 2, possible: 1, low_sample: false });
  expect(body.engines[1]).toMatchObject({ merges: 9, confirmed: 1, low_sample: true });
  expect(body.merges).toBe(23);
  const none = api.handle("GET", "/api/crew/escapes/counts?project=p-app&area=web%2Fnone", undefined);
  expect(none.body).toMatchObject({ merges: 0, engines: [], truncated: false });
  expect(api.handle("GET", "/api/crew/escapes/counts?project=p-app&area=", undefined).status).toBe(400);
});

it("escape-route-shifted: a damaged log answers 500 on the counts read too", () => {
  const api = createMockApi();
  api.reset("crew-escapes-unreadable");
  expect(api.handle("GET", "/api/crew/escapes/counts?project=p-app&area=web%2Fapp", undefined).status).toBe(500);
});

it("escape-route-shifted: the default scenario has web/api merges for both engines at the threshold, within the project's totals", () => {
  const api = createMockApi();
  api.reset("crew-escapes");
  const body = api.handle("GET", "/api/crew/escapes/counts?project=p-app&area=web%2Fapi", undefined).body as { engines: { engine: string; merges: number; low_sample: boolean }[] };
  expect(body.engines).toEqual([expect.objectContaining({ engine: "claude", merges: 11, low_sample: false }), expect.objectContaining({ engine: "codex", merges: 10, low_sample: false })]);
  expect(body.engines[0]?.merges).toBeLessThanOrEqual(21);
  expect(body.engines[1]?.merges).toBeLessThanOrEqual(12);
});

it("escape-route-counts: the low-sample repo's feed escape is counted in web/feed, within the project's merges", () => {
  const api = createMockApi();
  api.reset("crew-escapes-low");
  const feed = api.handle("GET", "/api/crew/escapes/counts?project=p-app&area=web%2Ffeed", undefined).body as { merges: number; engines: { engine: string; merges: number; confirmed: number; low_sample: boolean }[] };
  expect(feed.engines).toEqual([expect.objectContaining({ engine: "claude", merges: 1, confirmed: 1, low_sample: true })]);
  expect(feed.merges).toBeLessThanOrEqual(4);
});
