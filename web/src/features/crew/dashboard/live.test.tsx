import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Project } from "../../../api/types";
import type { AutopilotAreas } from "../../../generated/AutopilotAreas";
import type { AutopilotTrust } from "../../../generated/AutopilotTrust";
import { useWorkspace } from "../../../product/state/workspace";
import { ReviewTab } from "../autopilot/review/ReviewTab";
import { Dashboard } from "./Dashboard";
import { LiveDashboard } from "./LiveDashboard";
import { dashboardClient, setDashboardClient } from "./contract";

const app = { id: "p-app", name: "orbyn-engineering", trusted: true, is_git: true, path: "/fixture/app" } as Project;
const planner = { id: "p-planner", name: "orbyn-planner", trusted: true, is_git: true, path: "/fixture/planner" } as Project;
const notes = { id: "p-notes", name: "plain-folder", trusted: true, is_git: false, path: "/fixture/notes" } as Project;

const rate = (merges: number, reverts: number) => ({ merges, reverts, revert_permille: merges ? Math.round((reverts / merges) * 1000) : 0, counts: merges >= 10 });
const trust = (over: Partial<AutopilotTrust> = {}): AutopilotTrust => ({
  window_days: 60, min_sample: 10, high_revert_permille: 150, total: rate(38, 2),
  areas: [{ name: "web/auth", rate: rate(15, 2) }, { name: "docs/guides", rate: rate(14, 0) }],
  engines: [{ name: "claude", rate: rate(21, 1) }, { name: "codex", rate: rate(12, 1) }, { name: "opencode", rate: rate(5, 0) }],
  autonomy_by_area: true, truncated: false, ...over,
});
const areas: AutopilotAreas = { project: "p-app", ceiling: "full", as_of: 1_762_500_000, enforced: true, total: 0, rows: [] };

type Answer = { status: number; body?: unknown } | "never";
let answers: {
  preview: Answer;
  trust: Answer;
  trustBy: Record<string, Answer>;
  dashboard?: Answer | ((days: number) => Answer);
  projects?: Answer | ((days: number) => Answer);
};
const sent = () => vi.mocked(fetch).mock.calls.map(([url, init]) => `${init?.method ?? "GET"} ${String(url)}`);
const tile = (label: string) => document.querySelector<HTMLElement>(`[data-tile="${label}"]`)!;

beforeEach(() => {
  window.localStorage.clear();
  window.location.hash = "";
  setDashboardClient(null);
  answers = { preview: { status: 200, body: { enabled: true } }, trust: { status: 200, body: trust() }, trustBy: {} };
  useWorkspace.setState({ projects: { data: [app, planner, notes], loading: false, error: null } });
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string) => {
      const url = String(input);
      const query = new URL(url, "http://x").searchParams;
      const project = query.get("project") ?? "";
      const days = Number(query.get("days") ?? 60);
      const answer: Answer = url.startsWith("/api/projects") ? { status: 200, body: [app, planner, notes] }
        : url.includes("/api/crew/preview") ? answers.preview
        : url.includes("/api/crew/dashboard/projects") ? (typeof answers.projects === "function" ? answers.projects(days) : answers.projects ?? { status: 404 })
        : url.includes("/api/crew/dashboard") ? (typeof answers.dashboard === "function" ? answers.dashboard(days) : answers.dashboard ?? { status: 404 })
        : url.includes("/api/crew/trust") ? (answers.trustBy[project] ?? answers.trust)
        : url.includes("/api/crew/autopilot/areas/history") ? { status: 200, body: { project, area: "", events: [], truncated: false } }
        : url.includes("/api/crew/autopilot/areas") ? { status: 200, body: areas }
        : url.includes("/api/crew/autopilot/thresholds") ? { status: 200, body: { window_days: 14, min_merges: 5, trip_reverts: 2, recovery_days: 7, recovery_merges: 5, proposed: true } }
        : { status: 404 };
      if (answer === "never") return new Promise<Response>(() => undefined);
      return new Response(answer.body === undefined ? null : JSON.stringify(answer.body), { status: answer.status });
    }),
  );
});

describe("the production client", () => {
  it("asks for the history read with the period and the person's offset, and falls back to the trust record on a 404", async () => {
    expect(dashboardClient().history).not.toBeNull();
    expect(dashboardClient().projectCounts).not.toBeNull();
    render(<LiveDashboard />);
    await screen.findByText("5%");
    const asked = sent().filter((call) => call.includes("/api/crew/dashboard"));
    expect(asked).toHaveLength(1);
    expect(asked[0]).toMatch(/^GET \/api\/crew\/dashboard\?project=p-app&days=60&utc_offset_minutes=-?\d+$/);
  });
});

describe("the project menu's counts", () => {
  const servedHistory = (days: number) => ({
    project: "p-app", days, as_of: 1_762_500_000, min_rate_sample: 10, min_median_sample: 5,
    merges: 38, unaided: 30, reverted: 2, reverted_auto: 1, reverted_by_person: 1,
    cycle: null, weeks: [], engines: [], areas: [], reverts: [], recent: [], truncated: false,
  });

  it("asks for the counts only when the menu opens, with the page's period, and draws them", async () => {
    const user = userEvent.setup();
    answers.projects = { status: 200, body: { days: 60, as_of: 1_762_500_000, projects: [{ project: "p-app", merges: 38 }, { project: "p-planner", merges: 0 }], truncated: false } };
    render(<LiveDashboard />);
    await screen.findByText("5%");
    expect(sent().filter((call) => call.includes("/api/crew/dashboard/projects"))).toHaveLength(0);
    await user.click(screen.getByRole("button", { name: /Project:/ }));
    await waitFor(() => expect(sent()).toContain("GET /api/crew/dashboard/projects?days=60"));
    const menu = screen.getByRole("menu", { name: "Project" });
    expect(await within(menu).findByRole("menuitemradio", { name: "orbyn-engineering, 38 merges" })).toBeInTheDocument();
    expect(within(menu).getByRole("menuitemradio", { name: "orbyn-planner, 0 merges" })).toBeInTheDocument();
  });

  it.each([404, 500])("draws no count and no error when the counts read answers %i", async (status) => {
    const user = userEvent.setup();
    answers.projects = { status };
    render(<LiveDashboard />);
    await screen.findByText("5%");
    await user.click(screen.getByRole("button", { name: /Project:/ }));
    await waitFor(() => expect(sent()).toContain("GET /api/crew/dashboard/projects?days=60"));
    const menu = screen.getByRole("menu", { name: "Project" });
    // Real wait: the failed read settles after the request is recorded, and nothing may appear later.
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(within(menu).getAllByRole("menuitemradio").map((item) => item.textContent)).toEqual(["orbyn-engineering", "orbyn-planner", "All projects"]);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("reads the counts again for the period picked, and asks once for each period", async () => {
    const user = userEvent.setup();
    answers.dashboard = (days) => ({ status: 200, body: servedHistory(days) });
    answers.projects = (days) => ({ status: 200, body: { days, as_of: 1_762_500_000, projects: [{ project: "p-app", merges: days === 30 ? 20 : 38 }], truncated: false } });
    render(<LiveDashboard />);
    await waitFor(() => expect(tile("Autonomy")).toHaveTextContent("79%"));
    await user.click(screen.getByRole("button", { name: /Project:/ }));
    await waitFor(() => expect(sent()).toContain("GET /api/crew/dashboard/projects?days=60"));
    expect(await within(screen.getByRole("menu")).findByRole("menuitemradio", { name: "orbyn-engineering, 38 merges" })).toBeInTheDocument();
    await user.click(screen.getByRole("radio", { name: "30 days" }));
    await user.keyboard("{Escape}");
    await user.click(screen.getByRole("button", { name: /Project:/ }));
    await waitFor(() => expect(sent()).toContain("GET /api/crew/dashboard/projects?days=30"));
    expect(await within(screen.getByRole("menu")).findByRole("menuitemradio", { name: "orbyn-engineering, 20 merges" })).toBeInTheDocument();
    expect(sent().filter((call) => call === "GET /api/crew/dashboard/projects?days=60")).toHaveLength(1);
  });
});

describe("Settings › Crew › Dashboard on the real reads", () => {
  it("draws the revert rate from the trust record and Planned for what no read holds, with no zeros in their place", async () => {
    render(<LiveDashboard />);
    await screen.findByText("5%");
    expect(sent()).toContain("GET /api/crew/trust?project=p-app");
    expect(tile("Revert rate")).toHaveTextContent("2 of 38 merges reverted");
    expect(tile("Revert rate")).toHaveTextContent("38 merges · last 60 days");
    for (const label of ["Autonomy", "Cycle time", "Cost"]) {
      expect(tile(label)).toHaveTextContent("Planned");
      expect(tile(label).textContent).not.toMatch(/\b0\b|0%/);
    }
    expect(tile("Autonomy")).toHaveTextContent("—");
    expect(tile("Cost")).toHaveTextContent("each in its own unit, never added up");
    // No bars are drawn from a series the service does not have.
    expect(screen.queryAllByRole("img", { name: /Merges per week/ })).toHaveLength(0);
    expect(screen.getByRole("heading", { name: /Over time/ })).toHaveTextContent("Planned");
    expect(screen.queryByText("Sample data")).toBeNull();
  });

  it("lists merges and reverts by engine and by area, with a rate only from the minimum sample, and no cost figure", async () => {
    render(<LiveDashboard />);
    await screen.findByText("5%");
    const text = document.body.textContent ?? "";
    expect(text).toContain("claude");
    expect(text).toContain("1 of 21");
    expect(text).toContain("reverted · 5%");
    expect(text).toContain("0 of 5");
    expect(text).toContain("too few for a rate");
    expect(text).toContain("web/auth");
    expect(text).toContain("2 of 15");
    expect(text).toContain("reverted · 13%");
    expect(text).not.toMatch(/\d+(\.\d+)?[kM]? tokens/);
    expect(text).toContain("Autonomy is Planned");
  });

  it("reads one window: it is the period drawn as chosen, and the others are disabled and Planned", async () => {
    render(<LiveDashboard />);
    await screen.findByText("5%");
    const group = screen.getByRole("radiogroup", { name: "Period" });
    expect(within(group).getByRole("radio", { name: "60 days" })).toHaveAttribute("aria-checked", "true");
    for (const name of ["30 days", "90 days"]) {
      const radio = within(group).getByRole("radio", { name });
      await waitFor(() => expect(radio).toBeDisabled());
      expect(radio).toHaveAttribute("aria-description", expect.stringContaining("Planned"));
    }
  });

  it("draws the served history read: autonomy and cycle time from the service, and the other periods choosable", async () => {
    const week = { start: 1_761_523_200, merges: 12, unaided: 9, reverted: 1 };
    answers.dashboard = {
      status: 200,
      body: {
        project: "p-app", days: 60, as_of: 1_762_500_000, min_rate_sample: 10, min_median_sample: 5, merges: 38, unaided: 30, reverted: 2, reverted_auto: 1, reverted_by_person: 1,
        cycle: { median_s: 5400, p90_s: 20000 }, weeks: [week],
        engines: [{ name: "claude", merges: 21, unaided: 18, reverted: 1, cost: { unit: "tokens", amount: 6_100_000 } }, { name: "codex", merges: 17, unaided: 12, reverted: 1 }],
        areas: [{ name: "web/auth", merges: 15, unaided: 10, reverted: 2 }], reverts: [{ title: "Revert login", at: 1_762_400_000, by: "person" }], recent: [], truncated: false,
      },
    };
    render(<LiveDashboard />);
    await waitFor(() => expect(tile("Autonomy")).not.toHaveTextContent("Planned"));
    expect(tile("Autonomy")).toHaveTextContent("79%");
    expect(tile("Cycle time")).not.toHaveTextContent("Planned");
    const group = screen.getByRole("radiogroup", { name: "Period" });
    expect(within(group).getByRole("radio", { name: "30 days" })).not.toBeDisabled();
  });

  it("takes the window the service reports, whatever it is", async () => {
    answers.trust = { status: 200, body: trust({ window_days: 45 }) };
    render(<LiveDashboard />);
    await screen.findByText("5%");
    expect(tile("Revert rate")).toHaveTextContent("38 merges · last 45 days");
    await waitFor(() => expect(within(screen.getByRole("radiogroup", { name: "Period" })).getAllByRole("radio").every((radio) => radio.getAttribute("aria-checked") === "false")).toBe(true));
  });

  it("shows the merges and no rate for a repository with fewer than 10 merges", async () => {
    answers.trust = { status: 200, body: trust({ total: rate(5, 0), areas: [], engines: [{ name: "claude", rate: rate(5, 0) }] }) };
    render(<LiveDashboard />);
    await screen.findByText(/This repo has 5 merges in the last 60 days/);
    expect(tile("Revert rate")).toHaveTextContent("0 of 5");
    expect(tile("Revert rate")).toHaveTextContent("too few for a rate");
    expect(tile("Revert rate").textContent).not.toContain("%");
  });

  it("says so, with no zero, when there are no merges", async () => {
    answers.trust = { status: 200, body: trust({ total: rate(0, 0), areas: [], engines: [] }) };
    render(<LiveDashboard />);
    expect(await screen.findByText("No merges yet")).toBeInTheDocument();
    expect(screen.queryByTestId("dashboard-tiles")).toBeNull();
  });

  it("draws only git projects, reads the one named in the address, and falls back to the first when it is not listed", async () => {
    const user = userEvent.setup();
    const { unmount } = render(<LiveDashboard wanted="p-planner" />);
    await waitFor(() => expect(sent()).toContain("GET /api/crew/trust?project=p-planner"));
    await user.click(screen.getByRole("button", { name: /Project:/ }));
    expect(within(screen.getByRole("menu")).getAllByRole("menuitemradio").map((item) => item.textContent)).toEqual(["orbyn-engineering", "orbyn-planner", "All projects"]);
    unmount();
    vi.mocked(fetch).mockClear();
    render(<LiveDashboard wanted="p-notes" />);
    await waitFor(() => expect(sent()).toContain("GET /api/crew/trust?project=p-app"));
  });

  it("reads each project once for All projects, says which one could not be read, and never totals cost across engines", async () => {
    answers.trustBy["p-planner"] = { status: 500, body: { code: "boom", message: "The record is damaged." } };
    window.localStorage.setItem("orbyn.crew-dashboard", JSON.stringify({ project: "*", days: 60 }));
    render(<LiveDashboard />);
    const table = await screen.findByTestId("all-projects");
    expect(table).toHaveTextContent("orbyn-engineering");
    expect(table).toHaveTextContent("5%2 of 38");
    expect(table).toHaveTextContent("Couldn’t readThe record is damaged.");
    expect(sent().filter((call) => call.startsWith("GET /api/crew/trust?project="))).toEqual(["GET /api/crew/trust?project=p-app", "GET /api/crew/trust?project=p-planner"]);
    expect(document.body.textContent).toContain("Cost per engine");
    expect(document.body.textContent).not.toMatch(/\d tokens/);
  });

  it("says it plainly when the trust record can't be read, and a retry reads again", async () => {
    const user = userEvent.setup();
    answers.trust = { status: 500, body: { code: "boom", message: "The store is busy." } };
    render(<LiveDashboard />);
    expect(await screen.findByText("Couldn’t read the run history on this device. Nothing was changed.")).toBeInTheDocument();
    expect(screen.getAllByText("Not shown while the history can’t be read")).toHaveLength(4);
    answers.trust = { status: 200, body: trust() };
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("5%")).toBeInTheDocument();
    expect(sent().filter((call) => call.startsWith("GET /api/crew/trust?project=p-app"))).toHaveLength(2);
  });

  it("draws nothing and reads no Crew route while Crew Preview is off", async () => {
    answers.preview = { status: 404, body: { code: "not_found", message: "Not found" } };
    const { container } = render(<LiveDashboard />);
    await waitFor(() => expect(sent()).toContain("GET /api/crew/preview"));
    // Real wait: asserts that nothing more happens after a pause; there is no event to wait for.
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(container).toBeEmptyDOMElement();
    expect(sent().filter((call) => call.includes("/api/crew/trust"))).toHaveLength(0);
  });

  it("sends no write, ever", async () => {
    const user = userEvent.setup();
    render(<LiveDashboard />);
    await screen.findByText("5%");
    await user.click(screen.getByRole("button", { name: /Project:/ }));
    await user.click(screen.getByRole("menuitemradio", { name: "All projects" }));
    await screen.findByTestId("all-projects");
    expect(sent().filter((call) => !call.startsWith("GET "))).toEqual([]);
  });
});

describe("the dashboard in the Review tab", () => {
  it("draws the Dashboard sub-view the designs put inside the tab, for the project the address names", async () => {
    window.location.hash = "#/crew/review/dashboard?repo=p-planner";
    render(<ReviewTab />);
    const row = await screen.findByRole("navigation", { name: "Review views" });
    expect(within(row).getAllByRole("link").map((link) => link.textContent)).toEqual(["Review queue", "Merge queue", "Digest", "Dashboard"]);
    expect(within(row).getByRole("link", { name: "Dashboard" })).toHaveAttribute("aria-current", "page");
    expect(within(row).getByRole("link", { name: "Review queue" })).not.toHaveAttribute("aria-current");
    // The link to the view already open keeps the project, or choosing it would drop the address's project and remount the page.
    expect(within(row).getByRole("link", { name: "Dashboard" })).toHaveAttribute("href", "#/crew/review/dashboard?repo=p-planner");
    await waitFor(() => expect(sent()).toContain("GET /api/crew/trust?project=p-planner"));
    expect(await screen.findByRole("heading", { name: "Dashboard" })).toBeInTheDocument();
  });

  it("opens on the Review queue, with the Dashboard one link away", async () => {
    window.location.hash = "#/crew/review";
    render(<ReviewTab />);
    const row = await screen.findByRole("navigation", { name: "Review views" });
    expect(within(row).getByRole("link", { name: "Review queue" })).toHaveAttribute("aria-current", "page");
    expect(within(row).getByRole("link", { name: "Dashboard" })).toHaveAttribute("href", "#/crew/review/dashboard");
  });

  it("follows the address's project when it changes under the open Dashboard", async () => {
    window.location.hash = "#/crew/review/dashboard?repo=p-app";
    render(<ReviewTab />);
    await waitFor(() => expect(sent()).toContain("GET /api/crew/trust?project=p-app"));
    // The page reads `wanted` once, in its selection's initializer, so the address's project has to remount it: without that,
    // p-app's figures stay up while the address names p-planner.
    window.location.hash = "#/crew/review/dashboard?repo=p-planner";
    act(() => { window.dispatchEvent(new HashChangeEvent("hashchange")); });
    await waitFor(() => expect(sent()).toContain("GET /api/crew/trust?project=p-planner"));
  });

  it("still opens the Dashboard, in the Review tab, from the Settings address it used to live at", async () => {
    window.location.hash = "#/settings/crew/dashboard?repo=p-planner";
    render(<ReviewTab />);
    await waitFor(() => expect(sent()).toContain("GET /api/crew/trust?project=p-planner"));
    expect(await screen.findByRole("heading", { name: "Dashboard" })).toBeInTheDocument();
  });

  it("syncs project and days with the URL and localStorage when changed in the UI without losing focus", async () => {
    const user = userEvent.setup();
    answers.dashboard = (days) => ({
      status: 200,
      body: {
        project: "p-app", days, as_of: 1_762_500_000, min_rate_sample: 10, min_median_sample: 5,
        merges: 38, unaided: 30, reverted: 2, reverted_auto: 1, reverted_by_person: 1,
        cycle: null, weeks: [], engines: [], areas: [], reverts: [], recent: [], truncated: false,
      },
    });
    window.location.hash = "#/crew/review/dashboard?repo=p-app&days=60";
    render(<ReviewTab />);
    await waitFor(() => expect(sent()).toContain("GET /api/crew/dashboard?project=p-app&days=60&utc_offset_minutes=" + (-new Date().getTimezoneOffset())));
    const radio30 = screen.getByRole("radio", { name: "30 days" });
    await user.click(radio30);
    await waitFor(() => expect(window.location.hash).toBe("#/crew/review/dashboard?repo=p-app&days=30"));
    expect(JSON.parse(window.localStorage.getItem("orbyn.crew-dashboard") ?? "{}")).toEqual({ project: "p-app", days: 30 });
    expect(screen.getByRole("radio", { name: "30 days" })).toHaveFocus();
  });
});

describe("the live Dashboard frames", () => {
  it("dash-loading: shows the header, tile labels and skeletons after 400 ms with no figures while the read is pending", async () => {
    answers.dashboard = "never";
    answers.trust = "never";
    const { container } = render(<LiveDashboard />);
    await waitFor(() => expect(container.querySelectorAll(".cx-t10sk")).toHaveLength(12), { timeout: 3000 });
    expect(screen.getByRole("heading", { name: "Dashboard" })).toBeInTheDocument();
    expect(container.querySelector(".cx-t10hd")).toHaveTextContent("This device only");
    expect(screen.getByRole("button", { name: "Project: orbyn-engineering" })).toBeInTheDocument();
    expect(screen.getByRole("radiogroup", { name: "Period" })).toBeInTheDocument();
    const cards = [...container.querySelectorAll(".cx-t10c")];
    expect(cards.map((card) => card.querySelector(".cx-t10l")?.textContent)).toEqual(["Autonomy", "Cycle time", "Cost", "Revert rate"]);
    expect(container.querySelectorAll(".cx-t10b")).toHaveLength(0);
    for (const card of cards) expect(card.textContent).not.toMatch(/\d|%/);
    expect(container.textContent).not.toContain("%");
  });

  it("dash-narrow-panel: renders compact single-column tiles with figures, Open in Crew, and no bars or tables", async () => {
    answers.dashboard = {
      status: 200,
      body: {
        project: "p-app",
        days: 60,
        as_of: 1_762_500_000,
        min_rate_sample: 10,
        min_median_sample: 5,
        merges: 38,
        unaided: 27,
        reverted: 2,
        reverted_auto: 1,
        reverted_by_person: 1,
        cycle: { median_s: 2460, p90_s: 7500 },
        weeks: [{ start: 1_761_523_200, merges: 12, unaided: 9, reverted: 1 }],
        engines: [{ name: "claude", merges: 21, unaided: 16, reverted: 1, cost: { unit: "tokens", amount: 6_100_000 } }],
        areas: [{ name: "web/auth", merges: 15, unaided: 8, reverted: 2 }],
        reverts: [{ title: "Rotate the signing key", at: 1_762_400_000, by: "person" }],
        recent: [],
        live: { needs_you: [{ kind: "task_needs_person", count: 1 }], working: [{ why: "running", count: 1 }], idle: false, truncated: false },
        truncated: false,
      },
    };
    const { container } = render(<Dashboard projects={[app, planner]} compact />);
    await screen.findByText("71%");
    const dash = container.querySelector<HTMLElement>(".cx-dash");
    expect(dash).toHaveAttribute("data-compact", "");
    const header = container.querySelector<HTMLElement>(".cx-t10hd");
    const tiles = screen.getByTestId("dashboard-tiles");
    expect(header).not.toBeNull();
    if (header) {
      expect(within(header).getByRole("button", { name: "Project: orbyn-engineering" })).toBeInTheDocument();
      expect(within(header).getByRole("radiogroup", { name: "Period" })).toBeInTheDocument();
      expect(header.compareDocumentPosition(tiles) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    }
    expect(tile("Autonomy")).toHaveTextContent("71%");
    expect(tile("Autonomy")).toHaveTextContent("27 of 38 merges · last 60 days");
    expect(tile("Cycle time")).toHaveTextContent("41 minmedian");
    expect(tile("Cost")).toHaveTextContent("Per engine");
    expect(tile("Cost")).toHaveTextContent("claude6.1M tokens");
    expect(tile("Revert rate")).toHaveTextContent("5%");
    expect(tile("Revert rate")).toHaveTextContent("2 of 38 merges reverted");
    expect(tile("Revert rate")).toHaveTextContent("1 reverted automatically, 1 by you · 38 merges");
    expect(screen.getByRole("link", { name: "Open in Crew" })).toHaveAttribute("href", "#/crew/review/dashboard?repo=p-app");
    expect(container.querySelector(".cx-t10bars")).toBeNull();
    expect(screen.queryAllByRole("img", { name: /Merges per week/ })).toHaveLength(0);
    expect(container.querySelector(".cx-aptb")).toBeNull();
    expect(container.querySelector(".cx-t13tl")).toBeNull();
    expect(screen.queryByRole("group", { name: "Right now" })).toBeNull();
    expect(document.body.textContent).not.toContain("By engine");
    expect(document.body.textContent).not.toContain("By area");
    expect(document.body.textContent).not.toContain("Autopilot by area");
    expect(document.body.textContent).not.toContain("Over time");
  });

  it("LiveDashboard compact ignores stored All preference, hides All projects menu item, and never mutates location hash on switch", async () => {
    const user = userEvent.setup();
    const onChoice = vi.fn();
    window.localStorage.setItem("orbyn.crew-dashboard", JSON.stringify({ project: "*", days: 60 }));
    window.location.hash = "#/thread/t-1";
    answers.dashboard = (days) => ({
      status: 200,
      body: {
        project: "p-app",
        days,
        as_of: 1_762_500_000,
        min_rate_sample: 10,
        min_median_sample: 5,
        merges: 38,
        unaided: 27,
        reverted: 2,
        reverted_auto: 1,
        reverted_by_person: 1,
        cycle: { median_s: 2460, p90_s: 7500 },
        weeks: [],
        engines: [],
        areas: [],
        reverts: [],
        recent: [],
        truncated: false,
      },
    });

    const { container } = render(<LiveDashboard compact onChoice={onChoice} />);
    await screen.findByText("71%");

    const frame = container.querySelector<HTMLElement>(".cx-frame");
    expect(frame).toHaveClass("cx-live");
    expect(frame).not.toHaveClass("cx-sheetpage");
    expect(container.querySelector(".cx-dash")).toHaveAttribute("data-compact", "");
    expect(screen.queryByTestId("all-projects")).toBeNull();
    expect(sent()).toContain(`GET /api/crew/dashboard?project=p-app&days=60&utc_offset_minutes=${-new Date().getTimezoneOffset()}`);

    await user.click(screen.getByRole("button", { name: /Project:/ }));
    const menu = screen.getByRole("menu", { name: "Project" });
    expect(within(menu).queryByRole("menuitemradio", { name: "All projects" })).toBeNull();
    expect(within(menu).queryByText("Or")).toBeNull();
    expect(within(menu).getAllByRole("menuitemradio").map((item) => item.textContent)).toEqual(["orbyn-engineering", "orbyn-planner"]);

    await user.click(within(menu).getByRole("menuitemradio", { name: "orbyn-planner" }));
    expect(onChoice).toHaveBeenCalledWith("p-planner", 60);
    expect(window.location.hash).toBe("#/thread/t-1");

    await user.click(screen.getByRole("radio", { name: "30 days" }));
    expect(onChoice).toHaveBeenCalledWith("p-planner", 30);
    expect(window.location.hash).toBe("#/thread/t-1");
  });
});
