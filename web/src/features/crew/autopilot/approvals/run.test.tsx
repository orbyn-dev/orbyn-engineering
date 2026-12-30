import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import type { Project } from "../../../../generated/Project";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { FLOW_REFRESH_MS } from "../../flow/live/useFlow";
import { BackgroundTab } from "./Background";
import { useRunFocus } from "./runFocus";
import { useWatchFocus } from "./watchFocus";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  window.location.hash = "";
  useWatchFocus.getState().clear();
  useRunFocus.getState().clear();
  useWorkspace.setState({ projects: { data: [{ id: "p-app", name: "orbyn-engineering", trusted: true, is_git: true, path: "/fixture/app" } as Project], loading: false, error: null } });
});

/** The fact rows one panel draws, as the design's label-and-value pairs, in their order. */
const factsOf = (panel: HTMLElement) =>
  [...panel.querySelectorAll("dl.ap-facts > div")].map((row) => [row.querySelector("dt")?.textContent, row.querySelector("dd")?.textContent]);

/** Opens the Background tab on a scenario and the watch page of the crew it holds. */
async function openWatch(scenario: string, name = "Main build") {
  mock.reset(scenario as Parameters<MockApi["reset"]>[0]);
  const user = userEvent.setup();
  render(<BackgroundTab />);
  await screen.findByRole("table", { name: "Background crews" });
  await user.click(screen.getByRole("button", { name: `Open the ${name} watch` }));
  return { user, panel: await screen.findByRole("region", { name: `${name} watch` }) };
}

/** The exact sentence core keeps for a refused template start, code by code (docs/crew.md, crates/orbyn-core/src/crew/watch.rs). */
const REFUSED: string[] = [
  "Could not start Fix failing CI: Not started: not enough free space. Free space and try again.",
  "Could not start Fix failing CI: No engine is set up for this template. Choose one in Settings.",
  "Could not start Fix failing CI: This folder is not trusted yet. Trust it in Settings.",
  "Could not start Fix failing CI: A run of this crew is already running.",
  "Could not start Fix failing CI: Your settings do not allow this start.",
  "Could not start Fix failing CI: This watch no longer exists.",
  "Could not start Fix failing CI: The start was refused. Open the run list for details.",
];

describe("a background run's own page", () => {
  it("draws the eight rows of its one read, with no log, tail, cost or action", async () => {
    const { user } = await openWatch("crew-background-run-detail");
    await user.click(screen.getByRole("button", { name: "Open the run" }));
    const run = await screen.findByRole("region", { name: "Main build run" });
    const time = expect.stringMatching(/^\w{3} \d{1,2} \w{3}, \d\d:\d\d$/);
    expect(factsOf(run)).toEqual([
      ["Crew", "Main build"],
      ["Template", "Fix failing CI"],
      ["Ran at", time],
      ["Ended", time],
      ["State", "Stopped · Budget"],
      ["Spent", "40 of 40 turns · 31 of 60 min"],
      ["Review waiting", "Yes"],
      ["Crew id", "bg-7f3a21"],
    ]);
    // Each time is its own field of the read: Ran at is started_at (14:02Z) and Ended is ended_at (14:48Z), in the person's own zone.
    const local = (iso: string) => { const at = new Date(iso); return `${String(at.getHours()).padStart(2, "0")}:${String(at.getMinutes()).padStart(2, "0")}`; };
    const [ranAt, ended] = [factsOf(run)[2]![1]!, factsOf(run)[3]![1]!];
    expect(ranAt.endsWith(local("2026-11-07T14:02:00Z"))).toBe(true);
    expect(ended.endsWith(local("2026-11-07T14:48:00Z"))).toBe(true);
    expect(ranAt).not.toBe(ended);
    // The header chip and the State row carry the table's own words; the crew id is the read's own value.
    expect(within(run).getByText("Stopped · Budget", { selector: ".ap-chip" })).toHaveClass("ap-chip-am");
    expect(within(run).getByText("bg-7f3a21")).toHaveClass("ap-mono");
    // Only the run's facts: no log, tail, table, cost or action.
    expect(run.querySelector("pre")).toBeNull();
    expect(within(run).queryByRole("table")).toBeNull();
    expect(within(run).queryByText(/Latest output|Change detail|Cost/)).toBeNull();
    expect(within(run).getAllByRole("button").map((button) => button.textContent)).toEqual(["Recent runs"]);
    // The page drew the read, not something else: one run read for the newest run the watch's list carried.
    expect(vi.mocked(fetch).mock.calls.map(([input]) => String(input))).toContain("/api/crew/background/runs/r-main-1");
  });

  it("opens the run a change started and Recent runs goes back to the list", async () => {
    const { user } = await openWatch("crew-background-run-detail");
    await user.click(screen.getByRole("button", { name: "Open the run" }));
    const run = await screen.findByRole("region", { name: "Main build run" });
    expect(within(run).getByText("bg-7f3a21")).toBeVisible();
    expect(within(run).getByText("40 of 40 turns · 31 of 60 min")).toBeVisible();
    await user.click(within(run).getByRole("button", { name: "Recent runs" }));
    expect(await screen.findByRole("table", { name: "Background crews" })).toBeVisible();
    expect(screen.queryByRole("region", { name: "Main build run" })).toBeNull();
  });

  it("opens the run the change row names, not the crew's newest run", async () => {
    const { user } = await openWatch("crew-background-run-named");
    await user.click(screen.getByRole("button", { name: "Open the run" }));
    await screen.findByRole("region", { name: "Main build run" });
    const asked = vi.mocked(fetch).mock.calls.map(([input]) => String(input));
    expect(asked).toContain("/api/crew/background/runs/r-main-1");
    expect(asked).not.toContain("/api/crew/background/runs/r-main-2");
  });

  it("leaves a run's page when another project is picked, and shows that project's list", async () => {
    const { user } = await openWatch("crew-background-run-detail");
    await user.click(screen.getByRole("button", { name: "Open the run" }));
    await screen.findByRole("region", { name: "Main build run" });
    const app = { id: "p-app", name: "orbyn-engineering", trusted: true, is_git: true, path: "/fixture/app" } as Project;
    const other = { id: "p-two", name: "other-repo", trusted: true, is_git: true, path: "/fixture/two" } as Project;
    useWorkspace.setState({ projects: { data: [app, other], loading: false, error: null } });
    // Another project's watch is asked for (a Needs you row): the page moves to that project, whose list it shows.
    act(() => { useWatchFocus.getState().ask("bg-other01", "p-two"); });
    await screen.findByRole("table", { name: "Background crews" });
    expect(screen.queryByRole("region", { name: "Main build run" })).toBeNull();
  });

  it("offers no Open the run for a watch whose runs read holds none", async () => {
    const { panel } = await openWatch("crew-background-watch-template-no-run");
    expect(within(panel).getByText("Failing: started Fix failing CI")).toBeVisible();
    expect(within(panel).queryByRole("button", { name: "Open the run" })).toBeNull();
  });

  it("draws a dash for the end of a run that is still going and links to Activity when task_id is present", async () => {
    const { user } = await openWatch("crew-background-watch-template");
    await user.click(screen.getByRole("button", { name: "Open the run" }));
    const run = await screen.findByRole("region", { name: "Main build run" });
    const facts = Object.fromEntries(factsOf(run) as [string, string][]);
    expect(facts["Ended"]).toBe("—");
    expect(facts["State"]).toBe("Running");
    expect(facts["Review waiting"]).toBe("No");
    expect(within(run).getByRole("link", { name: "Open in Activity" })).toHaveAttribute("href", "#/crew/activity?task=task-main-1");
    expect(within(run).queryByRole("link", { name: "Open in Flow" })).toBeNull();
  });

  it("draws nothing of a run the read does not have, and the list stays", async () => {
    mock.reset("crew-background-run-detail");
    mock.fail("/api/crew/background/runs/r-main-1", 1, 404, "not_found", "No such background run.");
    const user = userEvent.setup();
    render(<BackgroundTab />);
    await screen.findByRole("table", { name: "Background crews" });
    await user.click(screen.getByRole("button", { name: "Open the Main build watch" }));
    await screen.findByRole("region", { name: "Main build watch" });
    await user.click(screen.getByRole("button", { name: "Open the run" }));
    // The read's not_found draws no run page: the honest fallback is the list, with its own rows unchanged.
    expect(await screen.findByRole("table", { name: "Background crews" })).toBeVisible();
    expect(screen.queryByRole("region", { name: "Main build run" })).toBeNull();
    expect(screen.queryByRole("region", { name: "Background run" })).toBeNull();
    await waitFor(() => expect(screen.getByRole("table", { name: "Recent runs" })).toBeVisible());
    expect(screen.getByRole("table", { name: "Recent runs" })).toHaveTextContent("40 of 40 turns · 31 of 60 min");
  });

  it("restores keyboard focus to the opener watch button when returning from a run via Recent runs", async () => {
    mock.reset("crew-background-run-detail");
    const user = userEvent.setup();
    render(<BackgroundTab />);
    await screen.findByRole("table", { name: "Background crews" });
    const opener = screen.getByRole("button", { name: "Open the Main build watch" });
    opener.focus();
    await user.keyboard("{Enter}");
    await screen.findByRole("region", { name: "Main build watch" });
    const openRun = screen.getByRole("button", { name: "Open the run" });
    openRun.focus();
    await user.keyboard("{Enter}");
    const run = await screen.findByRole("region", { name: "Main build run" });
    const back = within(run).getByRole("button", { name: "Recent runs" });
    back.focus();
    await user.keyboard("{Enter}");
    await screen.findByRole("table", { name: "Background crews" });
    expect(screen.getByRole("button", { name: "Open the Main build watch" })).toHaveFocus();
  });

  it("moves keyboard focus to Recent runs on Enter entry into a run detail, tabs to Activity link, and restores opener focus on Back", async () => {
    mock.reset("crew-background-watch-template");
    const user = userEvent.setup();
    render(<BackgroundTab />);
    await screen.findByRole("table", { name: "Background crews" });

    const opener = screen.getByRole("button", { name: "Open the Main build watch" });
    opener.focus();
    await user.keyboard("{Enter}");
    const watch = await screen.findByRole("region", { name: "Main build watch" });
    expect(within(watch).getByRole("button", { name: "Background crews" })).toHaveFocus();

    await user.tab();
    expect(within(watch).getByRole("button", { name: "Turn off" })).toHaveFocus();
    await user.tab();
    expect(within(watch).getByRole("button", { name: "Open the run" })).toHaveFocus();

    await user.keyboard("{Enter}");
    const run = await screen.findByRole("region", { name: "Main build run" });
    const back = within(run).getByRole("button", { name: "Recent runs" });
    expect(back).toHaveFocus();

    await user.tab();
    expect(within(run).getByRole("link", { name: "Open in Activity" })).toHaveFocus();
    await user.tab({ shift: true });
    expect(back).toHaveFocus();

    await user.keyboard("{Enter}");
    await screen.findByRole("table", { name: "Background crews" });
    expect(screen.getByRole("button", { name: "Open the Main build watch" })).toHaveFocus();
  });

  it("focuses Recent runs on run read error and recovers focus after Retry without losing it to body", async () => {
    mock.reset("crew-background-run-detail");
    mock.fail("/api/crew/background/runs/r-main-1", 1, 500, "internal", "Run store failed.");
    const user = userEvent.setup();
    render(<BackgroundTab />);
    await screen.findByRole("table", { name: "Background crews" });

    const opener = screen.getByRole("button", { name: "Open the Main build watch" });
    opener.focus();
    await user.keyboard("{Enter}");
    const watch = await screen.findByRole("region", { name: "Main build watch" });
    expect(within(watch).getByRole("button", { name: "Background crews" })).toHaveFocus();

    await user.tab();
    await user.tab();
    expect(within(watch).getByRole("button", { name: "Open the run" })).toHaveFocus();
    await user.keyboard("{Enter}");

    const errorPanel = await screen.findByRole("region", { name: "Background run" });
    expect(within(errorPanel).getByRole("button", { name: "Recent runs" })).toHaveFocus();

    const retry = within(errorPanel).getByRole("button", { name: "Retry" });
    retry.focus();
    expect(retry).toHaveFocus();
    await user.keyboard("{Enter}");

    const run = await screen.findByRole("region", { name: "Main build run" });
    expect(within(run).getByRole("button", { name: "Recent runs" })).toHaveFocus();
  });

  it("does not steal focus from an external control when a delayed run fetch resolves", async () => {
    mock.reset("crew-background-run-detail");
    let releaseRun!: () => void;
    const gate = new Promise<void>((resolve) => { releaseRun = resolve; });
    const baseFetch = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input).includes("/api/crew/background/runs/r-main-1")) await gate;
      return baseFetch(input, init);
    });
    const user = userEvent.setup();
    render(
      <>
        <button type="button">Outside control</button>
        <BackgroundTab />
      </>,
    );
    await screen.findByRole("table", { name: "Background crews" });
    await user.click(screen.getByRole("button", { name: "Open the Main build watch" }));
    await screen.findByRole("region", { name: "Main build watch" });
    await user.click(screen.getByRole("button", { name: "Open the run" }));

    const outside = screen.getByRole("button", { name: "Outside control" });
    outside.focus();
    expect(outside).toHaveFocus();

    releaseRun();
    await screen.findByRole("region", { name: "Main build run" });
    expect(outside).toHaveFocus();
  });

  it("falls back safely to the Background crews region when the opener row is removed before returning from a run", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const { user } = await openWatch("crew-background-run-detail");
      await user.click(screen.getByRole("button", { name: "Open the run" }));
      const run = await screen.findByRole("region", { name: "Main build run" });

      // Remove all crews on refresh while viewing the run detail page.
      const baseFetch = vi.mocked(fetch).getMockImplementation()!;
      vi.mocked(fetch).mockImplementation(async (input, init) => {
        const url = String(input);
        if (url.startsWith("/api/crew/background?")) {
          return new Response(JSON.stringify({ crews: [], total: 0, next_offset: null }), { status: 200, headers: { "Content-Type": "application/json" } });
        }
        return baseFetch(input, init);
      });
      await act(async () => { await vi.advanceTimersByTimeAsync(FLOW_REFRESH_MS); });
      await waitFor(() => expect(vi.mocked(fetch).mock.calls.filter(([u]) => String(u).startsWith("/api/crew/background?")).length).toBeGreaterThanOrEqual(2));

      const back = within(run).getByRole("button", { name: "Recent runs" });
      back.focus();
      await user.keyboard("{Enter}");
      const page = await screen.findByRole("region", { name: "Background crews" });
      expect(page).toHaveFocus();
    } finally {
      vi.useRealTimers();
    }
  });

  it("does not steal focus from an external control when a missing run (404) returns to the list", async () => {
    mock.reset("crew-background-run-detail");
    let resolve404!: () => void;
    const gate = new Promise<void>((resolve) => { resolve404 = resolve; });
    const baseFetch = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input).includes("/api/crew/background/runs/r-main-1")) {
        await gate;
        return new Response(JSON.stringify({ code: "not_found", message: "No such background run." }), { status: 404, headers: { "Content-Type": "application/json" } });
      }
      return baseFetch(input, init);
    });
    const user = userEvent.setup();
    render(
      <>
        <button type="button">Outside control</button>
        <BackgroundTab />
      </>,
    );
    await screen.findByRole("table", { name: "Background crews" });
    await user.click(screen.getByRole("button", { name: "Open the Main build watch" }));
    await screen.findByRole("region", { name: "Main build watch" });
    await user.click(screen.getByRole("button", { name: "Open the run" }));

    const outside = screen.getByRole("button", { name: "Outside control" });
    outside.focus();
    expect(outside).toHaveFocus();

    resolve404();
    await screen.findByRole("table", { name: "Background crews" });
    expect(outside).toHaveFocus();
  });
});

describe("a refused template start's sentence on the change row", () => {
  it("draws each of the seven codes as core's own sentence, in the service's order", async () => {
    const { panel } = await openWatch("crew-background-watch-refused");
    const changes = within(panel).getByRole("table", { name: "Watch changes" });
    expect(within(changes).getAllByRole("row").slice(1).map((row) => within(row).getAllByRole("cell")[3]?.textContent)).toEqual(REFUSED);
  });

  it("keeps Raised in Needs you. for a change that kept no refusal", async () => {
    const { panel } = await openWatch("crew-background-watch-failing", "Redirect tests");
    const changes = within(panel).getByRole("table", { name: "Watch changes" });
    expect(within(changes).getAllByRole("row").slice(1).map((row) => within(row).getAllByRole("cell")[3]?.textContent)).toEqual([
      "Raised in Needs you.",
      expect.stringMatching(/^Resolved the Needs you row from /),
      "Raised in Needs you.",
      "Recorded. A first check never raises.",
    ]);
  });
});

describe("one-shot run focus (useRunFocus)", () => {
  it("opens RunPanel on the asked project and clears the focus state", async () => {
    mock.reset("crew-background-run-detail");
    const app = { id: "p-app", name: "orbyn-engineering", trusted: true, is_git: true, path: "/fixture/app" } as Project;
    const other = { id: "p-two", name: "other-repo", trusted: true, is_git: true, path: "/fixture/two" } as Project;
    useWorkspace.setState({ projects: { data: [app, other], loading: false, error: null } });

    render(<BackgroundTab />);
    await screen.findByRole("table", { name: "Background crews" });
    expect(screen.getByText("orbyn-engineering")).toBeVisible();

    act(() => {
      expect(useRunFocus.getState().ask("r-main-1", "p-two")).toBe(true);
    });

    const run = await screen.findByRole("region", { name: "Main build run" });
    expect(within(run).getByText("40 of 40 turns · 31 of 60 min")).toBeVisible();
    expect(useRunFocus.getState()).toMatchObject({ id: null, project: null });

    await userEvent.setup().click(within(run).getByRole("button", { name: "Recent runs" }));
    await screen.findByRole("table", { name: "Background crews" });
    expect(screen.getByText("other-repo")).toBeVisible();
  });

  it("clears useRunFocus and useWatchFocus when BackgroundTab has no git project", async () => {
    useWorkspace.setState({ projects: { data: [], loading: false, error: null } });
    useRunFocus.getState().ask("r-main-1", "p-missing");
    useWatchFocus.getState().ask("bg-watch-1", "p-missing");
    render(<BackgroundTab />);
    expect(await screen.findByText("No git project")).toBeVisible();
    await waitFor(() => expect(useRunFocus.getState()).toMatchObject({ id: null, project: null }));
    expect(useWatchFocus.getState()).toMatchObject({ id: null, project: null });
  });
});
