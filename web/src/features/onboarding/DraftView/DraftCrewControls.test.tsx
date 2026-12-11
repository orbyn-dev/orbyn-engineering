import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { useConnection } from "../../../product/state/connection";
import { DEFAULT_CREW_GLOBAL, useCrewProfiles } from "../../crew/home/crewProfileStore";
import { useDraftCrewControls } from "./DraftCrewControls";

function Harness({ projectId }: { projectId: string | null }) {
  const controls = useDraftCrewControls(projectId, false);
  return (
    <div>
      <span data-testid="mode">{controls.mode}</span>
      <span data-testid="blocked">{String(controls.setupBlocked)}</span>
      {controls.setupBanner}
      {controls.modeToggle}
    </div>
  );
}

describe("DraftCrewControls", () => {
  beforeEach(() => {
    window.location.hash = "#/";
    vi.spyOn(globalThis, "fetch").mockRejectedValue(new Error("offline"));
    useConnection.setState({ crewPreview: true });
    useCrewProfiles.setState({
      global: structuredClone(DEFAULT_CREW_GLOBAL),
      projects: {},
    });
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it("renders Team | Solo toggle and Set up team banner for unconfigured/stale projects", async () => {
    const user = userEvent.setup();
    render(<Harness projectId="proj-new" />);

    expect(screen.getByTestId("mode")).toHaveTextContent("team");
    expect(screen.getByTestId("blocked")).toHaveTextContent("true");
    const banner = screen.getByRole("status", { name: "Set up team" });
    expect(within(banner).getByText("Set up team for this project")).toBeInTheDocument();

    await user.click(within(banner).getByRole("button", { name: "Set up team" }));
    expect(window.location.hash).toBe("#/crew/setup?project=proj-new");

    await user.click(within(banner).getByRole("button", { name: "Run Solo once" }));
    expect(screen.getByTestId("mode")).toHaveTextContent("solo");
    expect(screen.getByTestId("blocked")).toHaveTextContent("false");
    expect(screen.queryByRole("status", { name: "Set up team" })).toBeNull();
  });

  it("does not render Team | Solo toggle on scratch drafts", () => {
    render(<Harness projectId={null} />);
    expect(screen.queryByRole("tablist", { name: "Reply scope" })).toBeNull();
    expect(screen.getByTestId("blocked")).toHaveTextContent("false");
  });

  it("hides Set up team banner when project profile is ready", () => {
    useCrewProfiles.getState().saveProjectProfile("proj-ready", { status: "ready" });
    render(<Harness projectId="proj-ready" />);

    expect(screen.getByRole("tablist", { name: "Reply scope" })).toBeInTheDocument();
    expect(screen.queryByRole("status", { name: "Set up team" })).toBeNull();
  });

  it("blocks stale projects and unconfigured @mentions, while allowing plain unconfigured prompts", () => {
    useCrewProfiles.getState().saveProjectProfile("proj-stale", {
      status: "stale",
      staleReasons: ["Builder model unavailable"],
    });
    const staleRef: { current: ReturnType<typeof useDraftCrewControls> | null } = { current: null };
    function StaleProbe() {
      staleRef.current = useDraftCrewControls("proj-stale", false);
      return null;
    }
    const { unmount } = render(<StaleProbe />);
    expect(staleRef.current!.isBlockedFor("fix the login bug")).toBe(true);
    unmount();

    const uncfgRef: { current: ReturnType<typeof useDraftCrewControls> | null } = { current: null };
    function UncfgProbe() {
      uncfgRef.current = useDraftCrewControls("proj-uncfg", false);
      return null;
    }
    render(<UncfgProbe />);
    expect(uncfgRef.current!.isBlockedFor("hello")).toBe(false);
    expect(uncfgRef.current!.isBlockedFor("check @README.md")).toBe(false);
    expect(uncfgRef.current!.isBlockedFor("@Builder fix it")).toBe(true);
    expect(uncfgRef.current!.preLaunchBlockReason("@Builder fix it", true)).toBeTruthy();
    expect(uncfgRef.current!.preLaunchBlockReason("check @README.md", true)).toBeNull();
  });

  it("routes @mention posts via postThreadChannel on ready Team drafts", async () => {
    useCrewProfiles.getState().saveProjectProfile("proj-ready", { status: "ready" });
    vi.restoreAllMocks();
    const fetchSpy = vi.spyOn(globalThis, "fetch").mockImplementation((input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.includes("/channel/post")) {
        return Promise.resolve(
          new Response(
            JSON.stringify({
              target: { kind: "direct_bot", bot_id: "build" },
              stale_reasons: [],
              enqueued_task_ids: ["task-1"],
            }),
            { status: 200, headers: { "content-type": "application/json" } },
          ),
        );
      }
      return Promise.reject(new Error("offline"));
    });
    const ref: { current: ReturnType<typeof useDraftCrewControls> | null } = { current: null };
    function Probe() {
      ref.current = useDraftCrewControls("proj-ready", false);
      return null;
    }
    render(<Probe />);
    const setError = vi.fn();
    const outcome = await ref.current!.routeChannelPost("th-1", "@Builder check this", false, setError);
    expect(outcome).toBe("dispatched");
    expect(fetchSpy).toHaveBeenCalled();
    expect(setError).not.toHaveBeenCalled();
  });

  it("gates proposed and probing profiles in SetupGate without overwriting proposed to unconfigured", async () => {
    useCrewProfiles.getState().saveProjectProfile("proj-proposed", { status: "proposed" });
    vi.restoreAllMocks();
    vi.spyOn(globalThis, "fetch").mockImplementation((input) => {
      const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
      if (url.includes("/channel/post")) {
        return Promise.resolve(
          new Response(
            JSON.stringify({
              thread_id: "th-prop",
              state: "setup_gate",
              target: { kind: "setup_gate" },
              llm_routing_calls: 0,
              stale_reasons: [],
              delegated_bots: [],
            }),
            { status: 200, headers: { "content-type": "application/json" } },
          ),
        );
      }
      return Promise.reject(new Error("offline"));
    });
    const ref: { current: ReturnType<typeof useDraftCrewControls> | null } = { current: null };
    function Probe() {
      ref.current = useDraftCrewControls("proj-proposed", false);
      return <div>{ref.current.setupBanner}</div>;
    }
    render(<Probe />);
    expect(ref.current!.setupBlocked).toBe(true);
    expect(ref.current!.isBlockedFor("plain prompt")).toBe(true);
    expect(screen.getByRole("status", { name: "Set up team" })).toBeInTheDocument();

    const setError = vi.fn();
    const outcome = await ref.current!.routeChannelPost("th-prop", "plain prompt", false, setError);
    expect(outcome).toBe("blocked");
    expect(setError).toHaveBeenCalled();
    expect(useCrewProfiles.getState().projects["proj-proposed"]?.status).toBe("proposed");
  });
});
