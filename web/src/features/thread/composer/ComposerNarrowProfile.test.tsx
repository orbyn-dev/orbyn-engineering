import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { api } from "../../../api/client";
import type { EngineModels, EngineStatus, Thread } from "../../../api/types";
import { useConnection } from "../../../product/state/connection";
import { useModelStore } from "../../../product/state/modelStore";
import { useUi } from "../../../product/state/ui";
import { useWorkspace } from "../../../product/state/workspace";
import { Composer } from "./Composer";

function makeResizeObserver(width: number) {
  return class {
    constructor(private readonly cb: ResizeObserverCallback) {}
    observe(target: Element) {
      this.cb([{ target, contentRect: { width } } as ResizeObserverEntry], this as unknown as ResizeObserver);
    }
    unobserve() {}
    disconnect() {}
  };
}

const makeEngine = (managed = true) =>
  ({
    id: "claude",
    name: "Claude",
    installed: true,
    capabilities: { managed, permission_modes: ["supervised", "auto_edits", "auto", "full_access"], approvals: true, skill_delivery: [] },
  }) as unknown as EngineStatus;

const makeThread = (patch: Partial<Thread> = {}): Thread =>
  ({
    id: "t1",
    project_id: "p1",
    title: "Composer profile removal",
    engine: "claude",
    model: "claude-opus",
    cwd: "/r",
    worktree: null,
    skill_profile: null,
    scratch: false,
    active_run: null,
    last_run_state: null,
    created_at: "",
    updated_at: "",
    lifecycle: { permission_mode: "supervised" },
    ...patch,
  }) as unknown as Thread;

const catalog: EngineModels = {
  favorites: [],
  engine: "claude",
  source: "engine",
  checked_at: "fixture",
  error: null,
  fallback: false,
  models: [{ id: "claude-opus", label: "Claude Opus", description: null, is_default: true, custom: false, options: [] }],
  options: [],
  agents: [],
  output_styles: [],
};

beforeEach(() => {
  useUi.setState({ drafts: {}, stashes: {} });
  useWorkspace.setState({
    approvals: { data: [], error: null, loading: false },
    engines: { data: [makeEngine(true)], error: null, loading: false },
    threads: { t1: makeThread() },
    refreshThread: vi.fn(async () => undefined) as never,
  });
  useModelStore.setState({ byEngine: { claude: catalog }, loading: {}, errors: {} });
  vi.spyOn(api, "queue").mockResolvedValue([]);
  vi.spyOn(api, "models").mockResolvedValue(catalog);
  vi.spyOn(api, "thread").mockResolvedValue(makeThread());
});

afterEach(() => {
  useConnection.setState({ crewPreview: false });
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("Composer removes the Profile picker in wide and narrow layouts", () => {
  it("renders no Profile picker or No profile text in wide Composer (width: 1024)", async () => {
    vi.stubGlobal("ResizeObserver", makeResizeObserver(1024));
    const { container } = render(<Composer thread={makeThread()} engine={makeEngine(true)} showContext />);

    expect(container.querySelector(".composer-controls[data-folded]")).toBeNull();
    expect(screen.getByRole("button", { name: "Claude Opus" })).toBeVisible();
    expect(screen.queryByRole("button", { name: /^Profile:/ })).toBeNull();
    expect(screen.queryByText("No profile")).toBeNull();
    expect(screen.queryByText("Profile")).toBeNull();
  });

  it("folds Crew actions first at 580px while keeping Model visible, then folds both at 380px", async () => {
    useConnection.setState({ crewPreview: true });
    vi.stubGlobal("ResizeObserver", makeResizeObserver(580));
    const user = userEvent.setup();
    const med = render(<Composer thread={makeThread()} engine={makeEngine(true)} showContext />);
    expect(med.container.querySelector(".composer-bar[data-fold-crew]")).not.toBeNull();
    expect(med.container.querySelector(".composer-controls[data-folded]")).toBeNull();
    expect(screen.getByRole("button", { name: "Claude Opus" })).toBeVisible();

    const overflow580 = await screen.findByRole("button", { name: "Composer controls" });
    expect(overflow580).toHaveAttribute("aria-expanded", "false");
    await user.click(overflow580);
    expect(overflow580).toHaveAttribute("aria-expanded", "true");
    const menu580 = await screen.findByRole("menu", { name: "Composer controls" });
    expect(within(menu580).queryByRole("menuitem", { name: "Claude Opus" })).toBeNull();
    const futuresItem = within(menu580).getByRole("menuitem", { name: "Explore consequences" });
    expect(within(menu580).getByRole("menuitem", { name: "Counterexamples" })).toBeVisible();
    await user.click(futuresItem);
    const futuresDialog = await screen.findByRole("dialog", { name: "Explore consequences" });
    expect(futuresDialog).toBeInTheDocument();
    await user.click(within(futuresDialog).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

    await user.click(overflow580);
    const menu580Again = await screen.findByRole("menu", { name: "Composer controls" });
    await user.click(within(menu580Again).getByRole("menuitem", { name: "Counterexamples" }));
    const ceDialog = await screen.findByRole("dialog", { name: "Counterexamples" });
    expect(ceDialog).toBeInTheDocument();
    await user.click(within(ceDialog).getByRole("button", { name: "Close" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    med.unmount();

    vi.stubGlobal("ResizeObserver", makeResizeObserver(380));
    const { container } = render(<Composer thread={makeThread()} engine={makeEngine(true)} showContext />);

    expect(container.querySelector(".composer-controls[data-folded]")).not.toBeNull();
    expect(container.querySelector(".composer-bar[data-fold-crew]")).not.toBeNull();
    await user.click(await screen.findByRole("button", { name: "Composer controls" }));
    const controlsMenu = await screen.findByRole("menu", { name: "Composer controls" });
    expect(within(controlsMenu).getByRole("menuitem", { name: "Claude Opus" })).toBeVisible();
    expect(within(controlsMenu).getByRole("menuitem", { name: /^Permissions:/ })).toBeVisible();
    expect(within(controlsMenu).getByRole("menuitem", { name: "Explore consequences" })).toBeVisible();
    expect(within(controlsMenu).getByRole("menuitem", { name: "Counterexamples" })).toBeVisible();
    expect(within(controlsMenu).queryByRole("menuitem", { name: "Profile" })).toBeNull();
    expect(within(controlsMenu).queryByText("No profile")).toBeNull();
  });
});
