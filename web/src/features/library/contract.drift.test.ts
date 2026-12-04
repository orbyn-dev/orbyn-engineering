/**
 * Pins the shapes Eng 3's library and profile routes answer (docs/execution-profiles-and-library.md) to the generated types. Every
 * fixture is declared with the generated type, so a renamed or dropped field fails `tsc`; each answer then goes through the real
 * client and the mock, so a client or mock that reads another key fails here. The key lists are checked against the docs' table.
 */
import { afterEach, expect, expectTypeOf, it, vi } from "vitest";
import { createLibraryMock, libraryFixtures, PINNED_LIMITS } from "../../../mock/library";
import { createProfilesMock } from "../../../mock/profiles";
import type { ApplyProfile } from "../../generated/ApplyProfile";
import type { CopiedSuggestion } from "../../generated/CopiedSuggestion";
import type { CopySuggestion } from "../../generated/CopySuggestion";
import type { EnvSet } from "../../generated/EnvSet";
import type { LibraryKind } from "../../generated/LibraryKind";
import type { LibraryLimits } from "../../generated/LibraryLimits";
import type { LibrarySummary } from "../../generated/LibrarySummary";
import type { ProfileGrant } from "../../generated/ProfileGrant";
import type { RunWorkflow } from "../../generated/RunWorkflow";
import type { RunWorkflowAnswer } from "../../generated/RunWorkflowAnswer";
import type { Suggestions } from "../../generated/Suggestions";
import type { Workflow } from "../../generated/Workflow";
import { grantsFromFailure, profilesApi, setProfilesApi } from "../profiles";
import { libraryApi, setLibraryApi } from "./api";
import type { Copied, LibraryApi } from "./contract";

afterEach(() => { setLibraryApi(null); setProfilesApi(null); vi.unstubAllGlobals(); });
const answer = (status: number, body: unknown) => vi.fn(async (_url: string, _init?: RequestInit) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } }));
const sentBody = (fetching: ReturnType<typeof answer>): unknown => JSON.parse(String(fetching.mock.calls[0]![1]?.body));

/** Type level: the client's views are the generated answers, not copies of them. */
it("types the client's views from the generated answers", () => {
  expectTypeOf<Awaited<ReturnType<LibraryApi["runWorkflow"]>>>().toEqualTypeOf<RunWorkflowAnswer>();
  expectTypeOf<Awaited<ReturnType<LibraryApi["suggestions"]>>>().toEqualTypeOf<Suggestions>();
  expectTypeOf<Awaited<ReturnType<LibraryApi["summary"]>>>().toEqualTypeOf<LibrarySummary | null>();
  expectTypeOf<Awaited<ReturnType<LibraryApi["envSets"]>>>().toEqualTypeOf<EnvSet[]>();
  expectTypeOf<Copied>().toExtend<CopiedSuggestion>();
  expectTypeOf<Copied["kind"]>().toEqualTypeOf<LibraryKind>();
  expectTypeOf<Parameters<LibraryApi["copySuggestion"]>>().toEqualTypeOf<[projectId: string, file: CopySuggestion["file"], index: CopySuggestion["index"]]>();
  expectTypeOf<keyof LibraryLimits>().toEqualTypeOf<"workflows" | "prompts" | "env_sets" | "env_keys_per_set" | "env_sets_per_workflow" | "params_per_item" | "workflow_command_bytes" | "prompt_body_bytes" | "env_value_bytes" | "suggestions_file_bytes" | "import_bytes">();
  expectTypeOf<ProfileGrant>().toEqualTypeOf<"full_access" | "autopilot_full" | "env_values" | "untrusted_source">();
});

it("reads GET /api/library with limits as the flat object of the docs' keys", async () => {
  const summary: LibrarySummary = { workflows: 1, prompts: 2, env_sets: 3, keychain: "ok", limits: PINNED_LIMITS };
  vi.stubGlobal("fetch", answer(200, summary));
  await expect(libraryApi().summary()).resolves.toEqual(summary);
  expect(Object.keys(PINNED_LIMITS).sort()).toEqual(["env_keys_per_set", "env_sets", "env_sets_per_workflow", "env_value_bytes", "import_bytes", "params_per_item", "prompt_body_bytes", "prompts", "suggestions_file_bytes", "workflow_command_bytes", "workflows"]);
});

it("reads a bare-array list answer and the suggestions answer with each entry's file and index", async () => {
  const workflow: Workflow = { id: "w1", name: "W", description: "", command: "x", params: [], env_set_ids: [], source: "local", needs_ack: false, revision: 1, created_at: "t", updated_at: "t" };
  vi.stubGlobal("fetch", answer(200, [workflow]));
  await expect(libraryApi().workflows()).resolves.toEqual([workflow]);
  const found: Suggestions = {
    workflows: [{ file: "workflows.json", index: 2, name: "W", description: "", command: "x", params: [], env_set_names: ["Staging"] }],
    prompts: [{ file: "prompts.json", index: 0, name: "P", description: "", body: "b", params: [] }],
    env_sets: [{ file: "env-sets.json", index: 1, name: "Staging", description: "", keys: ["API_BASE"] }],
    problems: [{ file: "workflows.json", index: 3, code: "invalid_input" }],
  };
  vi.stubGlobal("fetch", answer(200, found));
  await expect(libraryApi().suggestions("p1")).resolves.toEqual(found);
  const mock = await createLibraryMock().suggestions("p1");
  for (const entry of [...mock.workflows, ...mock.prompts, ...mock.env_sets]) expect(entry).toMatchObject({ file: expect.any(String), index: expect.any(Number) });
});

it("copies by { file, index } and runs to { terminal_id }", async () => {
  const body: CopySuggestion = { file: "workflows.json", index: 2 };
  const created: CopiedSuggestion = { kind: "prompt", entry: { id: "p1", name: "P", description: "", body: "b", params: [], source: "repo", revision: 1, created_at: "t", updated_at: "t" } };
  const copying = answer(201, created);
  vi.stubGlobal("fetch", copying);
  await expect(libraryApi().copySuggestion("p1", body.file, body.index)).resolves.toEqual(created);
  expect(sentBody(copying)).toEqual(body);
  const run: RunWorkflowAnswer = { terminal_id: "term-1" };
  const running = answer(200, run);
  vi.stubGlobal("fetch", running);
  await expect(libraryApi().runWorkflow("w1", {}, { thread_id: "t" })).resolves.toEqual(run);
  // Declared with the generated type, so a renamed or dropped field fails `tsc` as well as this comparison.
  const expected: RunWorkflow = { values: {}, thread_id: "t", ack_grants: [] };
  expect(sentBody(running)).toEqual(expected);
  const mock = createLibraryMock({ fixtures: libraryFixtures() });
  const [first] = await mock.workflows();
  const ran = await mock.runWorkflow(first!.id, {}, { thread_id: "t" });
  expectTypeOf(ran).toEqualTypeOf<RunWorkflowAnswer>();
  expect(Object.keys(ran)).toEqual(["terminal_id"]);
});

it("carries the grants of a 409 confirm_required in detail, from the real client and the profiles mock", async () => {
  vi.stubGlobal("fetch", answer(409, { code: "confirm_required", message: "Confirm.", detail: { grants: ["env_values"], env_sets: [{ name: "Staging", keys: ["API_TOKEN"] }] } }));
  await expect(libraryApi().runWorkflow("w1", {}, { thread_id: "t" })).rejects.toMatchObject({ code: "confirm_required", status: 409, detail: { grants: ["env_values"], env_sets: [{ name: "Staging", keys: ["API_TOKEN"] }] } });
  const body: ApplyProfile = { profile_id: "01j0000000000000000000a003", ack_grants: [] };
  const refused = await createProfilesMock().applyToThread("t1", body).then(() => null, (error: { code: string; detail: unknown }) => error);
  expect(refused).toMatchObject({ code: "confirm_required", detail: { grants: ["full_access", "autopilot_full"] } });
  expect(grantsFromFailure(refused!.detail)).toEqual(["full_access", "autopilot_full"]);
  vi.stubGlobal("fetch", answer(409, { code: "confirm_required", message: "Confirm.", detail: { grants: ["full_access"] } }));
  const failure = await profilesApi().applyToThread("t1", body).then(() => null, (error: { detail: unknown }) => error);
  expect(grantsFromFailure(failure!.detail)).toEqual(["full_access"]);
});
