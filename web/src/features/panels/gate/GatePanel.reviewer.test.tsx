import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { Thread } from "../../../api/types";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { DEFAULT_CREW_GLOBAL, useCrewProfiles } from "../../crew/home/crewProfileStore";
import { setGateApi } from "./gateClient";
import { GatePanel } from "./GatePanel";
import { TaskGateBar } from "./TaskGateBar";

const THREAD: Thread = {
  id: "thread-gate-rev",
  project_id: "proj-gate",
  title: "Review auth patch",
  engine: "claude",
  model: "sonnet-4-6",
  cwd: "/repo",
  worktree: null,
  skill_profile: null,
  scratch: false,
  created_at: "2026-12-08T00:00:00Z",
  updated_at: "2026-12-08T00:00:00Z",
  active_run: null,
  last_run_state: null,
};

describe("GatePanel Reviewer Bot alignment", () => {
  beforeEach(() => {
    window.location.hash = "#/threads/thread-gate-rev";
    vi.spyOn(globalThis, "fetch").mockRejectedValue(new Error("offline"));
    useConnection.setState({ crewPreview: true });
    useWorkspace.setState((state) => ({
      ...state,
      threads: { ...state.threads, [THREAD.id]: THREAD },
    }));
    useCrewProfiles.setState({
      global: structuredClone(DEFAULT_CREW_GLOBAL),
      projects: {},
    });
  });

  afterEach(() => {
    setGateApi(null);
    vi.restoreAllMocks();
  });

  it("renders Reviewer BotFace in failed state with scrubbed error and Fix Reviewer model link to #/crew/setup", async () => {
    const user = userEvent.setup();
    setGateApi({
      read: async () => ({
        kind: "error",
        title: "Reviewer check failed",
        message: "Claude SDK token expired on Reviewer bot.",
        exitCode: 2,
      }),
    });

    const { container } = render(<GatePanel threadId={THREAD.id} />);
    const panel = await screen.findByRole("region", { name: "Review gate" });
    expect(container.querySelector('.bf-root[data-role="reviewer"][data-state="failed"]')).not.toBeNull();
    expect(within(panel).getByText("Claude SDK token expired on Reviewer bot.")).toBeInTheDocument();

    await user.click(within(panel).getByRole("button", { name: "Fix Reviewer model" }));
    expect(window.location.hash).toBe("#/crew/setup?project=proj-gate");
  });

  it("surfaces stale Reviewer profile reason and Fix Reviewer model in empty state", async () => {
    const user = userEvent.setup();
    useCrewProfiles.getState().saveProjectProfile("proj-gate", {
      status: "stale",
      staleReasons: ["Reviewer provider OpenCode is not installed"],
    });
    setGateApi({ read: async () => null });

    const { container } = render(<GatePanel threadId={THREAD.id} />);
    expect(await screen.findByText("Reviewer provider OpenCode is not installed")).toBeInTheDocument();
    expect(container.querySelector('.bf-root[data-role="reviewer"][data-state="failed"]')).not.toBeNull();

    await user.click(screen.getByRole("button", { name: "Fix Reviewer model" }));
    expect(window.location.hash).toBe("#/crew/setup?project=proj-gate");
  });

  it("falls back to Open Providers when Crew Preview is off, and renders TaskGateBar Reviewer BotFace + fallback message", async () => {
    useConnection.setState({ crewPreview: false });
    setGateApi({
      read: async () => ({
        kind: "error",
        title: "Reviewer check failed",
        message: "   ",
        exitCode: 1,
      }),
    });

    const { container } = render(
      <>
        <GatePanel threadId={THREAD.id} />
        <TaskGateBar threadId={THREAD.id} />
      </>,
    );
    const panel = await screen.findByRole("region", { name: "Review gate" });
    expect(within(panel).queryByRole("button", { name: "Fix Reviewer model" })).toBeNull();
    expect(within(panel).getByRole("button", { name: "Open Providers" })).toBeInTheDocument();

    const bar = screen.getByRole("region", { name: "Task gate" });
    expect(within(bar).getByText("Reviewer model failed to run this check.")).toBeInTheDocument();
    expect(container.querySelectorAll('.bf-root[data-role="reviewer"][data-state="failed"]').length).toBeGreaterThanOrEqual(2);
  });
});
