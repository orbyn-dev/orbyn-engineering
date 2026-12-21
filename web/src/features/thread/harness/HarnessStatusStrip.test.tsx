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
import { isLoopbackRoute, ORBYN_HARNESS_ENGINE_ID, resolveHarnessStatus } from "./harnessStatus";

const harnessEngine: EngineStatus = {
  ...mockEngines[0]!,
  id: ORBYN_HARNESS_ENGINE_ID,
  name: "Orbyn Harness (Read-only Beta)",
  tier: "native",
  installed: true,
  auth: "logged_in",
  problem: null,
  version: null,
  capabilities: {
    ...mockEngines[0]!.capabilities,
    streaming: true,
    steer: false,
    approvals: false,
    goal_control: false,
    decline_feedback: false,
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
  it.each<[VerificationState, string, boolean, string]>([
    ["configured", "Configured", false, "file edits are blocked"],
    ["reachable", "Reachable", false, "file edits are blocked"],
    ["text_verified", "Text verified", false, "Text-only endpoint"],
    ["tools_verified", "Tools verified", true, "file edits, patches, and shell commands are blocked"],
    ["restricted", "Restricted", false, "endpoint is restricted"],
  ])("renders %s verification badge and capability explanation", (verification, label, toolsPermitted, expectedSnippet) => {
    const profile = makeProfile({ verification, tools_permitted: toolsPermitted, is_local_loopback: verification !== "restricted" });
    const effective = makeEffective({
      verification,
      tools_permitted: toolsPermitted,
      normalized_route: verification === "restricted" ? "https://api.example.com/v1/chat/completions" : "http://127.0.0.1:11434/v1/chat/completions",
    });
    const status = resolveHarnessStatus({
      thread: baseThread,
      engine: harnessEngine,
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
    const link = within(strip).getByRole("link", { name: /Settings → Providers/i });
    expect(link).toHaveAttribute("href", "#/settings/providers");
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
});

describe("ModelPopover & Composer integration for orbyn-harness", () => {
  beforeEach(() => {
    useComposerChips.setState({ chips: {}, reviewDrafts: {} });
    useModelStore.setState(useModelStore.getInitialState(), true);
    useUi.setState({ drafts: {} });
    useWorkspace.setState({
      engines: { data: [...mockEngines, harnessEngine], error: null, loading: false },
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

    rerender(<Composer thread={baseThread} engine={harnessEngine} showContext />);
    await waitFor(() => expect(screen.getByText("Local Ollama")).toBeInTheDocument());
    expect(screen.getByText("Tools verified")).toBeInTheDocument();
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
      engines: { data: mockEngines, error: null, loading: false },
    });
    useUi.setState({ drafts: { "t-harness": "Hello harness" } });

    render(<Composer thread={baseThread} engine={null} showContext />);

    await waitFor(() => expect(screen.getByText("Disabled")).toBeInTheDocument());
    const sendButton = screen.getByRole("button", { name: /^Send/i });
    expect(sendButton).toBeDisabled();
    expect(transport.requestsFor("POST", "/api/threads/t-harness/runs")).toHaveLength(0);
    expect(baseThread.engine).toBe(ORBYN_HARNESS_ENGINE_ID);
  });
});
