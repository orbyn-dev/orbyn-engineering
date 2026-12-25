import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import type { Project } from "../../../../generated/Project";
import { useConnection } from "../../../../product/state/connection";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { useBoardFocus } from "../../board/focus";
import { CrewSurface } from "./CrewSurface";
import { useRunFocus } from "./runFocus";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ crewPreview: false });
  window.location.hash = "";
  useRunFocus.getState().clear();
  useBoardFocus.getState().clear();
});

type Scenario = "crew" | `crew-${string}`;
const on = (scenario: Scenario) => {
  mock.reset(scenario);
  useConnection.setState({ crewPreview: true });
};

describe("CrewSurface", () => {
  it("renders a centered off-state EmptyState with Settings link while the service has no Crew routes", async () => {
    render(<CrewSurface tab="approvals" />);
    await waitFor(() => expect(mock.scenario).toBe("default"));
    const heading = screen.getByRole("heading", { level: 1, name: "Crew is turned off" });
    expect(heading).toHaveAttribute("data-page-title");
    expect(heading).toHaveAttribute("tabindex", "-1");
    expect(screen.getByRole("link", { name: "Open Settings › Crew & Bots" })).toHaveAttribute("href", "#/settings/crew");
    expect(screen.queryByRole("tablist")).toBeNull();
  });

  it("follows the shell flag on reconnect without a second preview lookup", async () => {
    on("crew-empty");
    render(<CrewSurface tab="inbox" />);
    await screen.findByRole("tab", { name: /^Inbox/ });
    act(() => useConnection.setState({ crewPreview: false }));
    expect(screen.getByRole("heading", { level: 1, name: "Crew is turned off" })).toBeVisible();
    expect(screen.queryByRole("tablist")).toBeNull();
    act(() => useConnection.setState({ crewPreview: true }));
    await screen.findByRole("tab", { name: /^Inbox/ });
    expect(vi.mocked(fetch).mock.calls.some(([url]) => String(url).includes("/api/crew/preview"))).toBe(false);
  });

  it("clears useRunFocus and useBoardFocus while mounted and lands on Activity", async () => {
    on("crew");
    useWorkspace.setState({ projects: { data: [{ id: "p-app", name: "orbyn-engineering", trusted: true, is_git: true, path: "/fixture/app" } as Project], loading: false, error: null } });
    const { rerender } = render(<CrewSurface tab="review" />);
    const activityTab = await screen.findByRole("tab", { name: /^Activity/ });
    expect(activityTab).toHaveAttribute("aria-selected", "true");

    act(() => {
      useRunFocus.getState().ask("r-main-1", "p-app");
    });
    await waitFor(() => expect(useRunFocus.getState()).toMatchObject({ id: null, project: null }));
    expect(screen.getByRole("tab", { name: /^Activity/ })).toHaveAttribute("aria-selected", "true");

    act(() => {
      useBoardFocus.getState().ask("crew-1", "task-1");
    });
    await waitFor(() => expect(useBoardFocus.getState()).toMatchObject({ crew: null, task: null }));

    rerender(<CrewSurface tab="team" />);
    expect(screen.getByRole("tab", { name: "Team" })).toHaveAttribute("aria-selected", "true");
    act(() => {
      useRunFocus.getState().ask("r-main-2", "p-app");
    });
    await waitFor(() => expect(screen.getByRole("tab", { name: /^Activity/ })).toHaveAttribute("aria-selected", "true"));
    expect(useRunFocus.getState()).toMatchObject({ id: null, project: null });
  });

  it("redirects legacy 9-tab Crew routes into the 3-tab Crew Home and 1-screen Project Setup while Preview is on", async () => {
    on("crew");
    const { rerender } = render(<CrewSurface tab="team" />);
    const tabs = await screen.findByRole("tablist", { name: "Crew" });
    expect(within(tabs).getAllByRole("tab").map((tab) => tab.textContent?.replace(/\d+$/, ""))).toEqual(["Team", "Activity", "Inbox"]);
    expect(screen.getByRole("tab", { name: "Team" })).toHaveAttribute("aria-selected", "true");
    expect(screen.getByRole("list", { name: "Crew team" })).toBeVisible();
    expect(screen.queryByRole("link", { name: "Crew home" })).toBeNull();

    rerender(<CrewSurface tab="activity" />);
    expect(screen.getByRole("tab", { name: /^Activity/ })).toHaveAttribute("aria-selected", "true");

    rerender(<CrewSurface tab="inbox" />);
    expect(screen.getByRole("tab", { name: /^Inbox/ })).toHaveAttribute("aria-selected", "true");

    window.location.hash = "#/crew/setup?project=p-app";
    rerender(<CrewSurface tab="setup" />);
    expect(await screen.findByRole("region", { name: "Chief of Staff proposal" })).toBeVisible();
    expect(screen.getByRole("region", { name: "Workspace rules" })).toBeVisible();

    const legacyCases: readonly { tab: Parameters<typeof CrewSurface>[0]["tab"]; hash: string; expectedHash: string; selected: RegExp }[] = [
      { tab: "approvals", hash: "#/crew/approvals", expectedHash: "#/crew/inbox", selected: /^Inbox/ },
      { tab: "trust", hash: "#/crew/trust", expectedHash: "#/crew/team", selected: /^Team/ },
      { tab: "review", hash: "#/crew/review", expectedHash: "#/crew/activity?filter=reviewer", selected: /^Activity/ },
      { tab: "flow", hash: "#/crew/flow", expectedHash: "#/crew/activity", selected: /^Activity/ },
      { tab: "board", hash: "#/crew/board", expectedHash: "#/crew/activity", selected: /^Activity/ },
      { tab: "map", hash: "#/crew/map", expectedHash: "#/crew/activity", selected: /^Activity/ },
      { tab: "lanes", hash: "#/crew/lanes", expectedHash: "#/crew/activity", selected: /^Activity/ },
      { tab: "background", hash: "#/crew/background", expectedHash: "#/crew/activity?filter=watches", selected: /^Activity/ },
    ];
    for (const entry of legacyCases) {
      window.location.hash = entry.hash;
      rerender(<CrewSurface tab={entry.tab} />);
      const tablist = await screen.findByRole("tablist", { name: "Crew" });
      expect(within(tablist).getAllByRole("tab").map((tab) => tab.textContent?.replace(/\d+$/, ""))).toEqual(["Team", "Activity", "Inbox"]);
      expect(within(tablist).getByRole("tab", { name: entry.selected })).toHaveAttribute("aria-selected", "true");
      expect(screen.queryByRole("link", { name: "Crew home" })).toBeNull();
      await waitFor(() => expect(window.location.hash).toBe(entry.expectedHash));
    }
  });

  it("opens the merge queue view in Crew Activity when the route keeps it", async () => {
    on("crew-review-queue");
    useWorkspace.setState({ projects: { data: [
      { id: "p-app", name: "orbyn-engineering", trusted: true, is_git: true, path: "/fixture/app" } as Project,
      { id: "p-notes", name: "local-notes", trusted: true, is_git: true, path: "/fixture/notes" } as Project,
    ], loading: false, error: null } });
    window.location.hash = "#/crew/activity?filter=reviewer&view=merge-queue";
    render(<CrewSurface tab="activity" />);
    expect(await screen.findByText("task-keys")).toBeVisible();
    expect(screen.getByRole("region", { name: "Merge queue" })).toBeVisible();

    const user = userEvent.setup();
    await user.click(screen.getByRole("button", { name: "Project" }));
    await user.click(within(screen.getByRole("listbox", { name: "Project" })).getByRole("option", { name: "local-notes" }));
    expect(window.location.hash).toBe("#/crew/activity?filter=reviewer&view=merge-queue&project=p-notes");
    expect(screen.getByRole("region", { name: "Merge queue" })).toBeVisible();
  });

  it("rewrites sequential legacy hashes (board, map, lanes) cleanly even when normalized tab stays activity", async () => {
    on("crew");
    window.location.hash = "#/crew/flow";
    render(<CrewSurface tab="activity" />);
    await waitFor(() => expect(window.location.hash).toBe("#/crew/activity"));

    for (const hash of ["#/crew/board", "#/crew/map", "#/crew/lanes", "#/crew/flow"]) {
      act(() => {
        window.location.hash = hash;
        window.dispatchEvent(new HashChangeEvent("hashchange"));
      });
      await waitFor(() => expect(window.location.hash).toBe("#/crew/activity"));
    }
  });

  it("wires ?view=dashboard, ?view=digest, and gives empty MergeQueueView a Back to Activity exit", async () => {
    const user = userEvent.setup();
    on("crew-empty");
    useWorkspace.setState({ projects: { data: [
      { id: "p-app", name: "orbyn-engineering-app", trusted: true, is_git: true, path: "/fixture/app" } as Project,
      { id: "p-site", name: "marketing-site", trusted: true, is_git: true, path: "/fixture/site" } as Project,
    ], loading: false, error: null } });

    window.location.hash = "#/crew/activity?view=merge-queue";
    const view = render(<CrewSurface tab="activity" />);
    expect(await screen.findByText("Nothing in the merge queue")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "← Back to Activity" }));
    await waitFor(() => expect(window.location.hash).toBe("#/crew/activity?project=p-app"));

    on("crew");
    act(() => {
      window.location.hash = "#/crew/activity?view=dashboard&project=p-app";
      window.dispatchEvent(new HashChangeEvent("hashchange"));
    });
    expect(await screen.findByRole("button", { name: "← Back to Activity" })).toBeVisible();

    // Switching project inside ?view=dashboard uses CrewHome's single topbar Project selector without injecting filter=reviewer.
    expect(screen.queryByRole("button", { name: /Project:/ })).toBeNull();
    const projectBtn = screen.getByRole("button", { name: "Project" });
    await user.click(projectBtn);
    await user.click(within(screen.getByRole("listbox", { name: "Project" })).getByRole("option", { name: "marketing-site" }));
    await waitFor(() => expect(window.location.hash).toBe("#/crew/activity?view=dashboard&project=p-site"));

    // When filter=reviewer IS active on ?view=dashboard, switching project preserves it.
    act(() => {
      window.location.hash = "#/crew/activity?filter=reviewer&view=dashboard&project=p-site";
      window.dispatchEvent(new HashChangeEvent("hashchange"));
    });
    await user.click(screen.getByRole("button", { name: "Project" }));
    await user.click(within(screen.getByRole("listbox", { name: "Project" })).getByRole("option", { name: "orbyn-engineering-app" }));
    await waitFor(() => expect(window.location.hash).toBe("#/crew/activity?filter=reviewer&view=dashboard&project=p-app"));

    act(() => {
      window.location.hash = "#/crew/activity?filter=reviewer&view=digest&project=p-app";
      window.dispatchEvent(new HashChangeEvent("hashchange"));
    });
    expect(await screen.findByRole("region", { name: "Return briefing record" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Back to Activity" }));
    await waitFor(() => expect(window.location.hash).toBe("#/crew/activity?project=p-app"));
    view.unmount();
  });
});
