import { describe, expect, it } from "vitest";
import type { EngineModels, EngineStatus } from "../../../src/api/types.ts";
import { createMockApi } from "../../api.ts";
import { ORBYN_HARNESS_SETUP_PROBLEM } from "../../fixtures/core.ts";
import { resolveEndpointUrls } from "./helpers.ts";
import { createHarnessMock } from "./store.ts";

describe("createHarnessMock", () => {
  it("handles full profile lifecycle, secret binding, endpoint revision bump, tool verification, discovery, and scope inheritance", () => {
    let latestCatalog: EngineModels | null = null;
    const mock = createHarnessMock({
      now: () => "2026-12-24T10:00:00Z",
      onCatalogChanged: (models) => {
        latestCatalog = models;
      },
    });
    const q = (raw = "") => new URLSearchParams(raw);

    // Starts empty with empty catalog.
    expect(mock.handle("GET", "/api/harness/profiles", q(), undefined)).toEqual({
      status: 200,
      body: { profiles: [], local_credential_store: true },
    });

    // Discovery requires key for remote provider, succeeds with write-only api_key without persisting.
    const noKeyDisc = mock.handle("POST", "/api/harness/discover-models", q(), {
      protocol: "open_ai_responses",
      url_mode: "base_url",
      endpoint_url: "https://api.openai.com/v1",
      auth_mode: "bearer_key",
      explicit_local_trust: false,
    });
    expect(noKeyDisc?.status).toBe(200);
    expect((noKeyDisc?.body as { error: string | null }).error).toMatch(/API key/i);

    const okDisc = mock.handle("POST", "/api/harness/discover-models", q(), {
      protocol: "open_ai_responses",
      url_mode: "base_url",
      endpoint_url: "https://api.openai.com/v1",
      auth_mode: "bearer_key",
      api_key: "sk-live-preview",
      explicit_local_trust: false,
    });
    expect((okDisc?.body as { discovered_models: string[] }).discovered_models).toContain("gpt-5.2");
    expect((mock.handle("GET", "/api/harness/profiles", q(), undefined)?.body as { profiles: unknown[] }).profiles).toHaveLength(0);

    // Upsert with write-only api_key stores has_credential: true without echoing secret.
    const created = mock.handle("POST", "/api/harness/profiles", q(), {
      profile_id: "openai",
      name: "OpenAI",
      protocol: "open_ai_responses",
      url_mode: "base_url",
      endpoint_url: "https://api.openai.com/v1",
      auth_mode: "bearer_key",
      api_key: "sk-secret-123",
      model_id: "gpt-5.2",
      allowed_models: ["gpt-5.2", "o4-mini"],
      explicit_local_trust: false,
    });
    expect(created?.status).toBe(200);
    expect(JSON.stringify(created?.body)).not.toContain("sk-secret-123");
    expect(created?.body).toMatchObject({
      profile_id: "openai",
      has_credential: true,
      credential_ref: "harness:openai/API_KEY",
      verification: "configured",
      tools_permitted: false,
      revision: 1,
    });

    // Reject duplicate name on a different profile_id.
    const dup = mock.handle("POST", "/api/harness/profiles", q(), {
      profile_id: "openai-2",
      name: "OpenAI",
      protocol: "open_ai_responses",
      url_mode: "base_url",
      endpoint_url: "https://api.openai.com/v1",
      auth_mode: "bearer_key",
      model_id: "gpt-5.2",
      explicit_local_trust: false,
    });
    expect(dup?.status).toBe(409);

    for (const stale of [{ revision: 2 }, { probe_generation: "another" }, { capability_version: 2 }]) {
      const rejected = mock.handle("POST", "/api/harness/profiles/openai/test", q(), {
        expected: { revision: 1, probe_generation: "", capability_version: 1, ...stale },
        allow_metered_tool_probe: true,
      });
      expect(rejected?.status).toBe(400);
    }

    // Tool probe sets status & verification to tools_verified + tools_permitted: true and syncs dynamic catalog.
    const probed = mock.handle("POST", "/api/harness/profiles/openai/test", q(), {
      allow_metered_tool_probe: true,
    });
    expect(probed?.status).toBe(200);
    expect(probed?.body).toMatchObject({
      status: "tools_verified",
      verification: "tools_verified",
      metered_tokens_sent: true,
    });
    expect(latestCatalog).not.toBeNull();
    expect(latestCatalog!.models.map((m) => m.id)).toEqual(["openai:gpt-5.2", "openai:o4-mini"]);

    expect(latestCatalog!.models.map((m) => m.supports_tools)).toEqual([true, false]);
    expect(mock.handle("POST", "/api/harness/profiles/openai/test", q(), { model_id: "missing" })?.status).toBe(400);
    const second = mock.handle("POST", "/api/harness/profiles/openai/test", q(), {
      model_id: "o4-mini", allow_metered_text_probe: true,
    });
    expect(second?.body).toMatchObject({
      model_id: "o4-mini", verification: "text_verified", capabilities: { observed_tools: null },
      profile: { verification: "tools_verified", model_evidence: { "o4-mini": { verification: "text_verified" } } },
    });

    // Changing the primary model retains the credential but never inherits coding tool access.
    const modelEdit = mock.handle("POST", "/api/harness/profiles", q(), {
      profile_id: "openai",
      name: "OpenAI",
      protocol: "open_ai_responses",
      url_mode: "base_url",
      endpoint_url: "https://api.openai.com/v1/",
      auth_mode: "bearer_key",
      model_id: "o4-mini",
      allowed_models: ["gpt-5.2", "o4-mini"],
      explicit_local_trust: false,
    });
    expect(modelEdit?.body).toMatchObject({
      revision: 1,
      verification: "configured",
      tools_permitted: false,
      has_credential: true,
    });

    // Endpoint change bumps revision and clears has_credential if no new api_key supplied.
    const urlEdit = mock.handle("POST", "/api/harness/profiles", q(), {
      profile_id: "openai",
      name: "OpenAI",
      protocol: "open_ai_responses",
      url_mode: "base_url",
      endpoint_url: "https://gateway.example.com/v1",
      auth_mode: "bearer_key",
      model_id: "o4-mini",
      allowed_models: ["o4-mini"],
      explicit_local_trust: false,
    });
    expect(urlEdit?.body).toMatchObject({
      revision: 2,
      verification: "configured",
      tools_permitted: false,
      has_credential: false,
    });

    expect(mock.handle("PUT", "/api/harness/profiles/openai/secret", q(), {
      api_key: "test-only", expected_revision: 1,
    })?.status).toBe(409);
    expect(mock.handle("POST", "/api/harness/profiles", q(), {
      profile_id: "openai", name: "OpenAI", expected_revision: 0, model_id: "o4-mini",
      protocol: "open_ai_responses", url_mode: "base_url", endpoint_url: "https://api.openai.com/v1",
      auth_mode: "bearer_key", explicit_local_trust: false,
    })?.status).toBe(409);
    expect(mock.handle("DELETE", "/api/harness/profiles/openai", q("expected_revision=1"), undefined)?.status).toBe(409);
    expect(mock.handle("POST", "/api/harness/profiles/openai/revoke", q("expected_revision=1"), undefined)?.status).toBe(409);
    // PUT /secret re-stores write-only key.
    const rekey = mock.handle("PUT", "/api/harness/profiles/openai/secret", q(), { api_key: "sk-new-key" });
    expect(rekey?.status).toBe(200);
    expect(rekey?.body).toMatchObject({ has_credential: true, credential_revoked: false });

    // Effective model inheritance: global -> project override -> reset.
    mock.handle("PUT", "/api/harness/effective-model", q(), { profile_id: "openai", model_override: "o4-mini" });
    const inherited = mock.handle("GET", "/api/harness/effective-model", q("project_id=p-app"), undefined);
    expect((inherited?.body as { effective: { source_scope: unknown; model_id: string } }).effective).toMatchObject({
      source_scope: { kind: "global" },
      model_id: "o4-mini",
    });

    mock.handle("PUT", "/api/harness/effective-model", q(), {
      project_id: "p-app",
      profile_id: "openai",
      model_override: "gpt-5.2",
    });
    const overridden = mock.handle("GET", "/api/harness/effective-model", q("project_id=p-app"), undefined);
    expect((overridden?.body as { effective: { source_scope: unknown; model_id: string } }).effective).toMatchObject({
      source_scope: { kind: "project", project_id: "p-app" },
      model_id: "gpt-5.2",
    });

    // Clearing profile_id with a non-empty model_override is rejected (400 invalid_input).
    const badClear = mock.handle("PUT", "/api/harness/effective-model", q(), {
      project_id: "p-app",
      profile_id: null,
      model_override: "gpt-5.2",
    });
    expect(badClear?.status).toBe(400);

    const cleared = mock.handle("PUT", "/api/harness/effective-model", q(), {
      project_id: "p-app",
      profile_id: null,
    });
    expect((cleared?.body as { effective: { source_scope: unknown; model_id: string } }).effective).toMatchObject({
      source_scope: { kind: "global" },
      model_id: "o4-mini",
    });

    // Revoke -> POST /test returns HTTP 200 status="failed" with "credential has been revoked".
    const revoked = mock.handle("POST", "/api/harness/profiles/openai/revoke", q(), undefined);
    expect(revoked?.body).toMatchObject({ credential_revoked: true, has_credential: false, verification: "restricted" });
    const prevVersion = (revoked?.body as { capabilities: { version: number } }).capabilities.version;

    const revokedTest = mock.handle("POST", "/api/harness/profiles/openai/test", q(), { allow_metered_tool_probe: true });
    expect(revokedTest?.status).toBe(200);
    expect(revokedTest?.body).toMatchObject({
      status: "failed",
      error: "credential has been revoked",
      models_probe_url: null,
    });

    // Recovering from restricted via PUT /secret clears observed_tools and bumps capabilities.version.
    const recovered = mock.handle("PUT", "/api/harness/profiles/openai/secret", q(), { api_key: "sk-recovered" });
    expect(recovered?.status).toBe(200);
    expect(recovered?.body).toMatchObject({
      has_credential: true,
      credential_revoked: false,
      verification: "configured",
      capabilities: { observed_tools: null, version: prevVersion + 1 },
      endpoint_capabilities: { tools: "unverified" },
    });

    // Unversioned base URL inserts /v1, while full_route omits models_probe_url.
    const unversionedDisc = mock.handle("POST", "/api/harness/discover-models", q(), {
      protocol: "open_ai_chat_completions",
      url_mode: "base_url",
      endpoint_url: "https://api.deepseek.com",
      auth_mode: "bearer_key",
      api_key: "sk-ds",
      explicit_local_trust: false,
    });
    expect(unversionedDisc?.body).toMatchObject({ models_probe_url: "https://api.deepseek.com/v1/models", error: null });

    const betaDisc = mock.handle("POST", "/api/harness/discover-models", q(), {
      protocol: "open_ai_chat_completions",
      url_mode: "base_url",
      endpoint_url: "https://generativelanguage.googleapis.com/v1beta",
      auth_mode: "bearer_key",
      api_key: "AIza-test",
      explicit_local_trust: false,
    });
    expect(betaDisc?.body).toMatchObject({
      models_probe_url: "https://generativelanguage.googleapis.com/v1beta/models",
      error: null,
    });

    const fullRouteDisc = mock.handle("POST", "/api/harness/discover-models", q(), {
      protocol: "open_ai_chat_completions",
      url_mode: "full_route",
      endpoint_url: "https://api.deepseek.com/v1/chat/completions",
      auth_mode: "bearer_key",
      api_key: "sk-ds",
      explicit_local_trust: false,
    });
    expect(fullRouteDisc?.body).toMatchObject({ models_probe_url: null });

    const del = mock.handle("DELETE", "/api/harness/profiles/openai", q(), undefined);
    expect(del?.status).toBe(204);
    expect((mock.handle("GET", "/api/harness/effective-model", q(), undefined)?.body as { effective: unknown }).effective).toBeNull();
  });

  it("registers orbyn-harness in mock GET /api/engines and syncs auth, readiness, and catalog across profile lifecycle and reset", () => {
    const api = createMockApi();
    const harnessEngine = () =>
      (api.handle("GET", "/api/engines").body as EngineStatus[]).find((engine) => engine.id === "orbyn-harness");
    const harnessReadiness = () =>
      api.handle("GET", "/api/engines/orbyn-harness/readiness").body as {
        stages: { step: string; status: string; detail?: string }[];
        first_failing_step?: string;
      };

    // Starts registered as native + logged_out with honest readiness stages matching orbynd.
    expect(harnessEngine()).toMatchObject({
      id: "orbyn-harness",
      name: "Orbyn Harness",
      tier: "native",
      installed: true,
      path: "orbyn-harness",
      version: "native",
      auth: "logged_out",
      problem: ORBYN_HARNESS_SETUP_PROBLEM,
    });
    const readiness0 = harnessReadiness();
    expect(readiness0.first_failing_step).toBe("authenticated");
    expect(readiness0.stages.find((s) => s.step === "runtime_reachable")?.status).toBe("ready");
    expect(readiness0.stages.find((s) => s.step === "authenticated")?.detail).toBe(ORBYN_HARNESS_SETUP_PROBLEM);

    // Connecting a usable profile flips auth -> logged_in, clears problem, marks readiness authenticated, and marks primary model default.
    const saved = api.handle("POST", "/api/harness/profiles", {
      profile_id: "anthropic",
      name: "Anthropic",
      protocol: "anthropic_messages",
      url_mode: "base_url",
      endpoint_url: "https://api.anthropic.com",
      auth_mode: "anthropic_api_key",
      api_key: "sk-ant-mock-live",
      model_id: "claude-sonnet-4-6",
      allowed_models: ["claude-opus-4-6", "claude-sonnet-4-6"],
      explicit_local_trust: false,
    });
    expect(saved.status).toBe(200);
    expect(harnessEngine()).toMatchObject({ auth: "logged_in", problem: null });
    const readiness1 = harnessReadiness();
    expect(readiness1.stages.find((s) => s.step === "authenticated")?.status).toBe("ready");
    expect(readiness1.first_failing_step).not.toBe("authenticated");

    // Adding a second usable profile keeps at most one default model across all profiles.
    const ollama = api.handle("POST", "/api/harness/profiles", {
      profile_id: "ollama",
      name: "Ollama Local",
      protocol: "open_ai_chat_completions",
      url_mode: "base_url",
      endpoint_url: "http://127.0.0.1:11434/v1",
      auth_mode: "none_local_trusted",
      model_id: "qwen2.5-coder:14b",
      allowed_models: ["qwen2.5-coder:14b", "llama3.3:70b"],
      explicit_local_trust: true,
    });
    expect(ollama.status).toBe(200);
    const modelsMulti = api.handle("GET", "/api/engines/orbyn-harness/models").body as EngineModels;
    expect(modelsMulti.source).toBe("engine");
    expect(modelsMulti.models.filter((m) => m.is_default).map((m) => m.id)).toEqual(["anthropic:claude-sonnet-4-6"]);

    // Deleting Ollama leaves Anthropic active; revoking Anthropic reverts auth + readiness -> logged_out.
    expect(api.handle("DELETE", "/api/harness/profiles/ollama").status).toBe(204);
    expect(harnessEngine()).toMatchObject({ auth: "logged_in", problem: null });

    expect(api.handle("POST", "/api/harness/profiles/anthropic/revoke").status).toBe(200);
    expect(harnessEngine()).toMatchObject({ auth: "logged_out", problem: ORBYN_HARNESS_SETUP_PROBLEM });
    expect((api.handle("GET", "/api/engines/orbyn-harness/models").body as EngineModels).models).toEqual([]);
    const readinessRevoked = harnessReadiness();
    expect(readinessRevoked.first_failing_step).toBe("authenticated");
    expect(readinessRevoked.stages.find((s) => s.step === "authenticated")?.detail).toBe(ORBYN_HARNESS_SETUP_PROBLEM);

    // Rotating key restores logged_in + readiness; DELETE reverts engine + readiness -> logged_out.
    expect(api.handle("PUT", "/api/harness/profiles/anthropic/secret", { api_key: "sk-ant-rotated" }).status).toBe(200);
    expect(harnessEngine()).toMatchObject({ auth: "logged_in", problem: null });
    expect(harnessReadiness().stages.find((s) => s.step === "authenticated")?.status).toBe("ready");

    expect(api.handle("DELETE", "/api/harness/profiles/anthropic").status).toBe(204);
    expect(harnessEngine()).toMatchObject({ auth: "logged_out", problem: ORBYN_HARNESS_SETUP_PROBLEM });
    expect((api.handle("GET", "/api/engines/orbyn-harness/models").body as EngineModels).models).toEqual([]);
    expect(harnessReadiness().first_failing_step).toBe("authenticated");

    // Re-add a usable profile then verify reset() returns engine, readiness, and catalog cleanly to logged_out.
    expect(
      api.handle("POST", "/api/harness/profiles", {
        profile_id: "ollama-reset",
        name: "Ollama Reset",
        protocol: "open_ai_chat_completions",
        url_mode: "base_url",
        endpoint_url: "http://127.0.0.1:11434/v1",
        auth_mode: "none_local_trusted",
        model_id: "qwen2.5-coder:14b",
        explicit_local_trust: true,
      }).status,
    ).toBe(200);
    expect(harnessEngine()).toMatchObject({ auth: "logged_in", problem: null });

    api.reset();
    expect(harnessEngine()).toMatchObject({ auth: "logged_out", problem: ORBYN_HARNESS_SETUP_PROBLEM });
    expect((api.handle("GET", "/api/engines/orbyn-harness/models").body as EngineModels).models).toEqual([]);
    const readinessReset = harnessReadiness();
    expect(readinessReset.first_failing_step).toBe("authenticated");
    expect(readinessReset.stages.find((s) => s.step === "runtime_reachable")?.status).toBe("ready");
  });
});

it("preserves sibling model settings and context until explicitly cleared", () => {
  const mock = createHarnessMock({ now: () => "2026-12-24T10:00:00Z", onCatalogChanged: () => {} });
  const save = (patch: Record<string, unknown>) => mock.handle("POST", "/api/harness/profiles", new URLSearchParams(), {
    profile_id: "local", name: "Local", protocol: "open_ai_chat_completions", url_mode: "base_url",
    endpoint_url: "http://localhost:8080/v1", auth_mode: "none_local_trusted", explicit_local_trust: true,
    model_id: "a", allowed_models: ["a", "b"], ...patch,
  })?.body;
  const a = { overrides: { id: "a", context_window: 2048 } };
  save({ max_context_tokens: 4096, model_settings: { a, b: { preferred_effort: "high" } } });
  const updated = save({ max_context_tokens: null, model_settings: { b: {} } });
  expect(updated).toMatchObject({ capabilities: { max_context_tokens: 4096 } });
  expect(updated).toHaveProperty("model_settings", { a });
  const cleared = save({ clear_context_limit: true, model_settings: {} });
  expect(cleared).toHaveProperty("model_settings", {});
  expect(cleared).toHaveProperty("capabilities.max_context_tokens", null);
});
it("previews DeepSeek Messages on the official root and discovers models outside the Anthropic prefix", () => {
  const base = "https://api.deepseek.com";
  expect(resolveEndpointUrls("anthropic_messages", "base_url", base + "/")).toEqual({
    normalizedRoute: base + "/anthropic/v1/messages", modelsProbeUrl: base + "/models",
  });
  for (const custom of [base + ".example", base + "/custom"]) {
    expect(resolveEndpointUrls("anthropic_messages", "base_url", custom)).toEqual({
      normalizedRoute: custom + "/v1/messages", modelsProbeUrl: custom + "/v1/models",
    });
  }
  expect(resolveEndpointUrls("anthropic_messages", "full_route", base + "/v1/messages")).toEqual({
    normalizedRoute: base + "/v1/messages", modelsProbeUrl: null,
  });
  const mock = createHarnessMock({ now: () => "2026-12-24T10:00:00Z", onCatalogChanged: () => {} });
  const result = mock.handle("POST", "/api/harness/discover-models", new URLSearchParams(), {
    protocol: "anthropic_messages", url_mode: "base_url", endpoint_url: base,
    auth_mode: "anthropic_api_key", api_key: "fixture", explicit_local_trust: false,
  });
  expect(result?.body).toMatchObject({ models_probe_url: base + "/models", error: null });
});
