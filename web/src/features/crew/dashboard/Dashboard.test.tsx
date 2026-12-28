import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { SAMPLE_PROJECTS, createCrewDashboardMock, sampleHistory } from "../../../../mock/crewDashboard";
import { ApiFailure } from "../../../api/client";
import { Dashboard } from "./Dashboard";
import type { DashboardClient, DashboardHistory } from "./contract";
import { ALL } from "./prefs";

const tile = (label: string) => document.querySelector<HTMLElement>(`[data-tile="${label}"]`)!;
const fetchSpy = vi.fn();

beforeEach(() => {
  window.localStorage.clear();
  vi.stubGlobal("fetch", fetchSpy);
});
afterEach(() => {
  fetchSpy.mockReset();
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

const show = (props: Partial<Parameters<typeof Dashboard>[0]> = {}, client: DashboardClient = createCrewDashboardMock()) =>
  render(<Dashboard sample projects={SAMPLE_PROJECTS} client={client} {...props} />);

describe("one repository on the history read", () => {
  it("draws the four tiles with the sample under each", async () => {
    show();
    await screen.findByText("71%");
    expect(tile("Autonomy")).toHaveTextContent("merged without your action");
    expect(tile("Autonomy")).toHaveTextContent("27 of 38 merges · last 60 days");
    expect(tile("Cycle time")).toHaveTextContent("41 minmedian");
    expect(tile("Cycle time")).toHaveTextContent("90th percentile2 h 05 min");
    expect(tile("Cycle time")).toHaveTextContent("Fastest6 min");
    expect(tile("Cycle time")).toHaveTextContent("Slowest3 h 40 min");
    expect(tile("Cost")).toHaveTextContent("claude6.1M tokens");
    expect(tile("Cost")).toHaveTextContent("each in its own unit, never added up");
    expect(tile("Revert rate")).toHaveTextContent("5%");
    expect(tile("Revert rate")).toHaveTextContent("2 of 38 merges reverted");
    expect(tile("Revert rate")).toHaveTextContent("1 reverted automatically, 1 by you · 38 merges");
    expect(screen.getByText("Sample data")).toBeInTheDocument();
    expect(screen.getByText("This device only")).toBeInTheDocument();
  });

  it("never adds the engines' costs into one figure", async () => {
    const { container } = show();
    await screen.findByText("71%");
    expect(container.textContent).not.toContain("11.8M");
    expect(container.textContent).not.toMatch(/\$\d/);
  });

  it("says what the bars are and gives each week's merges", async () => {
    show();
    await screen.findByText("71%");
    const bars = screen.getAllByRole("img", { name: /Merges per week/ });
    // One bar chart in Autonomy tile and one in Revert rate tile (no duplicate "Over time" Autonomy chart).
    expect(bars).toHaveLength(2);
    expect(screen.queryByRole("heading", { name: /Over time/ })).toBeNull();
    expect(bars[0]).toHaveAttribute("aria-label", expect.stringContaining("week 1: 3 merges, 2 needed nothing from you"));
  });

  it("hides the inner ProjectMenu and repo-local Needs you tile when embedded", async () => {
    show({ hideProjectMenu: true, hideNeedsYou: true });
    await screen.findByText("71%");
    expect(screen.queryByRole("button", { name: /Project:/ })).toBeNull();
    expect(document.querySelector('[data-tile="Needs you"]')).toBeNull();
    expect(document.querySelector('[data-tile="Working"]')).not.toBeNull();
  });

  it("shows engine and area rows that add up, with a rate only from 10 merges", async () => {
    show();
    await screen.findByText("71%");
    const text = document.body.textContent ?? "";
    expect(text).toContain("claude · Sonnet 5.5");
    expect(text).toContain("76% merged without you · 16 of 21");
    expect(text).toContain("3 of 5 merged without you · too few for a rate");
    expect(text).toContain("0 of 5");
    expect(text).toContain("web/auth");
    expect(text).toContain("53% merged without you · 8 of 15");
    expect(text).toContain("6 of 9 merged without you · too few for a rate");
    expect(text).toContain("claude’s own unit");
  });

  it("omits retired Open Trust links from the breakdown headings", async () => {
    show();
    await screen.findByText("71%");
    expect(screen.getByRole("heading", { level: 3, name: "By engine" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { level: 3, name: "By area" })).toBeInTheDocument();
    expect(screen.queryByRole("link", { name: "Open Trust" })).toBeNull();
  });

  it("shows Autopilot by area: the mode each area is on now and chronological changes with their reasons", async () => {
    show();
    await screen.findByText("Autopilot by area");
    const changes = await screen.findByTestId("mode-changes");
    const items = [...changes.children].slice(1);
    expect(items).toHaveLength(2);
    expect(items[0]).toHaveTextContent("docs/guides");
    expect(items[0]).toHaveTextContent("On → Full");
    expect(items[0]).toHaveTextContent("10 clean merges in 30 days · 10 merges, 0 reverts, 0 escapes");
    expect(items[1]).toHaveTextContent("web/auth");
    expect(items[1]).toHaveTextContent("Full → On");
    expect(items[1]).toHaveTextContent("Revert in 30 days · 9 merges, 2 reverts, 0 escapes");
    expect(document.body.textContent).toContain("Repo ceiling: Full");
    expect(document.body.textContent).toContain("Earning Full: 7 of 10 clean merges in 30 days");
    expect(document.body.textContent).toContain("3 merges, below the 10 needed");
    expect(document.body.textContent).toContain("confirmed · 30 days");
    expect(screen.queryByText(/Earning a higher mode/)).toBeNull();
    expect(screen.queryByText(/Escapes are not measured/)).toBeNull();
    expect(screen.getByRole("link", { name: "Open Autopilot by area" })).toHaveAttribute("href", "#/settings/crew/areas?repo=orbyn-engineering");
  });

  it("omits the Escaped column from inline Autopilot by area when no row carries escape data", async () => {
    const base = createCrewDashboardMock();
    const client: DashboardClient = {
      ...base,
      areas: async (project, signal) => {
        const res = await base.areas!(project, signal);
        return { ...res, rows: res.rows.map((row) => ({ ...row, record: { ...row.record, escapes: null } })) };
      },
    };
    show({}, client);
    await screen.findByTestId("mode-changes");
    const tables = [...document.querySelectorAll<HTMLElement>(".cx-aptb")];
    const areaTable = tables.find((table) => table.querySelector("[data-area-state]"))!;
    expect(areaTable).toBeDefined();
    expect([...areaTable.querySelectorAll(".cx-h")].map((el) => el.textContent)).toEqual(["Area", "Now", "Reverted"]);
    expect(areaTable.querySelectorAll("[data-area-state] > div")).toHaveLength(12);
    expect(areaTable.querySelector('[data-area-state="follows"]')?.textContent).not.toContain("Not measured");
  });

  it("opens one metric by week and goes back", async () => {
    const user = userEvent.setup();
    show();
    await screen.findByText("71%");
    await user.click(screen.getByRole("button", { name: "Open revert rate by week" }));
    expect(screen.getByText("Reverted merges by week")).toBeInTheDocument();
    expect(screen.getByText("Rotate the signing key")).toBeInTheDocument();
    expect(screen.getByText("Reverted by you")).toBeInTheDocument();
    expect(document.body.textContent).toContain("Reverted automatically · cause certain");
    expect(document.body.textContent).toContain("Weeks with fewer than 10 merges are not turned into percentages.");
    await user.click(screen.getByRole("button", { name: "All metrics" }));
    expect(await screen.findByText("71%")).toBeInTheDocument();
  });

  it("changes the period and reads again for it", async () => {
    const user = userEvent.setup();
    const client = createCrewDashboardMock();
    show({}, client);
    await screen.findByText("71%");
    await user.click(screen.getByRole("radio", { name: "30 days" }));
    await waitFor(() => expect(client.reads).toContain("history:orbyn-engineering:30"));
    expect(screen.getByRole("radio", { name: "30 days" })).toHaveAttribute("aria-checked", "true");
    await waitFor(() => expect(tile("Autonomy")).toHaveTextContent("last 30 days"));
  });

  it("makes no request of its own", async () => {
    show();
    await screen.findByText("71%");
    expect(fetchSpy).not.toHaveBeenCalled();
  });
});

describe("a repository with few or no merges", () => {
  it("says how many merges each tile rests on and lists them, with no percentage", async () => {
    show({ initial: { project: "orbyn-planner" } });
    await screen.findByText(/This repo has 5 merges in the last 60 days/);
    expect(tile("Autonomy")).toHaveTextContent("3 of 5");
    expect(tile("Autonomy")).toHaveTextContent("5 merges · too few for a rate");
    expect(tile("Cycle time")).toHaveTextContent("55 minmedian");
    expect(tile("Cycle time")).toHaveTextContent("5 merges · last 60 days");
    expect(tile("Cycle time").textContent).not.toContain("a median needs at least");
    expect(tile("Revert rate")).toHaveTextContent("0 of 5");
    expect(tile("Revert rate")).toHaveTextContent("5 merges · too few for a rate");
    expect(tile("Autonomy").textContent).not.toContain("%");
    const list = screen.getByTestId("recent-merges");
    expect(list).toHaveTextContent("Update the calendar feed tokenclaude · merged without you");
    expect(list).toHaveTextContent("Fix the flaky E2E shardcodex · you answered a question");
    expect(list).toHaveTextContent("Add a seed scriptcodex · you approved the request");
    expect(within(list).getAllByText("Passed")).toHaveLength(5);
  });

  it("shows no zeros as results when there are no merges and links Reviewer activity with project context (UX-238)", async () => {
    show({ initial: { project: "orbyn-engine" } });
    expect(await screen.findByText("No merges yet")).toBeInTheDocument();
    expect(screen.queryByTestId("dashboard-tiles")).toBeNull();
    expect(screen.getByRole("link", { name: "Open Reviewer activity" })).toHaveAttribute("href", "#/crew/activity?filter=reviewer&project=orbyn-engine");
    expect(screen.queryByRole("link", { name: "Open the Review queue" })).toBeNull();
    expect(document.body.textContent).not.toContain("not in the beta");
  });
});

describe("all projects", () => {
  it("groups the repos in one table with each one's sample, and totals cost one engine at a time", async () => {
    const user = userEvent.setup();
    show({ initial: { project: ALL } });
    const table = await screen.findByTestId("all-projects");
    expect(table).toHaveTextContent("orbyn-engineeringclaude, codex, opencode");
    expect(table).toHaveTextContent("71%27 of 38");
    expect(table).toHaveTextContent("41 min38 merges");
    expect(table).toHaveTextContent("5%2 of 38");
    expect(table).toHaveTextContent("3 of 5too few for a rate");
    expect(table).toHaveTextContent("0 merges");
    expect(table).toHaveTextContent("nothing to measure yet");
    expect(table).toHaveTextContent("86%12 of 14");
    expect(table).toHaveTextContent("claude 6.1M tokens");
    expect(document.body.textContent).toContain("claude 8.4M tokens · codex 4.3M tokens · opencode 2.3M tokens");
    expect(document.body.textContent).toContain("never added into one figure");
    await user.click(screen.getByRole("button", { name: "Open orbyn-planner" }));
    expect(await screen.findByText(/This repo has 5 merges/)).toBeInTheDocument();
  });

  it("says which repository could not be read and leaves the others", async () => {
    const client: DashboardClient = {
      ...createCrewDashboardMock(),
      history: async ({ project, days }) => {
        if (project === "orbyn-planner") throw new ApiFailure("history_unreadable", "That repository’s history is damaged.", 500);
        return sampleHistory(project, days);
      },
    };
    show({ initial: { project: ALL } }, client);
    const table = await screen.findByTestId("all-projects");
    expect(table).toHaveTextContent("Couldn’t readThat repository’s history is damaged.");
    expect(table).toHaveTextContent("71%27 of 38");
    const failedCell = Array.from(table.children).find((el) => el.textContent?.includes("Couldn’t read"));
    expect(failedCell?.getAttribute("data-label")).toBeNull();
  });

  it("UX-277: attaches metric data-labels for stacked phone layouts across full and trust-only history", async () => {
    const full = show({ initial: { project: ALL } });
    const fullTable = await screen.findByTestId("all-projects");
    const fullLabels = Array.from(fullTable.querySelectorAll("[data-label]")).map((el) => el.getAttribute("data-label"));
    expect(fullLabels.slice(0, 4)).toEqual([
      "Autonomy",
      "Cycle time",
      "Revert rate",
      "Cost, per engine in its own unit",
    ]);

    full.unmount();
    const trustOnly: DashboardClient = {
      ...createCrewDashboardMock(),
      history: async () => {
        throw new ApiFailure("not_found", "Not found", 404);
      },
    };
    show({ initial: { project: ALL } }, trustOnly);
    const compactTable = await screen.findByTestId("all-projects");
    const compactLabels = Array.from(compactTable.querySelectorAll("[data-label]")).map((el) => el.getAttribute("data-label"));
    expect(compactLabels.slice(0, 2)).toEqual(["Merges", "Revert rate"]);
  });
});

describe("choosing the project and the period", () => {
  it("lists every project and All projects, checks the one shown, and reads the one chosen", async () => {
    const user = userEvent.setup();
    const client = createCrewDashboardMock();
    show({}, client);
    await screen.findByText("71%");
    await user.click(screen.getByRole("button", { name: "Project: orbyn-engineering" }));
    const menu = screen.getByRole("menu", { name: "Project" });
    await waitFor(() =>
      expect(within(menu).getAllByRole("menuitemradio").map((item) => item.getAttribute("aria-label") ?? item.textContent)).toEqual([
        "orbyn-engineering, 38 merges",
        "orbyn-planner, 5 merges",
        "orbyn-engine, 0 merges",
        "orbyn-docs, 14 merges",
        "All projects",
      ]),
    );
    expect(within(menu).getByRole("menuitemradio", { name: "orbyn-engineering, 38 merges" })).toHaveAttribute("aria-checked", "true");
    await user.click(within(menu).getByRole("menuitemradio", { name: "orbyn-docs, 14 merges" }));
    expect(screen.queryByRole("menu")).toBeNull();
    await screen.findByText("86%");
    expect(client.reads).toContain("history:orbyn-docs:60");
  });

  it("closes the menu on Escape", async () => {
    const user = userEvent.setup();
    show();
    await user.click(screen.getByRole("button", { name: /Project:/ }));
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).toBeNull();
  });

  it("remembers the choice per person, and a page that is not a sample restores it", async () => {
    const user = userEvent.setup();
    const view = render(<Dashboard projects={SAMPLE_PROJECTS} client={createCrewDashboardMock()} />);
    await screen.findByText("71%");
    await user.click(screen.getByRole("radio", { name: "90 days" }));
    await user.click(screen.getByRole("button", { name: /Project:/ }));
    await user.click(screen.getByRole("menuitemradio", { name: /^orbyn-docs/ }));
    view.unmount();
    const client = createCrewDashboardMock();
    render(<Dashboard projects={SAMPLE_PROJECTS} client={client} />);
    await waitFor(() => expect(client.reads).toContain("history:orbyn-docs:90"));
    expect(screen.getByRole("radio", { name: "90 days" })).toHaveAttribute("aria-checked", "true");
  });

  it("ignores a remembered choice that is nonsense or names a project that is gone", async () => {
    window.localStorage.setItem("orbyn.crew-dashboard", JSON.stringify({ project: "gone", days: 45 }));
    const client = createCrewDashboardMock();
    const view = render(<Dashboard projects={SAMPLE_PROJECTS} client={client} />);
    await waitFor(() => expect(client.reads).toContain("history:orbyn-engineering:60"));
    view.unmount();

    window.localStorage.setItem("orbyn.crew-dashboard", "{{{");
    const afterBadJson = createCrewDashboardMock();
    render(<Dashboard projects={SAMPLE_PROJECTS} client={afterBadJson} />);
    await waitFor(() => expect(afterBadJson.reads).toContain("history:orbyn-engineering:60"));
    expect(screen.getByRole("radio", { name: "60 days" })).toHaveAttribute("aria-checked", "true");
  });

  it("survives browser storage that throws", async () => {
    vi.spyOn(Storage.prototype, "getItem").mockImplementation(() => { throw new Error("blocked"); });
    vi.spyOn(Storage.prototype, "setItem").mockImplementation(() => { throw new Error("full"); });
    const user = userEvent.setup();
    render(<Dashboard projects={SAMPLE_PROJECTS} client={createCrewDashboardMock()} />);
    await screen.findByText("71%");
    await user.click(screen.getByRole("radio", { name: "30 days" }));
    expect((await screen.findAllByText(/last 30 days/)).length).toBeGreaterThan(0);
    vi.restoreAllMocks();
  });
});

describe("the project menu's counts", () => {
  const menu = () => screen.getByRole("menu", { name: "Project" });
  const openMenu = async (user: ReturnType<typeof userEvent.setup>) => {
    await user.click(screen.getByRole("button", { name: /Project:/ }));
    return menu();
  };

  it("reads once when the menu opens, draws each count right of its name, and reuses it on a second open", async () => {
    const user = userEvent.setup();
    const client = createCrewDashboardMock();
    show({}, client);
    await screen.findByText("71%");
    expect(client.reads).not.toContain("projects:60");

    await openMenu(user);
    await waitFor(() => expect(client.reads).toContain("projects:60"));
    const row = await within(menu()).findByRole("menuitemradio", { name: "orbyn-engineering, 38 merges" });
    const count = row.querySelector(".cx-t10nc");
    expect(count).toHaveTextContent("38 merges");
    expect(row.lastElementChild).toBe(count);
    expect(within(menu()).getByRole("menuitemradio", { name: "orbyn-engine, 0 merges" })).toHaveTextContent("orbyn-engine0 merges");
    expect(within(menu()).getByRole("menuitemradio", { name: "All projects" }).querySelector(".cx-t10nc")).toBeNull();

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu")).toBeNull();
    await openMenu(user);
    expect(await within(menu()).findByRole("menuitemradio", { name: "orbyn-engineering, 38 merges" })).toBeInTheDocument();
    expect(client.reads.filter((read) => read === "projects:60")).toHaveLength(1);
  });

  it("draws 0 merges and a singular merge, and no count for a project the answer leaves out", async () => {
    const user = userEvent.setup();
    const client: DashboardClient = {
      ...createCrewDashboardMock(),
      projectCounts: async (days) => ({
        days,
        as_of: 1_762_500_000,
        projects: [
          { project: "orbyn-engineering", merges: 1 },
          { project: "orbyn-engine", merges: 0 },
        ],
        truncated: false,
      }),
    };
    show({}, client);
    await screen.findByText("71%");
    await openMenu(user);
    expect(await within(menu()).findByRole("menuitemradio", { name: "orbyn-engineering, 1 merge" })).toBeInTheDocument();
    expect(within(menu()).getByRole("menuitemradio", { name: "orbyn-engine, 0 merges" })).toBeInTheDocument();
    const missing = within(menu()).getByRole("menuitemradio", { name: "orbyn-planner" });
    expect(missing.querySelector(".cx-t10nc")).toBeNull();
  });

  it.each([404, 500])("draws no count and no error when the counts read fails with %i, and does not ask again", async (status) => {
    const user = userEvent.setup();
    let calls = 0;
    const client: DashboardClient = {
      ...createCrewDashboardMock(),
      projectCounts: async () => {
        calls += 1;
        throw new ApiFailure(status === 404 ? "not_found" : "history_unreadable", status === 404 ? "Not found" : "Unreadable", status);
      },
    };
    show({}, client);
    await screen.findByText("71%");
    await openMenu(user);
    await waitFor(() => expect(calls).toBe(1));
    expect(within(menu()).getAllByRole("menuitemradio").map((item) => item.textContent)).toEqual(["orbyn-engineering", "orbyn-planner", "orbyn-engine", "orbyn-docs", "All projects"]);
    expect(within(menu()).queryByText(/merge/)).toBeNull();
    expect(screen.queryByRole("alert")).toBeNull();

    await user.keyboard("{Escape}");
    await openMenu(user);
    await act(async () => {
      await Promise.resolve();
      await Promise.resolve();
      await Promise.resolve();
    });
    expect(calls).toBe(1);
  });

  it("says the counts are partial under the list, and draws no count for a row it leaves out", async () => {
    const user = userEvent.setup();
    const client: DashboardClient = {
      ...createCrewDashboardMock(),
      projectCounts: async (days) => ({ days, as_of: 1_762_500_000, projects: [{ project: "orbyn-docs", merges: 1 }], truncated: true }),
    };
    show({}, client);
    await screen.findByText("71%");
    await openMenu(user);
    expect(await within(menu()).findByText("Counts are shown for some projects only.")).toHaveClass("cx-t10nt");
    expect(menu().lastElementChild).toHaveClass("cx-t10nt");
    expect(within(menu()).getByRole("menuitemradio", { name: "orbyn-docs, 1 merge" })).toBeInTheDocument();
    expect(within(menu()).getByRole("menuitemradio", { name: "orbyn-engineering" }).querySelector(".cx-t10nc")).toBeNull();
  });

  it("reads again for the period chosen and draws that window's counts", async () => {
    const user = userEvent.setup();
    const asked: number[] = [];
    const client: DashboardClient = {
      ...createCrewDashboardMock(),
      projectCounts: async (days) => {
        asked.push(days);
        return { days, as_of: 1_762_500_000, projects: [{ project: "orbyn-engineering", merges: days }], truncated: false };
      },
    };
    show({}, client);
    await screen.findByText("71%");
    await openMenu(user);
    expect(await within(menu()).findByRole("menuitemradio", { name: "orbyn-engineering, 60 merges" })).toBeInTheDocument();
    // A click on the period's radio leaves the menu open here, so the counts change while it is open.
    fireEvent.click(screen.getByRole("radio", { name: "30 days" }));
    expect(await within(menu()).findByRole("menuitemradio", { name: "orbyn-engineering, 30 merges" })).toBeInTheDocument();
    expect(within(menu()).queryByRole("menuitemradio", { name: "orbyn-engineering, 60 merges" })).toBeNull();
    expect(asked).toEqual([60, 30]);
  });
});

describe("waiting and failing", () => {
  it("shows nothing but the header for a quick read, and the shape of the tiles after 400 ms", async () => {
    vi.useFakeTimers();
    show({}, createCrewDashboardMock({ never: true }));
    expect(screen.getByRole("heading", { name: "Dashboard" })).toBeInTheDocument();
    expect(document.querySelector(".cx-t10sk")).toBeNull();
    await act(async () => { await vi.advanceTimersByTimeAsync(450); });
    expect(document.querySelectorAll(".cx-t10sk").length).toBeGreaterThan(0);
    expect(screen.getByText("Autonomy")).toBeInTheDocument();
  });

  it("says it plainly when the history can't be read, shows no old numbers and offers Try again", async () => {
    const user = userEvent.setup();
    const client = createCrewDashboardMock();
    client.failNext();
    show({}, client);
    expect(await screen.findByText("Couldn’t read the run history on this device. Nothing was changed.")).toBeInTheDocument();
    expect(screen.getAllByText("Not shown while the history can’t be read")).toHaveLength(4);
    expect(screen.getByRole("alert")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("71%")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it.each(["missing", "rejected"])("keeps the full error readable when clipboard access is %s", async (mode) => {
    const message = "x".repeat(350) + " Retry after reconnecting.";
    const failure = new ApiFailure("history_unreadable", message, 500, { private: "unrelated payload" });
    const writeText = vi.fn().mockRejectedValue(new Error("Clipboard denied"));
    const original = Object.getOwnPropertyDescriptor(navigator, "clipboard");
    try {
      Object.defineProperty(navigator, "clipboard", { configurable: true, value: mode === "missing" ? undefined : { writeText } });
      show({}, { ...createCrewDashboardMock(), history: async () => { throw failure; } });
      fireEvent.click(await screen.findByRole("button", { name: "Copy the error" }));
      const detail = `history_unreadable: ${message}`;
      if (mode === "rejected") expect(writeText).toHaveBeenCalledWith(detail);
      expect(screen.getByText(detail)).toBeVisible();
      expect(screen.queryByText(/unrelated payload/)).toBeNull();
    } finally {
      if (original) Object.defineProperty(navigator, "clipboard", original);
      else Reflect.deleteProperty(navigator, "clipboard");
    }
  });

  it("copies the error text", async () => {
    const user = userEvent.setup();
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, "clipboard", { value: { writeText }, configurable: true });
    show({}, createCrewDashboardMock({ failAll: true }));
    await user.click(await screen.findByRole("button", { name: "Copy the error" }));
    expect(writeText).toHaveBeenCalledWith(expect.stringContaining("history_unreadable"));
  });

  it("lets the newest request win: a slow answer for the project left behind never lands", async () => {
    const user = userEvent.setup();
    let release: (value: DashboardHistory) => void = () => undefined;
    const slow = new Promise<DashboardHistory>((resolve) => { release = resolve; });
    const base = createCrewDashboardMock();
    const client: DashboardClient = {
      ...base,
      history: async (query, signal) => (query.project === "orbyn-engineering" ? slow : base.history!(query, signal)),
    };
    show({}, client);
    await user.click(screen.getByRole("button", { name: /Project:/ }));
    await user.click(screen.getByRole("menuitemradio", { name: /^orbyn-docs/ }));
    await screen.findByText("86%");
    await act(async () => { release(sampleHistory("orbyn-engineering", 60)); await Promise.resolve(); });
    expect(screen.getByText("86%")).toBeInTheDocument();
    expect(screen.queryByText("71%")).toBeNull();
  });
});

describe("text and numbers from outside", () => {
  const hostile = (): DashboardHistory => ({
    ...sampleHistory("orbyn-engineering", 60),
    engines: [{ name: "<img src=x onerror=alert(1)>" + "x".repeat(300), model: "m".repeat(300), merges: 38, unaided: -4, reverted: 1.5, cost: { unit: "javascript:alert(1)", amount: Number.NaN } }],
    areas: [{ name: "__proto__", merges: Number.POSITIVE_INFINITY, unaided: 3, reverted: 0 }],
    reverts: [{ title: "<b onmouseover=x>bold</b>", at: Number.NaN, by: "constructor" as never, certain: null }],
    weeks: [{ start: 1, merges: -1, unaided: 5, reverted: 9 }],
  });
  const client: DashboardClient = { ...createCrewDashboardMock(), history: async () => hostile() };

  it("draws names as capped text, never as markup, and an unknown value as unknown", async () => {
    const user = userEvent.setup();
    const { container } = show({}, client);
    await screen.findByText("71%");
    expect(container.querySelector("img")).toBeNull();
    expect(container.querySelector("[onmouseover]")).toBeNull();
    const row = [...container.querySelectorAll(".cx-aptb b")].find((b) => b.textContent?.startsWith("<img"));
    expect(row?.textContent?.length).toBeLessThanOrEqual(60 + 3 + 60);
    expect(container.textContent).toContain("__proto__");
    await user.click(screen.getByRole("button", { name: "Open revert rate by week" }));
    expect(container.querySelector("b[onmouseover]")).toBeNull();
    expect(screen.getByText("<b onmouseover=x>bold</b>")).toBeInTheDocument();
    expect(container.textContent).toContain("Reverted");
  });

  it("does not crash on a read that is not what the contract says", async () => {
    const broken: DashboardClient = { ...createCrewDashboardMock(), history: async () => ({ merges: "many", engines: null, weeks: 7 }) as unknown as DashboardHistory };
    show({}, broken);
    expect(await screen.findByText("No merges yet")).toBeInTheDocument();
  });
});

describe("the narrow panel", () => {
  it("is one column of tiles with their samples, and the trend and tables are behind Open in Crew", async () => {
    show({ compact: true });
    await screen.findByText("71%");
    expect(screen.queryAllByRole("img", { name: /Merges per week/ })).toHaveLength(0);
    expect(document.body.textContent).not.toContain("By engine");
    expect(document.body.textContent).not.toContain("Autopilot by area");
    expect(tile("Autonomy")).toHaveTextContent("27 of 38 merges · last 60 days");
    expect(screen.getByRole("link", { name: "Open in Crew" })).toHaveAttribute("href", "#/crew/activity?filter=reviewer&view=dashboard&project=orbyn-engineering");
  });

  it("returns focus to the ProjectMenu trigger on Escape and selection without stealing external focus", async () => {
    const user = userEvent.setup();
    show();
    await screen.findByText("71%");

    const trigger = screen.getByRole("button", { name: "Project: orbyn-engineering" });
    await user.click(trigger);
    const docsItem = screen.getByRole("menuitemradio", { name: /^orbyn-docs/ });
    docsItem.focus();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu", { name: "Project" })).toBeNull();
    expect(trigger).toHaveFocus();

    await user.click(trigger);
    await user.click(screen.getByRole("menuitemradio", { name: /^orbyn-docs/ }));
    expect(screen.queryByRole("menu", { name: "Project" })).toBeNull();
    expect(screen.getByRole("button", { name: "Project: orbyn-docs" })).toHaveFocus();

    await user.click(screen.getByRole("button", { name: "Project: orbyn-docs" }));
    const period30 = screen.getByRole("radio", { name: "30 days" });
    period30.focus();
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("menu", { name: "Project" })).toBeNull();
    expect(period30).toHaveFocus();
  });
});
