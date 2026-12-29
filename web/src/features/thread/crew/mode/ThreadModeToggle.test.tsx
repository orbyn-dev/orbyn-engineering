import { act, render, renderHook, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useConnection } from "../../../../product/state/connection";
import { DEFAULT_CREW_GLOBAL, useCrewProfiles } from "../../../crew/home/crewProfileStore";
import { FakeCrewServer, makeThread, noop } from "../support/fakeCrewServer";
import {
  clearInitialThreadModes,
  getRememberedThreadMode,
  rememberInitialThreadMode,
  useComposerCrew,
} from "../useComposerCrew";
import { ThreadModeToggle } from "./ThreadModeToggle";

function setProjectStatus(
  projectId: string,
  status: "unconfigured" | "probing" | "proposed" | "ready" | "stale",
  defaultThreadMode?: "team" | "solo" | null,
) {
  useCrewProfiles.setState((state) => ({
    projects: {
      ...state.projects,
      [projectId]: {
        ...state.getProjectProfile(projectId),
        status,
        ...(defaultThreadMode !== undefined ? { defaultThreadMode } : {}),
        ...(status === "stale" ? { staleReasons: ["Builder signed out"] } : {}),
      },
    },
  }));
}

describe("ThreadModeToggle", () => {
  it("renders Reply scope tabs with active state, roving tabIndex, and titles", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    const { rerender } = render(<ThreadModeToggle mode="team" onChange={onChange} />);

    const tablist = screen.getByRole("tablist", { name: "Reply scope" });
    expect(tablist).toHaveClass("crew-tseg");
    const team = screen.getByRole("tab", { name: "Team" });
    const solo = screen.getByRole("tab", { name: "Solo" });

    expect(team).toHaveClass("crew-tseg-btn", "is-active");
    expect(team).toHaveAttribute("aria-selected", "true");
    expect(team).toHaveAttribute("tabindex", "0");
    expect(team).toHaveAttribute("title", "Chief of Staff with Project Crew delegation");

    expect(solo).toHaveClass("crew-tseg-btn");
    expect(solo).not.toHaveClass("is-active");
    expect(solo).toHaveAttribute("aria-selected", "false");
    expect(solo).toHaveAttribute("tabindex", "-1");
    expect(solo).toHaveAttribute("title", "Direct chat with Chief of Staff only");

    await user.click(team);
    expect(onChange).not.toHaveBeenCalled();

    await user.click(solo);
    expect(onChange).toHaveBeenCalledWith("solo");

    rerender(<ThreadModeToggle mode="solo" onChange={onChange} />);
    expect(solo).toHaveAttribute("aria-selected", "true");
    expect(solo).toHaveAttribute("tabindex", "0");
    expect(team).toHaveAttribute("aria-selected", "false");
    expect(team).toHaveAttribute("tabindex", "-1");
  });

  it("supports ArrowLeft/ArrowRight roving focus and respects teamDisabled and disabled", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    const { rerender } = render(<ThreadModeToggle mode="team" onChange={onChange} />);

    const team = screen.getByRole("tab", { name: "Team" });
    const solo = screen.getByRole("tab", { name: "Solo" });
    team.focus();
    await user.keyboard("{ArrowRight}");
    expect(solo).toHaveFocus();
    expect(onChange).toHaveBeenLastCalledWith("solo");

    rerender(<ThreadModeToggle mode="solo" onChange={onChange} />);
    await user.keyboard("{ArrowLeft}");
    expect(team).toHaveFocus();
    expect(onChange).toHaveBeenLastCalledWith("team");

    onChange.mockClear();
    rerender(<ThreadModeToggle mode="solo" teamDisabled teamTitle="Finish Crew setup" onChange={onChange} />);
    expect(team).toBeDisabled();
    expect(team).toHaveAttribute("title", "Finish Crew setup");
    expect(solo).toBeEnabled();
    solo.focus();
    await user.keyboard("{ArrowLeft}");
    expect(solo).toHaveFocus();
    expect(onChange).not.toHaveBeenCalled();

    rerender(<ThreadModeToggle mode="team" disabled onChange={onChange} />);
    expect(team).toBeDisabled();
    expect(solo).toBeDisabled();
    await user.click(solo);
    expect(onChange).not.toHaveBeenCalled();
  });

  it("keeps Solo tabbable (tabIndex=0) when mode is team and teamDisabled is true so keyboard users can switch out", async () => {
    const user = userEvent.setup();
    const onChange = vi.fn();
    render(
      <>
        <button type="button">Before</button>
        <ThreadModeToggle mode="team" teamDisabled teamTitle="Finish Crew setup" onChange={onChange} />
      </>,
    );

    const before = screen.getByRole("button", { name: "Before" });
    const team = screen.getByRole("tab", { name: "Team" });
    const solo = screen.getByRole("tab", { name: "Solo" });

    expect(team).toBeDisabled();
    expect(team).toHaveAttribute("tabindex", "-1");
    expect(solo).toBeEnabled();
    expect(solo).toHaveAttribute("tabindex", "0");

    before.focus();
    await user.tab();
    expect(solo).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(onChange).toHaveBeenCalledWith("solo");
  });
});

describe("useComposerCrew thread mode", () => {
  beforeEach(() => {
    clearInitialThreadModes();
    useConnection.setState({ crewPreview: true });
    useCrewProfiles.setState({
      global: { ...structuredClone(DEFAULT_CREW_GLOBAL), defaultThreadMode: "team" },
      projects: {},
    });
  });

  afterEach(() => {
    clearInitialThreadModes();
    vi.restoreAllMocks();
  });

  it("initializes mode from remembered -> storedProfile.defaultThreadMode -> global.defaultThreadMode", () => {
    new FakeCrewServer();
    setProjectStatus("p-ready", "ready", "solo");
    const tGlobal = makeThread({ id: "t-global", project_id: "p-ready-global" });
    setProjectStatus("p-ready-global", "ready", null);

    const rGlobal = renderHook(() => useComposerCrew(tGlobal, false, false, noop));
    expect(rGlobal.result.current.mode).toBe("team");

    const tProj = makeThread({ id: "t-proj", project_id: "p-ready" });
    const rProj = renderHook(() => useComposerCrew(tProj, false, false, noop));
    expect(rProj.result.current.mode).toBe("solo");

    rememberInitialThreadMode("t-proj", "team");
    const rRemembered = renderHook(() => useComposerCrew(tProj, false, false, noop));
    expect(rRemembered.result.current.mode).toBe("team");
  });

  it("persists toggles, updates sibling hooks synchronously, and sends the toggled mode to channel/post", async () => {
    const user = userEvent.setup();
    const server = new FakeCrewServer();
    setProjectStatus("p-live", "ready", "team");
    const thread = makeThread({ id: "t-toggle", project_id: "p-live" });

    const sibling = renderHook(() => useComposerCrew(thread, false, false, noop));
    function Harness() {
      const crew = useComposerCrew(thread, false, false, noop);
      return (
        <div>
          <span data-testid="mode">{crew.mode}</span>
          {crew.modeToggle}
        </div>
      );
    }
    render(<Harness />);

    expect(screen.getByTestId("mode")).toHaveTextContent("team");
    expect(sibling.result.current.mode).toBe("team");

    await user.click(screen.getByRole("tab", { name: "Solo" }));
    expect(screen.getByTestId("mode")).toHaveTextContent("solo");
    expect(sibling.result.current.mode).toBe("solo");
    expect(getRememberedThreadMode("t-toggle")).toBe("solo");

    server.queueChannelPost({
      thread_id: thread.id,
      state: "dispatched",
      target: { kind: "cos_direct" },
      llm_routing_calls: 0,
      stale_reasons: [],
      delegated_bots: [],
    });
    await act(async () => {
      await sibling.result.current.routeChannelPost("hello");
    });
    expect(server.channelPosts[0]).toMatchObject({ body: { mode: "solo" } });
  });

  it.each(["unconfigured", "proposed", "probing", "stale"] as const)("keeps one setup route in Solo for %s and requires explicit Team after setup", async (status) => {
    const user = userEvent.setup();
    const server = new FakeCrewServer();
    const thread = makeThread({ id: "t-recover", project_id: "p-recover" });
    setProjectStatus(thread.project_id, status, "team");
    function Harness({ busy = false }) {
      const crew = useComposerCrew(thread, false, busy, noop);
      return <>{crew.modeToggle}{crew.setupBanner}</>;
    }
    const view = render(<Harness />);
    const solo = screen.getByRole("tab", { name: "Solo" });
    await user.click(solo);
    expect(screen.getByRole("tab", { name: "Team" })).toBeDisabled();
    expect(screen.queryByRole("status", { name: "Chief of Staff settings" })).toBeNull();
    const setup = screen.getByRole("link", { name: "Team setup" });
    expect(setup).toHaveAttribute("href", "#/crew/setup?project=p-recover");
    await user.tab();
    expect(setup).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(server.channelPosts).toHaveLength(0);
    view.rerender(<Harness busy />);
    expect(screen.queryByRole("link", { name: "Team setup" })).toBeNull();
    act(() => setProjectStatus(thread.project_id, "ready", "team"));
    view.rerender(<Harness />);
    expect(solo).toHaveAttribute("aria-selected", "true");
    expect(screen.queryByRole("link", { name: "Team setup" })).toBeNull();
    solo.focus();
    await user.keyboard("{ArrowLeft}");
    expect(getRememberedThreadMode(thread.id)).toBe("team");
    const current = renderHook(() => useComposerCrew(thread, false, false, noop));
    server.queueChannelPost({ thread_id: thread.id, state: "dispatched", target: { kind: "cos_direct" },
      llm_routing_calls: 0, stale_reasons: [], delegated_bots: [] });
    await current.result.current.routeChannelPost("Use Team");
    expect(server.channelPosts[0]?.body.mode).toBe("team");
  });

  it("disables both tabs while busy, disables Team when unconfigured/stale, and hides SetupTeamBanner in Solo", async () => {
    const user = userEvent.setup();
    new FakeCrewServer();
    setProjectStatus("p-unconf", "unconfigured");
    const tUnconf = makeThread({ id: "t-unconf", project_id: "p-unconf" });

    function ToggleHarness({ thread, busy }: { thread: ReturnType<typeof makeThread>; busy: boolean }) {
      const crew = useComposerCrew(thread, false, busy, noop);
      return (
        <div>
          {crew.setupBanner}
          {crew.modeToggle}
        </div>
      );
    }

    const unconfView = render(<ToggleHarness thread={tUnconf} busy={false} />);
    expect(screen.getByRole("tab", { name: "Team" })).toBeDisabled();
    expect(screen.getByRole("tab", { name: "Solo" })).toBeEnabled();
    expect(screen.getByRole("tab", { name: "Solo" })).toHaveAttribute("aria-selected", "true");
    unconfView.unmount();

    setProjectStatus("p-stale", "stale", "team");
    const tStale = makeThread({ id: "t-stale", project_id: "p-stale" });
    const staleView = render(<ToggleHarness thread={tStale} busy={false} />);
    expect(screen.getByRole("status", { name: "Chief of Staff settings" })).toBeVisible();
    expect(screen.getByRole("tab", { name: "Team" })).toBeDisabled();
    expect(screen.getByRole("tab", { name: "Solo" })).toBeEnabled();

    await user.click(screen.getByRole("tab", { name: "Solo" }));
    expect(screen.queryByRole("status", { name: "Chief of Staff settings" })).toBeNull();
    expect(screen.getByRole("tab", { name: "Solo" })).toHaveAttribute("aria-selected", "true");

    staleView.rerender(<ToggleHarness thread={tStale} busy />);
    expect(screen.getByRole("tab", { name: "Team" })).toBeDisabled();
    expect(screen.getByRole("tab", { name: "Solo" })).toBeDisabled();
  });
});
