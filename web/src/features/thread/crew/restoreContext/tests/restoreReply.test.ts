import { afterEach, expect, it, vi } from "vitest";
import { createMockApi } from "../../../../../../mock/api.ts";
import { RESTORE_CANDIDATES } from "../../../../../../mock/crew/sessionViewShared.ts";
import { cancelRestore, getRestoreCandidates, selectRestore } from "../restoreContext";

const workerThreadId = "w-trace-replay-1";
const episode = "compaction:42";
const selectionId = "first";
const candidate = RESTORE_CANDIDATES[0];
const input = { workerThreadId, episode, selectionId, items: [{ id: candidate.id, sourceDigest: candidate.source_digest }] };

afterEach(() => { vi.unstubAllGlobals(); });

it("rejects candidates returned for another worker", async () => {
  vi.stubGlobal("fetch", vi.fn(async () => Response.json({ worker_thread_id: "other", episode, candidates: [candidate] })));
  await expect(getRestoreCandidates("t-done", workerThreadId)).rejects.toMatchObject({ code: "invalid_response" });
});

it.each([
  { episode, selection_id: "replacement" },
  { episode: "compaction:43", selection_id: selectionId },
])("rejects select and cancel replies for another selection or episode ($episode, $selection_id)", async (identity) => {
  vi.stubGlobal("fetch", vi.fn(async () => Response.json({ ...identity, state: "requested" })));
  await expect(selectRestore("t-done", input)).rejects.toMatchObject({ code: "invalid_response" });
  await expect(cancelRestore("t-done", input)).rejects.toMatchObject({ code: "invalid_response" });
});

it("keeps cancelled mock replies idempotent before and after a replacement until reset", () => {
  const api = createMockApi({ stepMs: 0 });
  api.reset("crew-restore-context");
  const route = "/api/crew/threads/t-done/session/restore/";
  const first = { worker_thread_id: workerThreadId, episode, selection_id: selectionId };
  const items = [{ id: candidate.id, source_digest: candidate.source_digest }];
  const select = (id: string) => api.handle("POST", route + "select", { ...first, selection_id: id, items });
  const cancel = () => api.handle("POST", route + "cancel", first);
  expect(select(selectionId).body).toMatchObject({ state: "requested" });
  const cancelled = cancel();
  expect(cancelled.body).toMatchObject({ state: "cancelled" });
  expect(select(selectionId)).toEqual(cancelled);
  expect(select("second").body).toMatchObject({ state: "requested" });
  expect(select(selectionId)).toEqual(cancelled);
  expect(cancel()).toEqual(cancelled);
  expect(select("third").status).toBe(409);
  expect(api.handle("POST", route + "select", { ...first, items: [] }).status).toBe(422);
  api.reset("crew-restore-context-cancelled");
  expect(select("second").body).toMatchObject({ state: "requested" });
  expect(select("sel-restore-cancelled").body).toMatchObject({ state: "cancelled" });
  api.reset("crew-restore-context");
  expect(cancel().status).toBe(404);
  expect(select(selectionId).body).toMatchObject({ state: "requested" });
});
