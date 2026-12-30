import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Project } from "../../../../api/types";
import type { AutopilotAreas } from "../../../../generated/AutopilotAreas";
import type { AutopilotTrust } from "../../../../generated/AutopilotTrust";
import { useConnection } from "../../../../product/state/connection";
import { useWorkspace } from "../../../../product/state/workspace";
import { CrewHome } from "../../home/CrewHome";
import { LiveDashboard } from "../LiveDashboard";
import { setDashboardClient } from "../contract";

const app = { id: "p-app", name: "orbyn-engineering", trusted: true, is_git: true, path: "/fixture/app" } as Project;
const planner = { id: "p-planner", name: "orbyn-planner", trusted: true, is_git: true, path: "/fixture/planner" } as Project;
const notes = { id: "p-notes", name: "plain-folder", trusted: true, is_git: false, path: "/fixture/notes" } as Project;

const rate = (merges: number, reverts: number) => ({ merges, reverts, revert_permille: merges ? Math.round((reverts / merges) * 1000) : 0, counts: merges >= 10 });
const trust = (over: Partial<AutopilotTrust> = {}): AutopilotTrust => ({
  window_days: 60, min_sample: 10, high_revert_permille: 150, total: rate(38, 2),
  areas: [{ name: "web/auth", rate: rate(15, 2) }, { name: "docs/guides", rate: rate(14, 0) }],
  engines: [{ name: "claude", rate: rate(21, 1) }, { name: "codex", rate: rate(12, 1) }],
  autonomy_by_area: true, truncated: false, ...over,
});
const areas: AutopilotAreas = { project: "p-app", ceiling: "full", as_of: 1_762_500_000, enforced: true, total: 0, rows: [] };
const historyFor = (project: string, days: number, merges: number, unaided: number, reverted: number) => ({
  project,
  days,
  as_of: 1_762_500_000,
  min_rate_sample: 10,
  min_median_sample: 5,
  merges,
  unaided,
  reverted,
  reverted_auto: reverted,
  reverted_by_person: 0,
  cycle: { median_s: 2400, p90_s: 7200 },
  weeks: [],
  engines: [],
  areas: [],
  reverts: [],
  recent: [],
  truncated: false,
});

type Answer = { status: number; body?: unknown };
let answers: {
  catalog: Project[];
  trust: Answer;
  dashboard?: (days: number, project: string) => Answer;
};

const sent = () => vi.mocked(fetch).mock.calls.map(([url, init]) => `${init?.method ?? "GET"} ${String(url)}`);
const metricRequests = () =>
  sent().filter(
    (call) =>
      call.includes("/api/crew/dashboard") ||
      call.includes("/api/crew/trust") ||
      call.includes("/api/crew/autopilot/areas"),
  );
const setCatalog = (catalog: Project[]) => {
  answers.catalog = catalog;
  useWorkspace.setState({ projects: { data: catalog, loading: false, error: null } });
};
const tile = (label: string) => document.querySelector<HTMLElement>(`[data-tile="${label}"]`)!;

beforeEach(() => {
  window.localStorage.clear();
  window.location.hash = "";
  setDashboardClient(null);
  useConnection.setState({ crewPreview: true });
  answers = { catalog: [app, planner, notes], trust: { status: 200, body: trust() } };
  useWorkspace.setState({ projects: { data: answers.catalog, loading: false, error: null } });
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string) => {
      const url = String(input);
      const query = new URL(url, "http://x").searchParams;
      const project = query.get("project") ?? "";
      const days = Number(query.get("days") ?? 60);
      const answer: Answer = url.startsWith("/api/projects") ? { status: 200, body: answers.catalog }
        : url.includes("/api/crew/preview") ? { status: 200, body: { enabled: true } }
        : url.includes("/api/crew/dashboard/projects") ? { status: 404 }
        : url.includes("/api/crew/dashboard") ? (answers.dashboard ? answers.dashboard(days, project) : { status: 404 })
        : url.includes("/api/crew/trust") ? answers.trust
        : url.includes("/api/crew/autopilot/areas/history") ? { status: 200, body: { project, area: "", events: [], truncated: false } }
        : url.includes("/api/crew/autopilot/areas") ? { status: 200, body: areas }
        : url.includes("/api/crew/autopilot/thresholds") ? { status: 200, body: { window_days: 14, min_merges: 5, trip_reverts: 2, recovery_days: 7, recovery_merges: 5, proposed: true } }
        : { status: 404 };
      return new Response(answer.body === undefined ? null : JSON.stringify(answer.body), { status: answer.status });
    }),
  );
});

describe("UX-615: dashboard project scope and non-Git folders", () => {
  it("mixed catalog: requesting a plain non-Git folder shows an empty state and never reads or displays any Git project's metrics", async () => {
    window.localStorage.setItem("orbyn.crew-dashboard", JSON.stringify({ project: "p-app", days: 60 }));
    answers.dashboard = (days, project) => ({
      status: 200,
      body: historyFor(project, days, 38, 27, 2),
    });

    const first = render(<LiveDashboard wanted="p-notes" />);
    expect(await screen.findByText("Dashboard needs a Git repository")).toBeInTheDocument();
    expect(screen.getByText("plain-folder is a plain folder, so there are no Git metrics to show.")).toBeInTheDocument();
    expect(screen.queryByTestId("dashboard-tiles")).toBeNull();
    expect(screen.queryByText("71%")).toBeNull();
    expect(metricRequests()).toEqual([]);
    first.unmount();

    // Even when remembered selection is All projects, a requested non-Git folder still fetches nothing.
    window.localStorage.setItem("orbyn.crew-dashboard", JSON.stringify({ project: "*", days: 60 }));
    const { rerender } = render(<LiveDashboard wanted="p-notes" />);
    expect(await screen.findByText("Dashboard needs a Git repository")).toBeInTheDocument();
    expect(metricRequests()).toEqual([]);

    // Switching from p-app -> p-notes -> p-planner -> * keeps requests and metrics strictly scoped.
    vi.mocked(fetch).mockClear();
    answers.dashboard = (days, project) => ({
      status: 200,
      body: project === "p-planner" ? historyFor(project, days, 20, 10, 1) : historyFor(project, days, 38, 27, 2),
    });
    rerender(<LiveDashboard wanted="p-app" />);
    await waitFor(() => expect(tile("Autonomy")).toHaveTextContent("71%"));

    vi.mocked(fetch).mockClear();
    rerender(<LiveDashboard wanted="p-notes" />);
    expect(await screen.findByText("Dashboard needs a Git repository")).toBeInTheDocument();
    expect(screen.queryByTestId("dashboard-tiles")).toBeNull();
    expect(screen.queryByText("71%")).toBeNull();
    expect(metricRequests()).toEqual([]);

    vi.mocked(fetch).mockClear();
    rerender(<LiveDashboard wanted="p-planner" />);
    await waitFor(() => expect(tile("Autonomy")).toHaveTextContent("50%"));
    expect(sent()).toContain(`GET /api/crew/dashboard?project=p-planner&days=60&utc_offset_minutes=${-new Date().getTimezoneOffset()}`);
    expect(sent().some((call) => call.includes("project=p-app"))).toBe(false);
    expect(sent().some((call) => call.includes("project=p-notes"))).toBe(false);

    vi.mocked(fetch).mockClear();
    rerender(<LiveDashboard wanted="*" />);
    const table = await screen.findByTestId("all-projects");
    expect(table).toHaveTextContent("orbyn-engineering");
    expect(table).toHaveTextContent("orbyn-planner");
    expect(table).not.toHaveTextContent("plain-folder");
    expect(sent().filter((call) => call.includes("/api/crew/dashboard?"))).toEqual([
      `GET /api/crew/dashboard?project=p-app&days=60&utc_offset_minutes=${-new Date().getTimezoneOffset()}`,
      `GET /api/crew/dashboard?project=p-planner&days=60&utc_offset_minutes=${-new Date().getTimezoneOffset()}`,
    ]);
  });

  it("mixed catalog compact mode: never falls back to a Git project when a plain folder is requested", async () => {
    render(<LiveDashboard compact wanted="p-notes" />);
    expect(await screen.findByText("Dashboard needs a Git repository")).toBeInTheDocument();
    expect(screen.queryByTestId("dashboard-tiles")).toBeNull();
    expect(metricRequests()).toEqual([]);
  });

  it("standalone default: preserves fallback to remembered or first Git project when no project is specified", async () => {
    window.localStorage.setItem("orbyn.crew-dashboard", JSON.stringify({ project: "p-notes", days: 60 }));
    const first = render(<LiveDashboard />);
    await waitFor(() => expect(sent()).toContain("GET /api/crew/trust?project=p-app"));
    first.unmount();

    vi.mocked(fetch).mockClear();
    window.localStorage.setItem("orbyn.crew-dashboard", JSON.stringify({ project: "p-planner", days: 60 }));
    render(<LiveDashboard />);
    await waitFor(() => expect(sent()).toContain("GET /api/crew/trust?project=p-planner"));
  });

  it("git-only catalog: reads requested project, standalone default, and All projects", async () => {
    setCatalog([app, planner]);
    const { rerender } = render(<LiveDashboard />);
    await waitFor(() => expect(sent()).toContain("GET /api/crew/trust?project=p-app"));

    vi.mocked(fetch).mockClear();
    rerender(<LiveDashboard wanted="p-planner" />);
    await waitFor(() => expect(sent()).toContain("GET /api/crew/trust?project=p-planner"));

    vi.mocked(fetch).mockClear();
    rerender(<LiveDashboard wanted="*" />);
    await screen.findByTestId("all-projects");
    expect(sent().filter((call) => call.startsWith("GET /api/crew/trust?project="))).toEqual([
      "GET /api/crew/trust?project=p-app",
      "GET /api/crew/trust?project=p-planner",
    ]);
  });

  it("plain-only catalog: shows No project to show for default, plain selection, and All projects without metric fetches", async () => {
    setCatalog([notes]);
    for (const wanted of [undefined, "p-notes", "*"] as const) {
      vi.mocked(fetch).mockClear();
      const { unmount } = render(<LiveDashboard wanted={wanted} />);
      expect(await screen.findByText("No project to show")).toBeInTheDocument();
      expect(screen.queryByTestId("dashboard-tiles")).toBeNull();
      expect(screen.queryByTestId("all-projects")).toBeNull();
      expect(metricRequests()).toEqual([]);
      unmount();
    }
  });

  it("empty catalog: shows No project to show for default and All projects without metric fetches", async () => {
    setCatalog([]);
    for (const wanted of [undefined, "*"] as const) {
      vi.mocked(fetch).mockClear();
      const { unmount } = render(<LiveDashboard wanted={wanted} />);
      expect(await screen.findByText("No project to show")).toBeInTheDocument();
      expect(screen.queryByTestId("dashboard-tiles")).toBeNull();
      expect(screen.queryByTestId("all-projects")).toBeNull();
      expect(metricRequests()).toEqual([]);
      unmount();
    }
  });

  it("CrewHome integration: pointer switch, keyboard switch, reload, and All projects never attribute Git metrics to a selected plain folder", async () => {
    const user = userEvent.setup();
    setCatalog([app, notes]);
    answers.dashboard = (days, project) => ({
      status: 200,
      body: historyFor(project, days, 38, 27, 2),
    });

    const view = render(<CrewHome initialTab="activity" initialView="dashboard" />);
    const picker = () => screen.getByRole("button", { name: "Project" });
    expect(picker()).toHaveTextContent("orbyn-engineering");
    await waitFor(() => expect(tile("Autonomy")).toHaveTextContent("71%"));

    // Pointer switch to plain-folder
    vi.mocked(fetch).mockClear();
    await user.click(picker());
    await user.click(within(screen.getByRole("listbox", { name: "Project" })).getByRole("option", { name: "plain-folder" }));
    expect(picker()).toHaveTextContent("plain-folder");
    expect(window.location.hash).toBe("#/crew/activity?view=dashboard&project=p-notes");
    expect(await screen.findByText("Dashboard needs a Git repository")).toBeInTheDocument();
    expect(screen.queryByText("71%")).toBeNull();
    expect(metricRequests()).toEqual([]);

    // Simulated reload at #/crew/activity?view=dashboard&project=p-notes while localStorage still holds p-app
    view.unmount();
    window.localStorage.setItem("orbyn.crew-dashboard", JSON.stringify({ project: "p-app", days: 60 }));
    vi.mocked(fetch).mockClear();
    render(<CrewHome initialTab="activity" initialView="dashboard" initialProjectId="p-notes" />);
    expect(picker()).toHaveTextContent("plain-folder");
    expect(await screen.findByText("Dashboard needs a Git repository")).toBeInTheDocument();
    expect(screen.queryByText("71%")).toBeNull();
    expect(metricRequests()).toEqual([]);

    // Keyboard switch to All projects, then back to plain-folder via keyboard
    picker().focus();
    await user.keyboard("{ArrowDown}{Home}{Enter}");
    expect(picker()).toHaveTextContent("All projects");
    const table = await screen.findByTestId("all-projects");
    expect(table).toHaveTextContent("orbyn-engineering");
    expect(table).not.toHaveTextContent("plain-folder");
    expect(sent().filter((call) => call.includes("/api/crew/dashboard?"))).toEqual([
      `GET /api/crew/dashboard?project=p-app&days=60&utc_offset_minutes=${-new Date().getTimezoneOffset()}`,
    ]);

    vi.mocked(fetch).mockClear();
    picker().focus();
    await user.keyboard("{ArrowDown}{End}{Enter}");
    expect(picker()).toHaveTextContent("plain-folder");
    expect(await screen.findByText("Dashboard needs a Git repository")).toBeInTheDocument();
    expect(screen.queryByTestId("all-projects")).toBeNull();
    expect(metricRequests()).toEqual([]);
  });
});
