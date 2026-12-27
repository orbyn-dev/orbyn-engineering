import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { EffectiveModelSelection, ManagedProviderProfile, VerificationState } from "../../../api/endpoints/harness";
import type { EngineStatus, Thread } from "../../../api/types";
import { useComposerChips } from "../../../product/state/composerChipStore";
import { useModelStore } from "../../../product/state/modelStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { engines as mockEngines } from "../../../../mock/fixtures";
import { Composer } from "../composer/Composer";
import { ModelPopover } from "../composer/models/ModelPicker";
import { installComposerTransport, jsonResponse } from "../composer/support/composerTransport";
import { HarnessStatusStrip } from "./HarnessStatusStrip";
import { isLoopbackRoute, isRebindError, ORBYN_HARNESS_ENGINE_ID, resolveHarnessStatus } from "./harnessStatus";

const mockEnginesWithoutHarness = mockEngines.filter((engine) => engine.id !== ORBYN_HARNESS_ENGINE_ID);

const codingHarnessEngine: EngineStatus = {
  ...mockEngines[0]!,
  id: ORBYN_HARNESS_ENGINE_ID,
  name: "Orbyn Harness",
  tier: "native",
  installed: true,
  auth: "logged_in",
  problem: null,
  version: "native",
  capabilities: {
    ...mockEngines[0]!.capabilities,
    streaming: true,
    steer: false,
    approvals: true,
    managed: true,
    goal_control: false,
    decline_feedback: false,
  },
};

const harnessEngine: EngineStatus = {
  ...codingHarnessEngine,
  name: "Orbyn Harness (Read-only Beta)",
  version: "read-only",
  capabilities: {
    ...codingHarnessEngine.capabilities,
    approvals: false,
    managed: false,
    permission_modes: [],
  },
};

function makeProfile(over: Partial<ManagedProviderProfile> = {}): ManagedProviderProfile {
  return {
    profile_id: "local-ollama",
    name: "Local Ollama",
    protocol: "open_ai_chat_completions",
    url_mode: "base_url",
    endpoint_url: "http://127.0.0.1:11434/v1",
    normalized_route: "http://127.0.0.1:11434/v1/chat/completions",
    is_local_loopback: true,
    explicit_local_trust: true,
    auth_mode: "none_local_trusted",
    credential_ref: null,
    credential_revoked: false,
    model_id: "qwen2.5-coder:7b",
    allowed_models: ["qwen2.5-coder:7b"],
    extra_headers: {},
    verification: "tools_verified",
    capabilities: {
      declared_tools: true,
      observed_tools: true,
      declared_streaming: true,
      observed_streaming: true,
      max_context_tokens: 32768,
      version: 1,
    },
    endpoint_capabilities: {
      streaming: "verified",
      tools: "verified",
      model_listing: "verified",
    },
    tools_permitted: true,
    revision: 1,
    ...over,
  };
}

function makeEffective(over: Partial<EffectiveModelSelection> = {}): EffectiveModelSelection {
  return {
    source_scope: { kind: "project", project_id: "p1" },
    profile_id: "local-ollama",
    profile_name: "Local Ollama",
    protocol: "open_ai_chat_completions",
    normalized_route: "http://127.0.0.1:11434/v1/chat/completions",
    model_id: "qwen2.5-coder:7b",
    revision: 1,
    verification: "tools_verified",
    tools_permitted: true,
    capabilities: {
      declared_tools: true,
      observed_tools: true,
      declared_streaming: true,
      observed_streaming: true,
      max_context_tokens: 32768,
      version: 1,
    },
    ...over,
  };
}

const baseThread: Thread = {
  id: "t-harness",
  project_id: "p1",
  title: "Harness thread",
  engine: ORBYN_HARNESS_ENGINE_ID,
  model: "qwen2.5-coder:7b",
  cwd: "/repo",
  worktree: null,
  skill_profile: null,
  scratch: false,
  active_run: null,
  last_run_state: null,
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
};

describe("HarnessStatusStrip & resolveHarnessStatus", () => {
  it("keeps exact model proof separate even with a verified project default", () => {
    const id = "vendor/b:8b";
    const profile = makeProfile({ allowed_models: [id] });
    const status = (model: string) => resolveHarnessStatus({
      thread: { ...baseThread, model }, engine: codingHarnessEngine, enginesLoaded: true,
      effective: makeEffective(), profiles: [profile],
    });
    expect(status("local-ollama:" + id).toolsPermitted).toBe(false);
    expect(status(profile.model_id).toolsPermitted).toBe(true);
    profile.verification = "configured";
    profile.tools_permitted = false;
    profile.model_evidence = {
      [id]: { verification: "tools_verified", capabilities: profile.capabilities, revision: 1, tested_at_ms: 100 },
    };
    expect(status("local-ollama:" + id).toolsPermitted).toBe(true);
    expect(status(profile.model_id).toolsPermitted).toBe(false);
    profile.revision++;
    expect(status(id).toolsPermitted).toBe(false);
  });

  it.each<[VerificationState, string, boolean, string, string]>([
    ["configured", "Needs verification", false, "tools unverified", "Verify coding tools"],
    ["reachable", "Needs verification", false, "tools unverified", "Verify coding tools"],
    ["text_verified", "Text-only", false, "Text-only endpoint", "Verify coding tools"],
    ["tools_verified", "Verified", true, "File edits, verification checks, and tool calls are enabled", "Settings › Providers & Models"],
    ["restricted", "Restricted", false, "endpoint is restricted", "Verify in Orbyn Harness"],
  ])("renders %s verification badge, honest capability explanation, and #/settings/harness link", (verification, label, toolsPermitted, expectedSnippet, actionLabel) => {
    const profile = makeProfile({ verification, tools_permitted: toolsPermitted, is_local_loopback: verification !== "restricted" });
    const effective = makeEffective({
      verification,
      tools_permitted: toolsPermitted,
      normalized_route: verification === "restricted" ? "https://api.example.com/v1/chat/completions" : "http://127.0.0.1:11434/v1/chat/completions",
    });
    const status = resolveHarnessStatus({
      thread: baseThread,
      engine: codingHarnessEngine,
      enginesLoaded: true,
      effective,
      profiles: [profile],
    });
    render(<HarnessStatusStrip status={status} />);

    const strip = screen.getByRole("region", { name: "Orbyn Harness status" });
    expect(within(strip).getByText("Local Ollama")).toBeInTheDocument();
    expect(within(strip).getByText("qwen2.5-coder:7b")).toBeInTheDocument();
    expect(within(strip).getByText(label)).toBeInTheDocument();
    expect(within(strip).getByText(verification === "restricted" ? "Remote route" : "Local loopback")).toBeInTheDocument();
    expect(strip.textContent).toContain(expectedSnippet);
    const link = within(strip).getByRole("link", { name: actionLabel });
    expect(link).toHaveAttribute("href", "#/settings/harness");
  });

  it("distinguishes read-only daemon mode, unconfigured, revoked, and 409 rebind-needed states cleanly", () => {
    const readOnlyStatus = resolveHarnessStatus({
      thread: baseThread,
      engine: harnessEngine,
      enginesLoaded: true,
      effective: makeEffective(),
      profiles: [makeProfile()],
    });
    expect(readOnlyStatus.badge.label).toBe("Read-only");
    expect(readOnlyStatus.limitationNotice).toContain("Read-only mode: file edits, patches, and shell commands are blocked");

    const unconfiguredStatus = resolveHarnessStatus({
      thread: { engine: ORBYN_HARNESS_ENGINE_ID, model: null },
      engine: { ...codingHarnessEngine, auth: "logged_out" },
      enginesLoaded: true,
      effective: null,
      profiles: [],
    });
    expect(unconfiguredStatus.unconfigured).toBe(true);
    expect(unconfiguredStatus.badge.label).toBe("Not configured");
    expect(unconfiguredStatus.actionLabel).toBe("Set up API key");

    const revokedStatus = resolveHarnessStatus({
      thread: baseThread,
      engine: codingHarnessEngine,
      enginesLoaded: true,
      effective: makeEffective(),
      profiles: [makeProfile({ auth_mode: "bearer_key", credential_revoked: true, has_credential: false })],
    });
    expect(revokedStatus.badge.label).toBe("Revoked");
    expect(revokedStatus.actionLabel).toBe("Update API key");

    const rebindStatus = resolveHarnessStatus({
      thread: baseThread,
      engine: codingHarnessEngine,
      enginesLoaded: true,
      effective: makeEffective(),
      profiles: [makeProfile()],
      runError: "HTTP 409 rebind_required: endpoint changed",
    });
    expect(rebindStatus.rebindNeeded).toBe(true);
    expect(rebindStatus.badge.label).toBe("Rebind needed");
    expect(rebindStatus.actionLabel).toBe("Rebind in Orbyn Harness");
  });

  it("shows disabled explanation without converting the thread when orbyn-harness is turned off", () => {
    const status = resolveHarnessStatus({
      thread: baseThread,
      engine: null,
      enginesLoaded: true,
      effective: makeEffective(),
      profiles: [makeProfile()],
    });
    render(<HarnessStatusStrip status={status} />);

    const strip = screen.getByRole("region", { name: "Orbyn Harness status" });
    expect(within(strip).getByText("Disabled")).toBeInTheDocument();
    expect(within(strip).getByRole("alert")).toHaveTextContent(
      /Orbyn Harness is disabled\. History stays readable without converting this thread; re-enable it or switch engines to send new turns\./i,
    );
  });

  it("treats full 127.0.0.0/8 loopback range as local in isLoopbackRoute", () => {
    expect(isLoopbackRoute("http://127.0.0.1:11434/v1")).toBe(true);
    expect(isLoopbackRoute("http://127.0.0.2:8080/v1/chat/completions")).toBe(true);
    expect(isLoopbackRoute("http://localhost:8080/v1")).toBe(true);
    expect(isLoopbackRoute("http://[::1]:8080/v1")).toBe(true);
    expect(isLoopbackRoute("https://api.example.com/v1")).toBe(false);
  });

  it("does not misreport profile fetch failures as Not configured and narrows rebind error matching", () => {
    const unavailable = resolveHarnessStatus({
      thread: { engine: ORBYN_HARNESS_ENGINE_ID, model: null },
      engine: codingHarnessEngine,
      enginesLoaded: true,
      effective: null,
      profiles: [],
      profilesLoaded: false,
      profilesFailed: true,
    });
    expect(unavailable.statusUnavailable).toBe(true);
    expect(unavailable.unconfigured).toBe(false);
    expect(unavailable.badge.label).toBe("Status unavailable");
    expect(unavailable.actionLabel).not.toBe("Set up API key");

    expect(isRebindError("timeout after 409 ms")).toBe(false);
    expect(isRebindError("HTTP 409 conflict")).toBe(true);
    expect(isRebindError("status 409")).toBe(true);
    expect(isRebindError("rebind_required")).toBe(true);

    const benignTimeout = resolveHarnessStatus({
      thread: baseThread,
      engine: codingHarnessEngine,
      enginesLoaded: true,
      effective: makeEffective(),
      profiles: [makeProfile()],
      runError: "timeout after 409 ms",
    });
    expect(benignTimeout.rebindNeeded).toBe(false);
    expect(benignTimeout.badge.label).toBe("Verified");
  });

  it("surfaces Profile missing instead of misattributing a deleted pinned profile to another profile", () => {
    const missing = resolveHarnessStatus({
      thread: { engine: ORBYN_HARNESS_ENGINE_ID, model: "deleted-profile:gpt-4.1" },
      engine: codingHarnessEngine,
      enginesLoaded: true,
      effective: makeEffective(),
      profiles: [makeProfile()],
      profilesLoaded: true,
    });
    expect(missing.missingProfile).toBe(true);
    expect(missing.badge.label).toBe("Profile missing");
    expect(missing.profileName).toBe("deleted-profile");
    expect(missing.modelId).toBe("gpt-4.1");
    expect(missing.toolsPermitted).toBe(false);

    render(<HarnessStatusStrip status={missing} />);
    const strip = screen.getByRole("region", { name: "Orbyn Harness status" });
    expect(within(strip).getByText("Profile missing")).toBeInTheDocument();
    expect(within(strip).queryByText("Local Ollama")).not.toBeInTheDocument();
    expect(within(strip).getByRole("link", { name: "Open Orbyn Harness" })).toHaveAttribute("href", "#/settings/harness");
  });
});

describe("ModelPopover & Composer integration for orbyn-harness", () => {
  beforeEach(() => {
    useComposerChips.setState({ chips: {}, reviewDrafts: {} });
    useModelStore.setState(useModelStore.getInitialState(), true);
    useUi.setState({ drafts: {} });
    useWorkspace.setState({
      engines: { data: [...mockEnginesWithoutHarness, harnessEngine], error: null, loading: false },
      approvals: { data: [], error: null, loading: false },
    });
  });

  it("allows selecting orbyn-harness in the model picker without breaking other engines", async () => {
    const onPick = vi.fn();
    useModelStore.setState({
      byEngine: {
        claude: { engine: "claude", source: "live", favorites: [], checked_at: "2026-01-01T00:00:00Z", models: [{ id: "claude-sonnet-4-5", label: "Claude Sonnet 4.5", description: null, is_default: true, custom: false, options: [] }], options: [], error: null },
        codex: { engine: "codex", source: "live", favorites: [], checked_at: "2026-01-01T00:00:00Z", models: [{ id: "gpt-5-codex", label: "GPT-5 Codex", description: null, is_default: true, custom: false, options: [] }], options: [], error: null },
        [ORBYN_HARNESS_ENGINE_ID]: { engine: ORBYN_HARNESS_ENGINE_ID, source: "live", favorites: [], checked_at: "2026-01-01T00:00:00Z", models: [{ id: "qwen2.5-coder:7b", label: "qwen2.5-coder:7b", description: null, is_default: true, custom: false, options: [] }], options: [], error: null },
      },
      load: vi.fn().mockResolvedValue(undefined),
    });

    const anchor = new DOMRect(20, 20, 120, 32);
    render(
      <ModelPopover
        engines={[mockEngines[0]!, mockEngines[1]!, harnessEngine]}
        selected={{ engine: "claude", model: "claude-sonnet-4-5" }}
        anchor={anchor}
        trigger={() => null}
        onPick={onPick}
        onClose={() => {}}
      />,
    );

    expect(screen.getByRole("option", { name: /Claude Sonnet 4\.5/i })).toBeInTheDocument();
    expect(screen.getByRole("option", { name: /GPT-5 Codex/i })).toBeInTheDocument();
    const harnessOption = screen.getByRole("option", { name: /qwen2\.5-coder:7b/i });
    await userEvent.click(harnessOption);

    expect(onPick).toHaveBeenCalledWith({ engine: ORBYN_HARNESS_ENGINE_ID, model: "qwen2.5-coder:7b" });
  });

  it("groups multi-profile orbyn-harness models under Orbyn Harness with per-profile logos and shows Set up API key when empty", async () => {
    const onPick = vi.fn();
    useModelStore.setState({
      byEngine: {
        claude: { engine: "claude", source: "engine", favorites: [], checked_at: "2026-01-01T00:00:00Z", models: [{ id: "claude-sonnet-4-5", label: "Claude Sonnet 4.5", description: null, is_default: true, custom: false, options: [] }], options: [], error: null },
        [ORBYN_HARNESS_ENGINE_ID]: {
          engine: ORBYN_HARNESS_ENGINE_ID,
          source: "engine",
          favorites: [],
          checked_at: "2026-01-01T00:00:00Z",
          models: [
            { id: "anthropic:claude-sonnet-4-6", label: "Anthropic · claude-sonnet-4-6", description: "Anthropic", is_default: true, custom: false, options: [], supports_tools: true },
            { id: "deepseek:deepseek-reasoner", label: "DeepSeek · deepseek-reasoner", description: "DeepSeek", is_default: false, custom: false, options: [], supports_tools: false },
          ],
          options: [],
          error: null,
        },
      },
      load: vi.fn().mockResolvedValue(undefined),
    });

    const anchor = new DOMRect(20, 20, 120, 32);
    const { rerender } = render(
      <ModelPopover
        engines={[mockEngines[0]!, codingHarnessEngine]}
        selected={{ engine: "claude", model: "claude-sonnet-4-5" }}
        anchor={anchor}
        trigger={() => null}
        onPick={onPick}
        onClose={() => {}}
      />,
    );

    const group = screen.getByRole("group", { name: "Orbyn Harness" });
    const anthropicOpt = within(group).getByRole("option", { name: /claude-sonnet-4-6/i });
    expect(anthropicOpt.querySelector('svg.provider-logo[data-provider="claude"]')).not.toBeNull();
    expect(within(anthropicOpt).getByText("Anthropic")).toBeVisible();
    expect(within(anthropicOpt).getByText("Coding tools verified")).toBeVisible();

    const deepseekOpt = within(group).getByRole("option", { name: /deepseek-reasoner/i });
    expect(deepseekOpt.querySelector('svg.provider-logo[data-provider="deepseek"]')).not.toBeNull();
    expect(within(deepseekOpt).getByText("DeepSeek")).toBeVisible();
    expect(within(deepseekOpt).getByText("Coding tools unverified")).toBeVisible();

    await userEvent.click(deepseekOpt);
    expect(onPick).toHaveBeenCalledWith({ engine: ORBYN_HARNESS_ENGINE_ID, model: "deepseek:deepseek-reasoner" });

    // When 0 harness profiles are connected, show a calm Set up API key link to #/settings/harness.
    useModelStore.setState({
      byEngine: {
        claude: { engine: "claude", source: "engine", favorites: [], checked_at: "2026-01-01T00:00:00Z", models: [{ id: "claude-sonnet-4-5", label: "Claude Sonnet 4.5", description: null, is_default: true, custom: false, options: [] }], options: [], error: null },
        [ORBYN_HARNESS_ENGINE_ID]: { engine: ORBYN_HARNESS_ENGINE_ID, source: "none", favorites: [], checked_at: "2026-01-01T00:00:00Z", models: [], options: [], error: null },
      },
      load: vi.fn().mockResolvedValue(undefined),
    });
    rerender(
      <ModelPopover
        engines={[mockEngines[0]!, { ...codingHarnessEngine, auth: "logged_out" }]}
        selected={{ engine: "claude", model: "claude-sonnet-4-5" }}
        anchor={anchor}
        trigger={() => null}
        onPick={onPick}
        onClose={() => {}}
      />,
    );
    const emptyGroup = screen.getByRole("group", { name: "Orbyn Harness" });
    const setupLink = within(emptyGroup).getByRole("link", { name: "Set up API key" });
    expect(setupLink).toHaveAttribute("href", "#/settings/harness");
  });

  it("loads harness status in Composer for orbyn-harness and makes zero harness calls for other engines", async () => {
    const transport = installComposerTransport({ threads: { "t-harness": baseThread, "t-claude": { ...baseThread, id: "t-claude", engine: "claude", model: "opus" } } });
    transport.handle("GET", "/api/harness/effective-model", () =>
      jsonResponse({ scope: { kind: "project", project_id: "p1" }, effective: makeEffective() }),
    );
    transport.handle("GET", "/api/harness/profiles", () =>
      jsonResponse({ profiles: [makeProfile()] }),
    );

    const { rerender } = render(<Composer thread={{ ...baseThread, id: "t-claude", engine: "claude", model: "opus" }} engine={mockEngines[0]!} showContext />);
    expect(screen.queryByRole("region", { name: "Orbyn Harness status" })).not.toBeInTheDocument();
    expect(transport.requestsFor("GET", "/api/harness/effective-model")).toHaveLength(0);

    rerender(<Composer thread={baseThread} engine={codingHarnessEngine} showContext />);
    await waitFor(() => expect(screen.getByText("Local Ollama")).toBeInTheDocument());
    expect(screen.getByText("Verified")).toBeInTheDocument();
    expect(screen.getByText("Local loopback")).toBeInTheDocument();
  });

  it("blocks sending on a disabled orbyn-harness thread while preserving thread.engine", async () => {
    const transport = installComposerTransport({ threads: { "t-harness": baseThread } });
    transport.handle("GET", "/api/harness/effective-model", () =>
      jsonResponse({ scope: { kind: "project", project_id: "p1" }, effective: makeEffective() }),
    );
    transport.handle("GET", "/api/harness/profiles", () =>
      jsonResponse({ profiles: [makeProfile()] }),
    );
    useWorkspace.setState({
      engines: { data: mockEnginesWithoutHarness, error: null, loading: false },
    });
    useUi.setState({ drafts: { "t-harness": "Hello harness" } });

    render(<Composer thread={baseThread} engine={null} showContext />);

    await waitFor(() => expect(screen.getByText("Disabled")).toBeInTheDocument());
    const sendButton = screen.getByRole("button", { name: /^Send/i });
    expect(sendButton).toBeDisabled();
    expect(transport.requestsFor("POST", "/api/threads/t-harness/runs")).toHaveLength(0);
    expect(baseThread.engine).toBe(ORBYN_HARNESS_ENGINE_ID);
  });

  it("shows Status unavailable (not Not configured) when harness profile loading fails", async () => {
    const transport = installComposerTransport({ threads: { "t-harness": { ...baseThread, model: null } } });
    transport.handle("GET", "/api/harness/effective-model", () => new Response("server down", { status: 500 }));
    transport.handle("GET", "/api/harness/profiles", () => new Response("server down", { status: 500 }));

    render(<Composer thread={{ ...baseThread, model: null }} engine={codingHarnessEngine} showContext />);

    await waitFor(() => expect(screen.getByText("Status unavailable")).toBeInTheDocument());
    expect(screen.queryByText("Not configured")).not.toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Set up API key" })).not.toBeInTheDocument();
  });
});
