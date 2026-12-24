import { describe, expect, it } from "vitest";
import type { EngineModels } from "../../../src/api/types.ts";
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
      body: { profiles: [] },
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

    // Trailing-slash / model-only edit preserves revision, verification, and credential (normalized route unchanged).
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
      verification: "tools_verified",
      tools_permitted: true,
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
});
