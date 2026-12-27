import { render, renderHook, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import type { EngineLimits, EngineStatus, LimitsOverview, Project } from "../../../api/types";
import { readCachedLimits, readLimits, resetLimitsStore } from "../../../lib/limitsStore";
import { DRAFT_KEY } from "../../../product/state/draftStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { wire } from "../../../wire.test-support";
import { DraftView } from "../../onboarding/DraftView";
import { useDraftModelDefaults } from "../../onboarding/useDraftModelDefaults";
import { exhaustedUsageWindow, resolveNewThreadModelSelection } from "../limits/usageLimitsModel";
import { engine, limitsOf } from "../support/fakeUsageServer";

vi.mock("../../../product/shell/shortcuts", async (importOriginal) => {
  const actual = await importOriginal<typeof import("../../../product/shell/shortcuts")>();
  return { ...actual, useCommand: () => undefined };
});
vi.mock("../../workspace/app-chrome/GitHubStarPrompt", () => ({ recordUserPrompt: () => undefined }));

let mock: MockApi;
const now = Date.parse("2026-12-15T12:00:00Z");
const futureReset = new Date(now + 38 * 60_000).toISOString();
const pastReset = new Date(now - 60_000).toISOString();

beforeEach(() => {
  resetLimitsStore();
  mock = installMockFetch();
});

afterEach(() => {
  resetLimitsStore();
});

describe("exhaustedUsageWindow", () => {
  it("Codex ignores individual monthly credit cap when primary/secondary plan windows exist", () => {
    const codexStatus = engine("codex", "Codex");
    const withPlan: EngineLimits = {
      engine: "codex",
      checked_at: "",
      limits: {},
      plan: "Plus",
      windows: [
        { id: "primary", label: "5 hours", used_percent: 25, window_minutes: 300, resets_at: futureReset },
        { id: "individual", label: "Monthly credit limit", used_percent: 100, window_minutes: null, resets_at: futureReset },
      ],
    };
    expect(exhaustedUsageWindow(codexStatus, withPlan, now, "gpt-5.2")).toBeUndefined();

    const withoutPlan: EngineLimits = {
      engine: "codex",
      checked_at: "",
      limits: {},
      plan: null,
      windows: [
        { id: "individual", label: "Monthly credit limit", used_percent: 100, window_minutes: null, resets_at: futureReset },
      ],
    };
    expect(exhaustedUsageWindow(codexStatus, withoutPlan, now, "gpt-5.2")?.id).toBe("individual");
    expect(exhaustedUsageWindow(codexStatus, withoutPlan, now)?.id).toBe("individual");
  });

  it("Cursor distinguishes auto/default/grok/composer models from API models and ignores totalPercentUsed alone", () => {
    const cursorStatus = engine("cursor", "Cursor");
    const onlyTotalAndApi: EngineLimits = {
      engine: "cursor",
      checked_at: "",
      limits: {},
      plan: "Pro",
      windows: [
        { id: "totalPercentUsed", label: "Overall", used_percent: 100, window_minutes: 43200, resets_at: futureReset },
        { id: "autoPercentUsed", label: "Auto", used_percent: 30, window_minutes: 43200, resets_at: futureReset },
        { id: "apiPercentUsed", label: "API", used_percent: 100, window_minutes: 43200, resets_at: futureReset },
      ],
    };
    expect(exhaustedUsageWindow(cursorStatus, onlyTotalAndApi, now, "auto")).toBeUndefined();
    expect(exhaustedUsageWindow(cursorStatus, onlyTotalAndApi, now, "composer-1")).toBeUndefined();
    expect(exhaustedUsageWindow(cursorStatus, onlyTotalAndApi, now, "claude-sonnet-4")?.id).toBe("apiPercentUsed");

    const bothAutoAndApi: EngineLimits = {
      ...onlyTotalAndApi,
      windows: [
        { id: "autoPercentUsed", label: "Auto", used_percent: 100, window_minutes: 43200, resets_at: futureReset },
        { id: "apiPercentUsed", label: "API", used_percent: 100, window_minutes: 43200, resets_at: futureReset },
      ],
    };
    expect(exhaustedUsageWindow(cursorStatus, bothAutoAndApi, now, "grok-code-fast")?.id).toBe("autoPercentUsed");

    const onlyTotalExhausted: EngineLimits = {
      ...onlyTotalAndApi,
      windows: [
        { id: "totalPercentUsed", label: "Overall", used_percent: 100, window_minutes: 43200, resets_at: futureReset },
        { id: "apiPercentUsed", label: "API", used_percent: 40, window_minutes: 43200, resets_at: futureReset },
      ],
    };
    expect(exhaustedUsageWindow(cursorStatus, onlyTotalExhausted, now, "claude-sonnet-4")).toBeUndefined();
  });

  it("Antigravity isolates gemini-* vs 3p-* windows by model prefix", () => {
    const agStatus = engine("antigravity", "Antigravity");
    const agLimits: EngineLimits = {
      engine: "antigravity",
      checked_at: "",
      limits: {},
      plan: "AI Pro",
      windows: [
        { id: "gemini-5h", label: "Gemini session", used_percent: 100, window_minutes: 300, resets_at: futureReset },
        { id: "3p-5h", label: "Claude and GPT session", used_percent: 20, window_minutes: 300, resets_at: futureReset },
      ],
    };
    expect(exhaustedUsageWindow(agStatus, agLimits, now, "gemini-2.5-pro")?.id).toBe("gemini-5h");
    expect(exhaustedUsageWindow(agStatus, agLimits, now, "claude-sonnet-4")).toBeUndefined();
    expect(exhaustedUsageWindow(agStatus, agLimits, now, "gpt-5")).toBeUndefined();
  });

  it("OpenCode ignores go_* windows unless model starts with opencode-go/", () => {
    const ocStatus = engine("opencode", "OpenCode");
    const ocLimits: EngineLimits = {
      engine: "opencode",
      checked_at: "",
      limits: {},
      plan: "Go",
      windows: [
        { id: "go_5h", label: "Go 5h", used_percent: 100, window_minutes: 300, resets_at: futureReset },
      ],
    };
    expect(exhaustedUsageWindow(ocStatus, ocLimits, now, "anthropic/claude-sonnet-4")).toBeUndefined();
    expect(exhaustedUsageWindow(ocStatus, ocLimits, now, "opencode-go/glm-5")?.id).toBe("go_5h");
  });

  it("ignores windows with expired resets and respects model_ids/provider_ids", () => {
    const claudeStatus = engine("claude", "Claude");
    const claudeLimits: EngineLimits = {
      engine: "claude",
      checked_at: "",
      limits: {},
      plan: "Max",
      windows: [
        { id: "expired", label: "Expired", used_percent: 100, window_minutes: 300, resets_at: pastReset },
        {
          id: "scoped",
          label: "Scoped",
          used_percent: 100,
          window_minutes: 300,
          resets_at: futureReset,
          model_ids: ["claude-opus-4"],
          provider_ids: ["anthropic"],
        },
      ],
    };
    expect(exhaustedUsageWindow(claudeStatus, claudeLimits, now, "claude-sonnet-4")).toBeUndefined();
    expect(exhaustedUsageWindow(claudeStatus, claudeLimits, now, "anthropic/claude-opus-4")).toBeUndefined();

    const matched = exhaustedUsageWindow(
      engine("muse", "Muse"),
      {
        engine: "muse",
        checked_at: "",
        limits: {},
        plan: null,
        windows: [
          {
            id: "muse_quota",
            label: "Monthly",
            used_percent: 100,
            window_minutes: 43200,
            resets_at: futureReset,
            model_ids: ["openai/gpt-5"],
            provider_ids: ["openai"],
          },
        ],
      },
      now,
      "openai/gpt-5",
    );
    expect(matched?.id).toBe("muse_quota");
  });
});

describe("resolveNewThreadModelSelection and DraftView fallback banner", () => {
  it("keeps a provider-default Codex draft on a healthy plan until the plan itself runs out", () => {
    const defaultSelection = { engine: "codex", model: null, effort: null };
    const fallbackSelection = { engine: "other", model: null, effort: null };
    const select = (used: number) => resolveNewThreadModelSelection({
      explicit: false, defaultSelection, fallbackSelection, now,
      engines: [engine("codex", "Codex"), engine("other", "Other")],
      limitsOverview: limitsOf([{
        engine: "codex", checked_at: "", limits: {}, plan: "Plus",
        windows: [
          { id: "individual", label: "Monthly credit limit", used_percent: 100, window_minutes: null, resets_at: null },
          { id: "primary", label: "5 hours", used_percent: used, window_minutes: 300, resets_at: futureReset },
        ],
      }]),
    });
    expect(select(25)).toEqual({ selection: defaultSelection, fallback: null });
    expect(select(100)).toMatchObject({ selection: fallbackSelection, fallback: { resetsAt: futureReset } });
  });

  it("falls back only when not explicit and the fallback engine is installed, enabled, signed in, and healthy", () => {
    const engines = [engine("codex", "Codex"), engine("claude", "Claude")];
    const overview: LimitsOverview = limitsOf([
      {
        engine: "codex",
        checked_at: "",
        limits: {},
        plan: "Plus",
        windows: [{ id: "primary", label: "5 hours", used_percent: 100, window_minutes: 300, resets_at: futureReset }],
      },
      {
        engine: "claude",
        checked_at: "",
        limits: {},
        plan: "Max",
        windows: [{ id: "five_hour", label: "5 hours", used_percent: 25, window_minutes: 300, resets_at: futureReset }],
      },
    ]);

    const switched = resolveNewThreadModelSelection({
      explicit: false,
      defaultSelection: { engine: "codex", model: "gpt-5", effort: "high" },
      fallbackSelection: { engine: "claude", model: "claude-sonnet-4", effort: null },
      engines,
      limitsOverview: overview,
      now,
      disabledEngines: [],
    });
    expect(switched.selection).toEqual({ engine: "claude", model: "claude-sonnet-4", effort: null });
    expect(switched.fallback).toEqual({
      defaultSelection: { engine: "codex", model: "gpt-5", effort: "high" },
      fromEngineName: "Codex",
      resetsAt: futureReset,
    });

    const explicitKeep = resolveNewThreadModelSelection({
      explicit: true,
      defaultSelection: { engine: "codex", model: "gpt-5", effort: "high" },
      fallbackSelection: { engine: "claude", model: "claude-sonnet-4", effort: null },
      engines,
      limitsOverview: overview,
      now,
    });
    expect(explicitKeep.fallback).toBeNull();
    expect(explicitKeep.selection?.engine).toBe("codex");

    const disabledBlock = resolveNewThreadModelSelection({
      explicit: false,
      defaultSelection: { engine: "codex", model: "gpt-5", effort: "high" },
      fallbackSelection: { engine: "claude", model: "claude-sonnet-4", effort: null },
      engines,
      limitsOverview: overview,
      now,
      disabledEngines: ["claude"],
    });
    expect(disabledBlock.fallback).toBeNull();
    expect(disabledBlock.selection?.engine).toBe("codex");
  });

  it("renders the calm fallback banner in DraftView passively from cached limits, supports switch-back and dismiss", async () => {
    const user = userEvent.setup();
    const soon = new Date(Date.now() + 38 * 60_000).toISOString();
    const overview: LimitsOverview = limitsOf([
      {
        engine: "codex",
        checked_at: new Date().toISOString(),
        limits: {},
        plan: "Plus",
        windows: [{ id: "primary", label: "5 hours", used_percent: 100, window_minutes: 300, resets_at: soon }],
      },
      {
        engine: "claude",
        checked_at: new Date().toISOString(),
        limits: {},
        plan: "Max",
        windows: [{ id: "five_hour", label: "5 hours", used_percent: 15, window_minutes: 300, resets_at: soon }],
      },
    ]);
    // Seed the passive limits store without triggering any fetch during DraftView mount.
    await readLimits("overview", async () => overview);
    expect(readCachedLimits("overview")).toEqual(overview);

    const model = (id: string, label: string) => ({ id, label, description: null, is_default: false, custom: false, options: [] });
    mock.setEngineModels("codex", {
      favorites: [],
      engine: "codex", source: "engine", checked_at: "fixture", error: null, fallback: false, options: [], agents: [], output_styles: [],
      models: [model("gpt-5", "GPT-5")],
    });
    mock.setEngineModels("claude", {
      favorites: [],
      engine: "claude", source: "engine", checked_at: "fixture", error: null, fallback: false, options: [], agents: [], output_styles: [],
      models: [model("claude-sonnet-4", "Claude Sonnet 4")],
    });
    mock.handle("PUT", "/api/projects/p-app/preferences", {
      values: { default_engine: "codex", default_model: "gpt-5", disabled_engines: [] },
    });

    useWorkspace.setState({
      projects: { data: [{ id: "p-app", name: "Fixture", trusted: true, is_git: true, path: "/fixture/a" } as Project], loading: false, error: null },
      engines: {
        data: [
          { id: "codex", name: "Codex", auth: "logged_in", installed: true, capabilities: { managed: true } } as EngineStatus,
          { id: "claude", name: "Claude", auth: "logged_in", installed: true, capabilities: { managed: true } } as EngineStatus,
        ],
        loading: false,
        error: null,
      },
      threads: {},
      managed: { data: null, loading: false, error: null },
    });
    useUi.setState({ drafts: { [DRAFT_KEY]: "" }, lastModel: null });

    render(<DraftView projectId="p-app" />);

    const banner = await screen.findByText(/Using Claude · Codex is out of usage/);
    expect(banner).toBeVisible();
    expect(banner.textContent).toMatch(/resets in/i);
    const bannerWrap = banner.closest('[role="status"]');
    expect(bannerWrap).toHaveClass("welcome-banner", "draft-fallback-banner");
    expect(bannerWrap).not.toHaveClass("composer-error");

    // Passive cache read only: DraftView must not fire GET /api/limits.
    expect(wire().filter((call) => call.path.startsWith("/api/limits"))).toHaveLength(0);

    // Dismiss hides banner while keeping fallback engine
    await user.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByText(/Using Claude · Codex is out of usage/)).toBeNull();

    // Re-mount cleanly to test "Use Codex" switch-back button
    const second = render(<DraftView projectId="p-app" />);
    const useCodexBtn = await second.findByRole("button", { name: "Use Codex" });
    await user.click(useCodexBtn);
    await waitFor(() => expect(second.queryByRole("button", { name: "Use Codex" })).toBeNull());
  });

  it("falls back to a healthy autoFallbackCandidate when configured fallback_engine is exhausted or disabled", async () => {
    const soon = new Date(Date.now() + 38 * 60_000).toISOString();
    const overview: LimitsOverview = limitsOf([
      {
        engine: "codex",
        checked_at: new Date().toISOString(),
        limits: {},
        plan: "Plus",
        windows: [{ id: "primary", label: "5 hours", used_percent: 100, window_minutes: 300, resets_at: soon }],
      },
      {
        engine: "claude",
        checked_at: new Date().toISOString(),
        limits: {},
        plan: "Max",
        windows: [{ id: "five_hour", label: "5 hours", used_percent: 100, window_minutes: 300, resets_at: soon }],
      },
      {
        engine: "cursor",
        checked_at: new Date().toISOString(),
        limits: {},
        plan: "Pro",
        windows: [{ id: "autoPercentUsed", label: "Auto", used_percent: 15, window_minutes: 43200, resets_at: soon }],
      },
    ]);
    await readLimits("overview", async () => overview);

    mock.handle("PUT", "/api/projects/p-app/preferences", {
      values: {
        default_engine: "codex",
        default_model: "gpt-5",
        disabled_engines: [],
        fallback_engine: "claude",
        fallback_model: "claude-sonnet-4",
      },
    });

    const engines = [
      engine("codex", "Codex"),
      engine("claude", "Claude"),
      engine("cursor", "Cursor"),
    ];
    const { result } = renderHook(() => useDraftModelDefaults("p-app", engines, null));

    await waitFor(() => expect(result.current.loading).toBe(false));
    expect(result.current.engine?.id).toBe("cursor");
    expect(result.current.fallback?.fromEngineName).toBe("Codex");
  });
});
