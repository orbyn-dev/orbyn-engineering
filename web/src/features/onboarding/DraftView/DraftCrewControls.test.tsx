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
});
