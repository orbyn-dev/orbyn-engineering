import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type {
  EffectiveHarnessModelResponse,
  ManagedProviderProfile,
  ProfileConnectionTestResult,
  UpsertProfileSpec,
} from "../../../../api/endpoints/harness";
import { HarnessConnectionsSection } from "./HarnessConnectionsSection";

function makeProfile(overrides: Partial<ManagedProviderProfile> = {}): ManagedProviderProfile {
  return {
    profile_id: "openai-prod",
    name: "OpenAI Prod",
    protocol: "open_ai_responses",
    url_mode: "base_url",
    endpoint_url: "https://api.openai.com/v1",
    normalized_route: "https://api.openai.com/v1/responses",
    is_local_loopback: false,
    explicit_local_trust: false,
    auth_mode: "bearer_key",
    credential_ref: "openai-api-key",
    credential_revoked: false,
    model_id: "gpt-4.1",
    allowed_models: ["gpt-4.1"],
    extra_headers: { "x-org": "acme" },
    verification: "tools_verified",
    capabilities: { declared_tools: true, observed_tools: true, declared_streaming: true, observed_streaming: true, max_context_tokens: 128000, version: 2 },
    endpoint_capabilities: { streaming: "verified", tools: "verified", model_listing: "verified" },
    tools_permitted: true,
    revision: 2,
    ...overrides,
  };
}

function makeLocalProfile(): ManagedProviderProfile {
  return makeProfile({
    profile_id: "local-ollama",
    name: "Local Ollama",
    protocol: "open_ai_chat_completions",
    endpoint_url: "http://127.0.0.1:11434/v1",
    normalized_route: "http://127.0.0.1:11434/v1/chat/completions",
    is_local_loopback: true,
    explicit_local_trust: true,
    auth_mode: "none_local_trusted",
    credential_ref: null,
    model_id: "qwen2.5-coder:7b",
    allowed_models: ["qwen2.5-coder:7b"],
    extra_headers: {},
    verification: "text_verified",
    capabilities: { declared_tools: true, observed_tools: null, declared_streaming: true, observed_streaming: true, max_context_tokens: null, version: 1 },
    endpoint_capabilities: { streaming: "verified", tools: "unverified", model_listing: "unsupported" },
    tools_permitted: false,
    revision: 1,
  });
}

const json = (body: unknown, status = 200) =>
  status === 204
    ? new Response(null, { status: 204 })
    : new Response(JSON.stringify(body), { status, headers: { "Content-Type": "application/json" } });

interface MockCall { method: string; url: string; body: unknown; signal?: AbortSignal | null }

describe("HarnessConnectionsSection", () => {
  let calls: MockCall[];

  beforeEach(() => { calls = []; });
  afterEach(() => { vi.restoreAllMocks(); });

  function installFetch(handler: (call: MockCall) => Promise<Response> | Response) {
    vi.spyOn(globalThis, "fetch").mockImplementation(async (input, init) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.toString() : input.url;
      const call: MockCall = {
        method: (init?.method ?? "GET").toUpperCase(),
        url,
        body: typeof init?.body === "string" ? JSON.parse(init.body) : undefined,
        signal: init?.signal,
      };
      calls.push(call);
      return handler(call);
    });
  }

  it("renders local/remote profiles with verification, backed capabilities, limits, key ref, and effective inherited model", async () => {
    const remote = makeProfile();
    const local = makeLocalProfile();
    const effective: EffectiveHarnessModelResponse = {
      scope: { kind: "global" },
      effective: {
        source_scope: { kind: "global" },
        profile_id: remote.profile_id,
        profile_name: remote.name,
        protocol: remote.protocol,
        normalized_route: remote.normalized_route,
        model_id: "gpt-4.1-mini",
        revision: remote.revision,
        verification: remote.verification,
        tools_permitted: true,
        capabilities: remote.capabilities,
      },
    };
    installFetch((c) => {
      if (c.method === "GET" && c.url.endsWith("/api/harness/profiles")) return json({ profiles: [remote, local] });
      if (c.method === "GET" && c.url.includes("/api/harness/effective-model")) return json(effective);
      return json({ code: "not_found", message: "Not found" }, 404);
    });

    render(<HarnessConnectionsSection />);

    const remoteCard = await screen.findByRole("listitem", { name: "Harness profile OpenAI Prod" });
    expect(within(remoteCard).getByText("OpenAI Responses")).toBeInTheDocument();
    expect(within(remoteCard).getByText("Remote")).toBeInTheDocument();
    expect(within(remoteCard).getByText("Rev 2")).toBeInTheDocument();
    expect(within(remoteCard).getByText("Tools verified")).toBeInTheDocument();
    expect(within(remoteCard).getByText("Verified — coding tools permitted")).toBeInTheDocument();
    expect(within(remoteCard).getByText("openai-api-key")).toBeInTheDocument();
    expect(within(remoteCard).getByText("128,000 tokens")).toBeInTheDocument();

    const localCard = screen.getByRole("listitem", { name: "Harness profile Local Ollama" });
    expect(within(localCard).getByText("Local loopback")).toBeInTheDocument();
    expect(within(localCard).getByText("Text verified")).toBeInTheDocument();
    expect(within(localCard).getByText("Unknown")).toBeInTheDocument();
    expect(within(localCard).getByText(/Text-only endpoint: coding tools cannot run/i)).toBeInTheDocument();

    const summary = await screen.findByLabelText("Resolved effective model");
    expect(within(summary).getByText("Global default")).toBeInTheDocument();
    expect(within(summary).getByText("Tools permitted")).toBeInTheDocument();
    expect(screen.getByLabelText("Model override (optional)")).toHaveValue("gpt-4.1-mini");
  });

  it("supports add, edit preserving extra_headers, focus return, revoke, and delete", async () => {
    const user = userEvent.setup();
    let stored: ManagedProviderProfile[] = [makeProfile()];

    installFetch((c) => {
      if (c.method === "GET" && c.url.endsWith("/api/harness/profiles")) return json({ profiles: stored });
      if (c.method === "GET" && c.url.includes("/api/harness/effective-model")) return json({ scope: { kind: "global" }, effective: null });
      if (c.method === "POST" && c.url.endsWith("/api/harness/profiles")) {
        const spec = c.body as UpsertProfileSpec;
        const existing = stored.find((p) => p.profile_id === spec.profile_id);
        const saved = makeProfile({
          ...spec,
          normalized_route: `${spec.endpoint_url}/chat/completions`,
          extra_headers: spec.extra_headers ?? {},
          verification: "configured",
          tools_permitted: false,
          endpoint_capabilities: { streaming: "unverified", tools: "unverified", model_listing: "unverified" },
          revision: existing ? existing.revision + 1 : 1,
        });
        stored = existing ? stored.map((p) => (p.profile_id === saved.profile_id ? saved : p)) : [...stored, saved];
        return json(saved);
      }
      if (c.method === "POST" && c.url.endsWith("/revoke")) {
        const target = stored.find((p) => c.url.includes(p.profile_id));
        if (!target) return json({ code: "not_found", message: "Not found" }, 404);
        const revoked: ManagedProviderProfile = { ...target, credential_revoked: true, verification: "restricted", tools_permitted: false };
        stored = stored.map((p) => (p.profile_id === revoked.profile_id ? revoked : p));
        return json(revoked);
      }
      if (c.method === "DELETE" && c.url.includes("/api/harness/profiles/")) {
        stored = stored.filter((p) => !c.url.endsWith(`/${p.profile_id}`));
        return json(null, 204);
      }
      return json({ code: "not_found", message: "Not found" }, 404);
    });

    render(<HarnessConnectionsSection />);
    const existingCard = await screen.findByRole("listitem", { name: "Harness profile OpenAI Prod" });

    // Edit preserves extra_headers, focuses name input, and returns focus on Save
    const editBtn = within(existingCard).getByRole("button", { name: "Edit" });
    // WebKit pointer clicks can activate the trigger without focusing it.
    fireEvent.click(editBtn);
    expect(screen.getByLabelText("Profile name")).toHaveFocus();
    expect(screen.getByText(/Existing sessions stay pinned/i)).toBeInTheDocument();
    const endpointInput = screen.getByLabelText("Endpoint URL");
    await user.clear(endpointInput);
    await user.type(endpointInput, "https://proxy.openai.example/v1");
    expect(screen.getByText(/bumps its revision and resets verification/i)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Save changes" }));

    const postEdit = calls.find((c) => c.method === "POST" && c.url.endsWith("/api/harness/profiles"));
    expect((postEdit?.body as UpsertProfileSpec).extra_headers).toEqual({ "x-org": "acme" });
    await waitFor(() => expect(editBtn).toHaveFocus());

    // Add via preset + manual model ID + focus return on Cancel
    const addBtn = screen.getByRole("button", { name: "Add connection" });
    fireEvent.click(addBtn);
    expect(screen.getByLabelText("Profile name")).toHaveFocus();
    await user.click(screen.getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(addBtn).toHaveFocus());

    await user.click(addBtn);
    await user.click(screen.getByRole("button", { name: "DeepSeek Chat" }));
    const modelInput = screen.getByLabelText("Model ID");
    await user.clear(modelInput);
    await user.type(modelInput, "deepseek-reasoner-manual");
    await user.click(screen.getByRole("button", { name: "Save connection" }));

    await waitFor(() => expect(addBtn).toHaveFocus());
    const deepseekCard = await screen.findByRole("listitem", { name: "Harness profile DeepSeek Chat" });
    expect(within(deepseekCard).getByText("deepseek-reasoner-manual")).toBeInTheDocument();

    // Revoke & Delete
    await user.click(within(deepseekCard).getByRole("button", { name: "Revoke credential" }));
    expect(await within(deepseekCard).findByText("Restricted")).toBeInTheDocument();
    await user.click(within(deepseekCard).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(screen.queryByRole("listitem", { name: "Harness profile DeepSeek Chat" })).not.toBeInTheDocument());
  });

  it("tests connection with non-generating default, metered probe opt-in, and AbortController stop", async () => {
    const user = userEvent.setup();
    const profile = makeProfile({
      verification: "configured",
      tools_permitted: false,
      endpoint_capabilities: { streaming: "unverified", tools: "unverified", model_listing: "unverified" },
    });
    let probeCount = 0;

    installFetch((c) => {
      if (c.method === "GET" && c.url.endsWith("/api/harness/profiles")) return json({ profiles: [profile] });
      if (c.method === "GET" && c.url.includes("/api/harness/effective-model")) return json({ scope: { kind: "global" }, effective: null });
      if (c.method === "POST" && c.url.endsWith("/test")) {
        probeCount += 1;
        if (probeCount === 1) {
          const result: ProfileConnectionTestResult = {
            profile: { ...profile, verification: "reachable" },
            status: "reachable",
            error: null,
            final_request_url: profile.normalized_route,
            models_probe_url: "https://api.openai.com/v1/models",
            metered_tokens_sent: false,
            discovered_models: [],
            manual_model_fallback: true,
            verification: "reachable",
            capabilities: profile.capabilities,
          };
          return json(result);
        }
        return new Promise<Response>((_resolve, reject) => {
          c.signal?.addEventListener("abort", () => reject(new DOMException("Aborted", "AbortError")));
        });
      }
      return json({ code: "not_found", message: "Not found" }, 404);
    });

    render(<HarnessConnectionsSection />);
    const card = await screen.findByRole("listitem", { name: "Harness profile OpenAI Prod" });

    await user.click(within(card).getByRole("button", { name: "Test connection" }));
    expect(await within(card).findByText(/non-generating probe \(no tokens sent\)/i)).toBeInTheDocument();
    expect(calls.find((c) => c.url.endsWith("/test"))?.body).toEqual({ allow_metered_text_probe: false });

    await user.click(within(card).getByLabelText("Allow metered text probe"));
    await user.click(within(card).getByRole("button", { name: "Test connection" }));
    await user.click(await within(card).findByRole("button", { name: "Stop probe" }));

    expect(await within(card).findByRole("alert")).toHaveTextContent("Connection probe stopped.");
    const testCalls = calls.filter((c) => c.url.endsWith("/test"));
    expect(testCalls[1]?.body).toEqual({ allow_metered_text_probe: true });
    expect(testCalls[1]?.signal?.aborted).toBe(true);
  });

  it("generates a distinct profile_id on colliding name and surfaces missing key, 409, 400, 403, and offline errors", async () => {
    const user = userEvent.setup();
    let mode: "duplicate" | "endpoint" | "denied" | "offline" = "duplicate";

    installFetch((c) => {
      if (c.method === "GET" && c.url.endsWith("/api/harness/profiles")) return json({ profiles: [makeProfile()] });
      if (c.method === "GET" && c.url.includes("/api/harness/effective-model")) return json({ scope: { kind: "global" }, effective: null });
      if (c.method === "POST" && c.url.endsWith("/api/harness/profiles")) {
        if (mode === "duplicate") return json({ code: "duplicate_name", message: "harness profile name 'OpenAI Prod' is already used" }, 409);
        if (mode === "endpoint") return json({ code: "invalid_endpoint", message: "provider URL must use https for remote hosts" }, 400);
        if (mode === "denied") return json({ code: "person_required", message: "Desktop approval required." }, 403);
        return Promise.reject(new TypeError("Failed to fetch"));
      }
      return json({ code: "not_found", message: "Not found" }, 404);
    });

    render(<HarnessConnectionsSection />);
    await screen.findByRole("listitem", { name: "Harness profile OpenAI Prod" });
    await user.click(screen.getByRole("button", { name: "Add connection" }));

    await user.type(screen.getByLabelText("Profile name"), "OpenAI Prod");
    await user.type(screen.getByLabelText("Model ID"), "gpt-4.1");
    await user.type(screen.getByLabelText("Endpoint URL"), "https://api.openai.com/v1");
    await user.click(screen.getByRole("button", { name: "Save connection" }));
    expect(screen.getByRole("alert")).toHaveTextContent(/credential reference/i);

    await user.type(screen.getByLabelText("Credential reference"), "openai-key");
    await user.click(screen.getByRole("button", { name: "Save connection" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/already used/i);
    const firstPost = calls.find((c) => c.method === "POST" && c.url.endsWith("/api/harness/profiles"));
    expect((firstPost?.body as UpsertProfileSpec).profile_id).toBe("openai-prod-2");

    mode = "endpoint";
    await user.click(screen.getByRole("button", { name: "Save connection" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/must use https/i);

    mode = "denied";
    await user.click(screen.getByRole("button", { name: "Save connection" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/Access denied/i);

    mode = "offline";
    await user.click(screen.getByRole("button", { name: "Save connection" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/offline or the Orbyn service is unreachable/i);
  });

  it("saves effective inherited model selection with keyboard controls", async () => {
    const user = userEvent.setup();
    const profile = makeProfile();
    installFetch((c) => {
      if (c.method === "GET" && c.url.endsWith("/api/harness/profiles")) return json({ profiles: [profile] });
      if (c.method === "GET" && c.url.includes("/api/harness/effective-model")) return json({ scope: { kind: "global" }, effective: null });
      if (c.method === "PUT" && c.url.endsWith("/api/harness/effective-model")) {
        return json({
          scope: { kind: "global" },
          effective: {
            source_scope: { kind: "global" },
            profile_id: profile.profile_id,
            profile_name: profile.name,
            protocol: profile.protocol,
            normalized_route: profile.normalized_route,
            model_id: "gpt-4.1-mini",
            revision: profile.revision,
            verification: profile.verification,
            tools_permitted: true,
            capabilities: profile.capabilities,
          },
        });
      }
      return json({ code: "not_found", message: "Not found" }, 404);
    });

    render(<HarnessConnectionsSection />);
    await screen.findByRole("listitem", { name: "Harness profile OpenAI Prod" });

    const selectTrigger = screen.getByRole("button", { name: "Assigned harness profile" });
    selectTrigger.focus();
    await user.keyboard("{ArrowDown}{ArrowDown}{Enter}");
    await user.type(screen.getByLabelText("Model override (optional)"), "gpt-4.1-mini");
    await user.click(screen.getByRole("button", { name: "Save effective model" }));

    expect(await screen.findByText("Effective model selection saved.")).toBeInTheDocument();
    expect(calls.find((c) => c.method === "PUT")?.body).toEqual({
      profile_id: "openai-prod",
      model_override: "gpt-4.1-mini",
    });
  });
});
