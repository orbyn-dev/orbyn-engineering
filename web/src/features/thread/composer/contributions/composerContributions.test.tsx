import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../../api/client";
import type { EngineModels, EngineStatus, Thread } from "../../../../api/types";
import { setContributionSurfaceModeForTest, type ContributionEntry } from "../../../../product/contributions/registry";
import { useConnection } from "../../../../product/state/connection";
import { useModelStore } from "../../../../product/state/modelStore";
import { useUi } from "../../../../product/state/ui";
import { useWorkspace } from "../../../../product/state/workspace";
import { useVoiceStore } from "../../../voice";
import { Composer } from "../Composer";
import { COMPOSER_ACTION_CONTRIBUTIONS, ComposerActionContributions, type ComposerActionContributionProps } from "./composerActionContributions";

function makeResizeObserver(width: number) {
  return class {
    constructor(private readonly cb: ResizeObserverCallback) {}
    observe(target: Element) { this.cb([{ target, contentRect: { width } } as ResizeObserverEntry], this as unknown as ResizeObserver); }
    unobserve() {}
    disconnect() {}
  };
}

const makeEngine = (): EngineStatus => ({
  id: "claude", name: "Claude", installed: true,
  capabilities: { managed: true, permission_modes: ["supervised", "auto_edits", "auto", "full_access"], approvals: true, skill_delivery: [] },
}) as unknown as EngineStatus;

const makeThread = (patch: Partial<Thread> = {}): Thread => ({
  id: "t1", project_id: "p1", title: "Composer contributions", engine: "claude", model: "claude-opus", cwd: "/r",
  worktree: null, skill_profile: null, scratch: false, active_run: null, last_run_state: null, created_at: "", updated_at: "",
  lifecycle: { permission_mode: "supervised" }, ...patch,
}) as unknown as Thread;

const catalog: EngineModels = {
  favorites: [], engine: "claude", source: "engine", checked_at: "fixture", error: null, fallback: false,
  models: [{ id: "claude-opus", label: "Claude Opus", description: null, is_default: true, custom: false, options: [] }],
  options: [], agents: [], output_styles: [],
};

const flushEffects = async () => {
  await act(async () => { await Promise.resolve(); await Promise.resolve(); });
};

beforeEach(() => {
  vi.stubGlobal("ResizeObserver", makeResizeObserver(1024));
  useVoiceStore.getState().reset();
  useVoiceStore.setState({ voiceEnabled: true, modelReady: true });
  useConnection.setState({ crewPreview: false, remote: false });
  useUi.setState({ drafts: {}, stashes: {} });
  useWorkspace.setState({
    approvals: { data: [], error: null, loading: false },
    engines: { data: [makeEngine()], error: null, loading: false },
    threads: { t1: makeThread(), t2: makeThread({ id: "t2" }) },
    refreshThread: vi.fn(async () => undefined) as never,
  });
  useModelStore.setState({ byEngine: { claude: catalog }, loading: {}, errors: {} });
  vi.spyOn(api, "queue").mockResolvedValue([]);
  vi.spyOn(api, "models").mockResolvedValue(catalog);
  vi.spyOn(api, "thread").mockResolvedValue(makeThread());
});

afterEach(() => {
  setContributionSurfaceModeForTest(null);
  useVoiceStore.getState().reset();
  useConnection.setState({ crewPreview: false, remote: false });
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("composer bar action contributions", () => {
  it("renders identical ComposerBar DOM in contributions and fallback modes", async () => {
    const contrib = render(<Composer thread={makeThread()} engine={makeEngine()} showContext />);
    await flushEffects();
    expect(screen.getByRole("button", { name: "Talk to Chief of Staff" })).toBeVisible();
    expect(screen.getByRole("img", { name: "Chief of Staff" })).toBeVisible();
    const contribHtml = contrib.container.querySelector(".composer-bar")!.innerHTML;
    contrib.unmount();

    setContributionSurfaceModeForTest("fallback");
    const fallback = render(<Composer thread={makeThread()} engine={makeEngine()} showContext />);
    await flushEffects();
    expect(fallback.container.querySelector(".composer-bar")!.innerHTML).toBe(contribHtml);
  });

  it("isolates a throwing voice contribution while keeping sibling actions, draft text, and textarea focus intact, then resets on thread change", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const user = userEvent.setup();
    let voiceShouldThrow = false;
    const entries: ContributionEntry<ComposerActionContributionProps>[] = COMPOSER_ACTION_CONTRIBUTIONS.map((entry) =>
      entry.id === "composer.voice"
        ? { ...entry, render: (props) => { if (voiceShouldThrow) throw new Error("voice exploded"); return entry.render(props); } }
        : entry,
    );

    const view = render(<Composer thread={makeThread({ id: "t1" })} engine={makeEngine()} showContext actionContributions={entries} />);
    await flushEffects();

    const textarea = screen.getByRole("textbox");
    await user.click(textarea);
    await user.type(textarea, "keep my unsent draft");
    expect(textarea).toHaveValue("keep my unsent draft");
    expect(document.activeElement).toBe(textarea);

    voiceShouldThrow = true;
    view.rerender(<Composer thread={makeThread({ id: "t1" })} engine={makeEngine()} showContext actionContributions={entries} />);
    await flushEffects();

    expect(screen.queryByRole("button", { name: "Talk to Chief of Staff" })).toBeNull();
    expect(screen.getByRole("img", { name: "Chief of Staff" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Send" })).toBeEnabled();
    expect(screen.getByRole("textbox")).toBe(textarea);
    expect(textarea).toHaveValue("keep my unsent draft");
    expect(document.activeElement).toBe(textarea);

    voiceShouldThrow = false;
    view.rerender(<Composer thread={makeThread({ id: "t2" })} engine={makeEngine()} showContext actionContributions={entries} />);
    await flushEffects();
    expect(screen.getByRole("button", { name: "Talk to Chief of Staff" })).toBeVisible();
  });

  it("isolates a throwing snapshot contribution and resets cleanly when resetKey changes", () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    let snapshotShouldThrow = true;
    const entries: ContributionEntry<ComposerActionContributionProps>[] = COMPOSER_ACTION_CONTRIBUTIONS.map((entry) =>
      entry.id === "composer.snapshot"
        ? { ...entry, render: (props) => { if (snapshotShouldThrow) throw new Error("snapshot exploded"); return props.snapshotButton; } }
        : entry,
    );
    const baseProps: ComposerActionContributionProps = {
      threadId: "t1", projectId: "p1", busy: false, serviceDown: false,
      snapshotButton: <button type="button">Snap Shot</button>, crewModeToggle: null,
    };

    const view = render(<ComposerActionContributions props={baseProps} resetKey="t1" entries={entries} />);
    expect(screen.queryByRole("button", { name: "Snap Shot" })).toBeNull();
    expect(screen.getByRole("button", { name: "Talk to Chief of Staff" })).toBeVisible();
    expect(screen.getByRole("img", { name: "Chief of Staff" })).toBeVisible();

    snapshotShouldThrow = false;
    view.rerender(<ComposerActionContributions props={baseProps} resetKey="t2" entries={entries} />);
    expect(screen.getByRole("button", { name: "Snap Shot" })).toBeVisible();
  });
});
