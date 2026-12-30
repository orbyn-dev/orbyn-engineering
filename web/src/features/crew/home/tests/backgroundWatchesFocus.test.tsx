import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { installMockFetch } from "../../../../test-support";
import { useConnection } from "../../../../product/state/connection";
import { useWorkspace } from "../../../../product/state/workspace";
import { useWatchFocus } from "../../autopilot/approvals/watchFocus";
import { CrewActivityTab } from "../CrewActivityTab";
import { CrewHome } from "../CrewHome";

const p1 = { id: "p-app", name: "orbyn-app", trusted: true, is_git: true, path: "/fixture/app" };
const p2 = { id: "p-two", name: "docs-site", trusted: true, is_git: true, path: "/fixture/two" };

beforeEach(() => {
  useWatchFocus.getState().clear();
  useConnection.setState({ remote: false, crewPreview: true });
  useWorkspace.setState({
    projects: { data: [p1, p2] as never, error: null, loading: false },
  });
  window.location.hash = "#/crew/activity";
});

afterEach(() => {
  useWatchFocus.getState().clear();
  vi.restoreAllMocks();
});

describe("Background Watches focus persistence (UX-044)", () => {
  it("keeps Watches mounted and persists filter=watches in the hash after BackgroundTab clears useWatchFocus", async () => {
    const mock = installMockFetch();
    mock.reset("crew-background-watch");
    useWatchFocus.getState().ask("bg-watch-docs", "p-app");

    render(<CrewActivityTab project={p1 as never} />);

    const watchesBtn = screen.getByRole("button", { name: "Watches" });
    await waitFor(() => {
      expect(watchesBtn).toHaveAttribute("aria-pressed", "true");
      expect(window.location.hash).toContain("filter=watches");
      expect(useWatchFocus.getState().id).toBeNull();
    });
    const panel = await screen.findByRole("region", { name: /watch/i });
    expect(panel).toBeVisible();
    expect(within(panel).getByRole("button", { name: "Background crews" })).toHaveFocus();
  });

  it("preserves filter=watches when switching projects in CrewHome Activity", async () => {
    const mock = installMockFetch();
    mock.reset("crew-background-watch");
    window.location.hash = "#/crew/activity?filter=watches&project=p-app";

    const user = userEvent.setup();
    render(<CrewHome initialTab="activity" initialFilter="watches" initialProjectId="p-app" />);

    const projectSelect = await screen.findByRole("button", { name: "Project" });
    await user.click(projectSelect);
    await user.click(await screen.findByRole("option", { name: "docs-site" }));

    await waitFor(() => {
      expect(window.location.hash).toContain("filter=watches");
      expect(window.location.hash).toContain("project=p-two");
    });
  });
});
