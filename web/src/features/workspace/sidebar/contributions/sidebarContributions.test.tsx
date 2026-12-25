import { act, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import type { ContributionEntry } from "../../../../product/contributions/registry";
import { useConnection } from "../../../../product/state/connection";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { CommandPalette } from "../../palette/CommandPalette";
import { PALETTE_COMMAND_CONTRIBUTIONS, resolvePaletteCommandContributions } from "../../palette/contributions/paletteCommandContributions";
import { SidebarCrewLink, SIDEBAR_WORK_CONTRIBUTIONS, SidebarWorkLinks, type SidebarWorkContributionProps } from "./sidebarWorkContributions";

let mock: MockApi;
let pendingFetches = 0;

const waitSettled = async () => {
  await waitFor(() => expect(pendingFetches).toBe(0));
  await act(async () => { await Promise.resolve(); await Promise.resolve(); });
};

beforeEach(() => {
  mock = installMockFetch();
  pendingFetches = 0;
  const inner = globalThis.fetch;
  vi.stubGlobal("fetch", (...args: Parameters<typeof fetch>) => {
    pendingFetches += 1;
    return inner(...args).finally(() => { pendingFetches -= 1; });
  });
  useConnection.setState({ crewPreview: false, remote: false });
  useWorkspace.setState({ projects: { data: [], error: null, loading: false }, threads: {} });
});

afterEach(() => { vi.restoreAllMocks(); });

describe("sidebar work & palette contributions", () => {
  it("isolates a throwing sidebar contribution and recovers when route changes", async () => {
    vi.spyOn(console, "error").mockImplementation(() => {});
    const entries: ContributionEntry<SidebarWorkContributionProps>[] = [
      ...SIDEBAR_WORK_CONTRIBUTIONS,
      { id: "work.flaky", order: 25, render: ({ route }) => { if (route.name === "pulls") throw new Error("row failed"); return <span>recovered-row</span>; } },
    ];
    const view = render(<div className="sidebar-ws-list"><SidebarWorkLinks route={{ name: "pulls" }} entries={entries} /></div>);
    await waitSettled();
    expect(screen.getByRole("link", { name: /^Reviews/ })).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("link", { name: "Scheduled" })).toBeVisible();
    expect(screen.queryByText("recovered-row")).toBeNull();
    view.rerender(<div className="sidebar-ws-list"><SidebarWorkLinks route={{ name: "tasks" }} entries={entries} /></div>);
    await waitSettled();
    expect(screen.getByText("recovered-row")).toBeVisible();
  });

  it("renders settled sidebar rows including PullsCount, IssuesNav, and crewPreview", async () => {
    mock.reset("pulls");
    useConnection.setState({ crewPreview: true, remote: false });
    const route = { name: "crew", tab: "activity" } as const;
    const contrib = render(
      <>
        <SidebarCrewLink route={route} />
        <div className="sidebar-ws-list">
          <SidebarWorkLinks route={route} />
        </div>
      </>,
    );
    await waitFor(() => expect(screen.getByRole("link", { name: /^Reviews/ }).querySelector(".nav-count")).toHaveTextContent(/^1$/));
    await waitSettled();
    expect(screen.getByRole("link", { name: "Activity" })).toHaveAttribute("aria-current", "page");
    expect(SIDEBAR_WORK_CONTRIBUTIONS.some((entry) => entry.id === "work.crew")).toBe(false);
    // No two adjacent sidebar links share #/crew/team.
    const crewTeamLinks = contrib.container.querySelectorAll('a[href^="#/crew/team"]');
    expect(crewTeamLinks).toHaveLength(1);
    contrib.unmount();

    // Gate routes must NOT highlight Crew › Activity.
    const gateView = render(<SidebarCrewLink route={{ name: "gate" }} />);
    expect(screen.queryByRole("link", { name: "Activity" })).toBeNull();
    expect(screen.getByRole("link", { name: "Crew" })).not.toHaveAttribute("aria-current", "page");
    gateView.unmount();
  });

  it("resolves palette optional contributions in deterministic order and preserves core entries", async () => {
    const resolved = resolvePaletteCommandContributions({ crewPreview: true }, [...PALETTE_COMMAND_CONTRIBUTIONS].reverse());
    expect(resolved.commands.map((c) => c.key)).toEqual(["plugins", "usage", "tasks", "skills", "memory", "reviews", "issues", "gate", "inspect", "security-review"]);
    expect(resolved.crew.map((c) => c.key)).toEqual(["crew:team", "crew:activity", "crew:reviewer-ledger", "crew:inbox", "crew:setup"]);
    expect(resolvePaletteCommandContributions({ crewPreview: false }, []).commands).toEqual([]);

    const readLabels = async () => {
      const dialog = await screen.findByRole("dialog");
      await waitSettled();
      const list = dialog.querySelector<HTMLElement>("#palette-list")!;
      for (const core of ["Toggle theme", "New chat", "New chat in...", "Add project"]) {
        expect(within(list).getByRole("option", { name: core })).toBeVisible();
      }
      return [...list.querySelectorAll("button")].map((b) => b.textContent);
    };
    render(<CommandPalette start="root" onClose={() => undefined} />);
    await readLabels();
  });

  it("adds Usage, Skills, Memory and Security review to Work after Plugins in order and marks the current route", async () => {
    const cases = [
      ["Usage", { name: "usage" }, "#/usage"],
      ["Skills", { name: "skills" }, "#/skills"],
      ["Memory", { name: "memory" }, "#/memory"],
      ["Security review", { name: "security-review" }, "#/security-review"],
    ] as const;
    for (const [label, route, href] of cases) {
      const view = render(<div className="sidebar-ws-list"><SidebarWorkLinks route={route} /></div>);
      await waitSettled();
      const labels = [...view.container.querySelectorAll("a.nav-row .nav-row-label")].map((node) => node.textContent);
      expect(labels.slice(-4)).toEqual(["Usage", "Skills", "Memory", "Security review"]);
      const link = screen.getByRole("link", { name: label });
      expect(link).toHaveAttribute("href", href);
      expect(link).toHaveAttribute("aria-current", "page");
      view.unmount();
    }
  });
});
