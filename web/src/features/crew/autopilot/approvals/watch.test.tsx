import { readFileSync } from "node:fs";
import { join } from "node:path";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import type { Project } from "../../../../generated/Project";
import { useConnection } from "../../../../product/state/connection";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { FLOW_REFRESH_MS } from "../../flow/live/useFlow";
import { BackgroundTab } from "./Background";
import { useWatchFocus } from "./watchFocus";
import { WatchChanges } from "./WatchPanel";
import { WATCH_SCREENS } from "./watchScreens";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  window.location.hash = "";
  useConnection.setState({ crewPreview: true });
  useWorkspace.setState({ projects: { data: [{ id: "p-app", name: "orbyn-engineering", trusted: true, is_git: true, path: "/fixture/app" } as Project], loading: false, error: null } });
});

const crewsTable = () => screen.getByRole("table", { name: "Background crews" });
const rowOf = (name: string) => within(crewsTable()).getByText(name, { selector: "b" }).closest('[role="row"]') as HTMLElement;
const writes = () => vi.mocked(fetch).mock.calls.filter(([, init]) => init?.method && init.method !== "GET");

/** Opens the Background tab on a watch scenario and waits for its list. */
async function openBackground(scenario: string) {
  mock.reset(scenario as Parameters<MockApi["reset"]>[0]);
  const user = userEvent.setup();
  render(<BackgroundTab />);
  await screen.findByRole("table", { name: "Background crews" });
  return user;
}

describe("watches in the Background list", () => {
  it("lists a watch beside the other crews with its command, its schedule and action, and its state, in the same columns", async () => {
    await openBackground("crew-background-watch");
    expect(within(crewsTable()).getAllByRole("columnheader").map((h) => h.textContent)).toEqual(["Crew", "Starts when", "Last run or check", "State", "Switch"]);
    const chip = (name: string) => [...rowOf(name).querySelectorAll(".ap-chip")].map((one) => one.textContent);
    expect(rowOf("Redirect tests")).toHaveTextContent("Watch · no model · npm test web/nav/redirect");
    expect(rowOf("Redirect tests")).toHaveTextContent("Every 1 hour · raises Needs you");
    expect(rowOf("Redirect tests")).toHaveTextContent(/Checked .* · exit 2 · failing since /);
    expect(chip("Redirect tests")).toEqual(["Failing"]);
    expect(rowOf("Main build")).toHaveTextContent("Every 1 hour · starts Fix failing CI");
    expect(chip("Main build")).toEqual(["Passing"]);
    expect(chip("Lockfile check")).toEqual(["Could not run"]);
    expect(chip("Docs links")).toEqual(["Paused"]);
    const docsSwitch = within(rowOf("Docs links")).getByRole("switch", { name: "Docs links, Off" });
    expect(docsSwitch).toHaveAttribute("aria-checked", "false");
    expect(docsSwitch).toHaveTextContent("Off");
    // The designer's ruling: the screens no longer say triggers are planned, and no watch row claims Planned.
    expect(screen.queryByText("Not built yet")).toBeNull();
    expect(screen.queryByText("Triggers not built yet")).toBeNull();
  });

  it("opens a watch's page from its row, with the state, the facts a check keeps, the redacted tail and only the changes of result", async () => {
    const user = await openBackground("crew-background-watch-failing");
    await user.click(screen.getByRole("button", { name: "Open the Redirect tests watch" }));
    const panel = await screen.findByRole("region", { name: "Redirect tests watch" });
    expect(within(panel).getByText("Failing: raised in Needs you")).toBeVisible();
    expect(within(panel).getByRole("button", { name: "Open in Needs you" })).toBeVisible();
    expect(within(panel).getByText("npm test web/nav/redirect")).toBeVisible();
    expect(within(panel).getByText("orbyn-engineering · this device · the project’s checkout root")).toBeVisible();
    expect(within(panel).getByText("Every 1 hour · no network · 5 minutes at most")).toBeVisible();
    expect(within(panel).getByText("Raise Needs you")).toBeVisible();
    expect(within(panel).getByText("None. A check makes no model call.")).toBeVisible();
    // One output box: the page draws the latest tail, never the history frame's change detail as a second box.
    expect(within(panel).getAllByText(/Latest output · the check at \d\d:\d\d · exit 1/)).toHaveLength(1);
    expect(within(panel).getByText(/FAIL web\/nav\/redirect.test.ts/)).toBeVisible();
    expect(within(panel).queryByLabelText("Change detail")).toBeNull();
    const changes = within(panel).getByRole("table", { name: "Watch changes" });
    const when = expect.stringMatching(/^\w{3} \d{1,2} \w{3}, \d\d:\d\d$/);
    expect(within(changes).getAllByRole("row").slice(1).map((row) => within(row).getAllByRole("cell").map((cell) => cell.textContent))).toEqual([
      [when, "Passing → Failing", "1", "Raised in Needs you."],
      [when, "Passing again", "0", expect.stringMatching(/^Resolved the Needs you row from /)],
      [when, "Passing → Failing", "1", "Raised in Needs you."],
      [when, "Baseline: Passing", "0", "Recorded. A first check never raises."],
    ]);
  });

  it("turns a watch off from its page through the route, and keeps the page on what the read answered", async () => {
    const user = await openBackground("crew-background-watch-passing");
    await user.click(screen.getByRole("button", { name: "Open the Redirect tests watch" }));
    await screen.findByRole("region", { name: "Redirect tests watch" });
    await user.click(screen.getByRole("button", { name: "Turn off" }));
    await waitFor(() => expect(writes().map(([url]) => String(url))).toContain("/api/crew/background/bg-watch-redirect/disable"));
    expect(await screen.findByRole("button", { name: "Turn on" })).toBeVisible();
  });

  it("draws a watch's page only when its own read answered: a 404 leaves the crew's plain row and no watch page", async () => {
    mock.reset("crew-background-watch-passing");
    mock.fail("/api/crew/background/bg-watch-redirect/watch", 1, 404, "not_found", "Not found.");
    render(<BackgroundTab />);
    await screen.findByRole("table", { name: "Background crews" });
    expect(screen.queryByRole("button", { name: "Open the Redirect tests watch" })).toBeNull();
    const row = rowOf("Redirect tests");
    expect(row).toHaveTextContent("Template: fix failing CI");
    expect(within(row).queryByText("Passing")).toBeNull();
  });

  it("offers Open the run and Open in Activity for a watch that started a template run with a task id", async () => {
    const user = await openBackground("crew-background-watch-template");
    await user.click(screen.getByRole("button", { name: "Open the Main build watch" }));
    const panel = await screen.findByRole("region", { name: "Main build watch" });
    expect(within(panel).getByText("Failing: started Fix failing CI")).toBeVisible();
    expect(within(panel).getByRole("button", { name: "Open the run" })).toBeVisible();
    expect(within(panel).getByRole("link", { name: "Open in Activity" })).toHaveAttribute("href", "#/crew/activity?task=task-main-1");
    expect(within(panel).queryByRole("link", { name: "Open in Flow" })).toBeNull();
  });

  it("renders a neutral amber Flaky pill on oscillating watches in the list and on the watch page", async () => {
    const user = await openBackground("crew-background-watch-flaky");
    const row = rowOf("Redirect tests");
    const listFlaky = within(row).getByText("Flaky", { selector: ".ap-chip" });
    expect(listFlaky).toHaveClass("ap-chip-am");

    await user.click(screen.getByRole("button", { name: "Open the Redirect tests watch" }));
    const panel = await screen.findByRole("region", { name: "Redirect tests watch" });
    const pageFlaky = within(panel).getByText("Flaky", { selector: ".ap-chip" });
    expect(pageFlaky).toHaveClass("ap-chip-am");
  });

  it("draws a refused template start's own sentence on the row that kept it (watch-failing-template)", async () => {
    const user = await openBackground("crew-background-watch-template");
    await user.click(screen.getByRole("button", { name: "Open the Main build watch" }));
    const panel = await screen.findByRole("region", { name: "Main build watch" });
    const changes = within(panel).getByRole("table", { name: "Watch changes" });
    const did = within(changes).getAllByRole("row").slice(1).map((row) => within(row).getAllByRole("cell")[3]?.textContent);
    // The Fri 6 Nov needs_you row is the start that could not run, so it draws core's sentence, not "Raised in Needs you.".
    expect(did).toContain("Could not start Fix failing CI: No engine is set up for this template. Choose one in Settings.");
    expect(did).not.toContain("Raised in Needs you.");
  });

  it("a paused watch says no check runs and what the next check is compared with", async () => {
    const user = await openBackground("crew-background-watch-paused");
    await user.click(screen.getByRole("button", { name: "Open the Docs links watch" }));
    const panel = await screen.findByRole("region", { name: "Docs links watch" });
    expect(within(panel).getByText("Paused: it is off")).toBeVisible();
    expect(within(panel).getByText(/No check runs while it is off\./)).toBeVisible();
    expect(within(panel).getByText(/compared with that last result/)).toBeVisible();
    expect(within(panel).getByRole("button", { name: "Turn on" })).toBeVisible();
    expect(within(panel).getByRole("table", { name: "Watch changes" })).toHaveTextContent("Turned off by you");
  });

  it("a check that could not run is its own page, with no tail and its own words", async () => {
    const user = await openBackground("crew-background-watch-could-not-run");
    await user.click(screen.getByRole("button", { name: "Open the Lockfile check watch" }));
    const panel = await screen.findByRole("region", { name: "Lockfile check watch" });
    expect(within(panel).getByText("Could not run: timed out")).toBeVisible();
    expect(within(panel).getByText(/This is not a failing result\./)).toBeVisible();
    expect(within(panel).getByText("3 checks in a row")).toBeVisible();
    expect(within(panel).getByText("Next check")).toBeVisible();
    expect(within(panel).queryByText(/Latest output/)).toBeNull();
  });

  it("a watch that just passed again says so, names the row it resolved, and keeps its changes", async () => {
    const user = await openBackground("crew-background-watch-recovered");
    await user.click(screen.getByRole("button", { name: "Open the Redirect tests watch" }));
    const panel = await screen.findByRole("region", { name: "Redirect tests watch" });
    expect(within(panel).getByRole("heading", { name: "Passing again" })).toBeVisible();
    expect(within(panel).getByText(/It was failing from /)).toBeVisible();
    expect(within(panel).getByRole("table", { name: "Watch changes" })).toHaveTextContent("Passing again");
  });

  it("a failing baseline reads Failing, says a first failing check never raises, and offers no Needs you action", async () => {
    const user = await openBackground("crew-background-watch-failing-baseline");
    await user.click(screen.getByRole("button", { name: "Open the Redirect tests watch" }));
    const panel = await screen.findByRole("region", { name: "Redirect tests watch" });
    expect(within(panel).getByRole("heading", { name: "Failing: baseline" })).toBeVisible();
    expect(within(panel).getByText(/first failing check never raises/)).toBeVisible();
    expect(within(panel).queryByRole("button", { name: "Open in Needs you" })).toBeNull();
    expect(within(panel).getByText(/FAIL web\/nav\/redirect.test.ts/)).toBeVisible();
  });

  it("a quiet pass says nothing is raised and names the baseline", async () => {
    const user = await openBackground("crew-background-watch-passing");
    await user.click(screen.getByRole("button", { name: "Open the Redirect tests watch" }));
    const panel = await screen.findByRole("region", { name: "Redirect tests watch" });
    expect(within(panel).getByRole("heading", { name: "Passing" })).toBeVisible();
    expect(within(panel).getByText(/nothing is raised and no run starts/)).toBeVisible();
    expect(within(panel).getByText(/was a baseline: recorded, never raised/)).toBeVisible();
  });

  it("restores keyboard focus to the opener watch button when returning via Back", async () => {
    const user = await openBackground("crew-background-watch");
    const opener = screen.getByRole("button", { name: "Open the Main build watch" });
    opener.focus();
    expect(opener).toHaveFocus();
    await user.keyboard("{Enter}");
    const panel = await screen.findByRole("region", { name: "Main build watch" });
    const back = within(panel).getByRole("button", { name: "Background crews" });
    back.focus();
    await user.keyboard("{Enter}");
    await screen.findByRole("table", { name: "Background crews" });
    expect(screen.getByRole("button", { name: "Open the Main build watch" })).toHaveFocus();
  });

  it("moves keyboard focus to the Back button on Enter entry, tabs through watch controls, and restores opener focus on Back", async () => {
    const user = await openBackground("crew-background-watch");
    const opener = screen.getByRole("button", { name: "Open the Main build watch" });
    opener.focus();
    expect(opener).toHaveFocus();

    await user.keyboard("{Enter}");
    const panel = await screen.findByRole("region", { name: "Main build watch" });
    const back = within(panel).getByRole("button", { name: "Background crews" });
    expect(back).toHaveFocus();

    await user.tab();
    const toggle = within(panel).getByRole("button", { name: "Turn off" });
    expect(toggle).toHaveFocus();

    await user.tab({ shift: true });
    expect(back).toHaveFocus();

    await user.keyboard("{Enter}");
    await screen.findByRole("table", { name: "Background crews" });
    expect(screen.getByRole("button", { name: "Open the Main build watch" })).toHaveFocus();
  });

  it("moves focus to the Back button when switching watches via useWatchFocus, without stealing external focus", async () => {
    useWatchFocus.getState().clear();
    mock.reset("crew-background-watch");
    render(
      <>
        <button type="button">Outside control</button>
        <BackgroundTab />
      </>,
    );
    await screen.findByRole("table", { name: "Background crews" });
    const outside = screen.getByRole("button", { name: "Outside control" });
    outside.focus();
    expect(outside).toHaveFocus();

    act(() => {
      useWatchFocus.getState().ask("bg-watch-main", "p-app");
    });
    const mainPanel = await screen.findByRole("region", { name: "Main build watch" });
    expect(outside).toHaveFocus();

    within(mainPanel).getByRole("button", { name: "Turn off" }).focus();
    act(() => {
      useWatchFocus.getState().ask("bg-watch-redirect", "p-app");
    });
    const redirectPanel = await screen.findByRole("region", { name: "Redirect tests watch" });
    expect(within(redirectPanel).getByRole("button", { name: "Background crews" })).toHaveFocus();
  });

  it("falls back to the first remaining watch row when the opened watch is removed on refresh", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const user = await openBackground("crew-background-watch");
      const opener = screen.getByRole("button", { name: "Open the Redirect tests watch" });
      opener.focus();
      await user.keyboard("{Enter}");
      await screen.findByRole("region", { name: "Redirect tests watch" });

      // Simulate a refresh where Redirect tests was removed from the project's background crews.
      const baseFetch = vi.mocked(fetch).getMockImplementation()!;
      vi.mocked(fetch).mockImplementation(async (input, init) => {
        const url = String(input);
        const res = await baseFetch(input, init);
        if (url.startsWith("/api/crew/background?")) {
          const body = await res.json();
          const remaining = body.crews.filter((crew: { name: string }) => crew.name !== "Redirect tests");
          return new Response(JSON.stringify({ ...body, crews: remaining, total: remaining.length }), { status: 200, headers: { "Content-Type": "application/json" } });
        }
        return res;
      });
      await act(async () => { await vi.advanceTimersByTimeAsync(FLOW_REFRESH_MS); });

      await screen.findByRole("table", { name: "Background crews" });
      expect(screen.queryByRole("button", { name: "Open the Redirect tests watch" })).toBeNull();
      expect(screen.getByRole("button", { name: "Open the Docs links watch" })).toHaveFocus();
    } finally {
      vi.useRealTimers();
    }
  });

  it("does not steal focus from an external control when a watch disappears on refresh", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      mock.reset("crew-background-watch");
      const user = userEvent.setup();
      render(
        <>
          <button type="button">Outside control</button>
          <BackgroundTab />
        </>,
      );
      await screen.findByRole("table", { name: "Background crews" });
      await user.click(screen.getByRole("button", { name: "Open the Redirect tests watch" }));
      await screen.findByRole("region", { name: "Redirect tests watch" });

      const outside = screen.getByRole("button", { name: "Outside control" });
      outside.focus();
      expect(outside).toHaveFocus();

      const baseFetch = vi.mocked(fetch).getMockImplementation()!;
      vi.mocked(fetch).mockImplementation(async (input, init) => {
        const url = String(input);
        const res = await baseFetch(input, init);
        if (url.startsWith("/api/crew/background?")) {
          const body = await res.json();
          const remaining = body.crews.filter((crew: { name: string }) => crew.name !== "Redirect tests");
          return new Response(JSON.stringify({ ...body, crews: remaining, total: remaining.length }), { status: 200, headers: { "Content-Type": "application/json" } });
        }
        return res;
      });
      await act(async () => { await vi.advanceTimersByTimeAsync(FLOW_REFRESH_MS); });

      await screen.findByRole("table", { name: "Background crews" });
      expect(outside).toHaveFocus();
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("the watch history frame", () => {
  it("draws the newest kept tail as the change detail under the table, where a watch's page draws no second box", async () => {
    mock.reset("crew-background-watch-failing");
    const Screen = WATCH_SCREENS["watch-history"];
    render(<Screen />);
    expect(await screen.findByText(/Change detail ·/)).toBeVisible();
    expect(screen.getByText(/FAIL web\/nav\/redirect.test.ts/)).toBeVisible();
    expect(vi.mocked(fetch).mock.calls.some(([url]) => String(url).includes("/api/crew/preview"))).toBe(false);
    // The page test above shows the same read on the watch's page: one Latest output box and no change detail there.
    expect(screen.queryByText(/Latest output/)).toBeNull();
  });

  it("a passing watch carries no note about checks that found the same result: that sentence is the history's, and only a failing watch's last check is not listed", async () => {
    mock.reset("crew-background-watch-passing");
    const Screen = WATCH_SCREENS["watch-history"];
    render(<Screen />);
    await screen.findByLabelText("Redirect tests watch changes");
    expect(screen.queryByText(/Checks that found the same result as the one before are not listed/)).toBeNull();
  });

  it("draws nothing and reads no watch route while Crew Preview is off", () => {
    useConnection.setState({ crewPreview: false });
    const Screen = WATCH_SCREENS["watch-history"];
    const { container } = render(<Screen />);
    expect(container).toBeEmptyDOMElement();
    expect(vi.mocked(fetch)).not.toHaveBeenCalled();
  });

  it("UX-278 & UX-464: preserves column headers and cell data-labels (including Exit) on narrow screens", () => {
    render(
      <WatchChanges
        view={{
          rows: [
            { id: 1, when: "2 min ago", change: "Passing again", exit: "0", did: "Resolved Needs you" },
            { id: 2, when: "10 min ago", change: "Started failing", exit: "1", did: "Refused: daily cap reached" },
            { id: 3, when: "1 h ago", change: "Could not run", exit: "—", did: "Timed out after 30s" },
          ],
          note: null,
          detail: null,
        }}
      />,
    );
    const table = screen.getByRole("table", { name: "Watch changes" });
    expect(within(table).getAllByRole("columnheader").map((el) => el.textContent)).toEqual([
      "When",
      "Change",
      "Exit",
      "What it did",
    ]);
    const rows = within(table).getAllByRole("row").slice(1);
    expect(rows).toHaveLength(3);
    for (const row of rows) {
      expect(within(row).getAllByRole("cell").map((el) => el.getAttribute("data-label"))).toEqual([
        "When",
        "Change",
        "Exit",
        "What it did",
      ]);
    }
    expect(within(rows[0]!).getAllByRole("cell")[2]).toHaveTextContent("0");
    expect(within(rows[1]!).getAllByRole("cell")[2]).toHaveTextContent("1");
    expect(within(rows[1]!).getAllByRole("cell")[3]).toHaveTextContent("Refused: daily cap reached");
    expect(within(rows[2]!).getAllByRole("cell")[2]).toHaveTextContent("—");

    const autopilotCss = readFileSync(
      join(process.cwd(), "src/features/crew/autopilot/approvals/autopilot.css"),
      "utf8",
    );
    expect(autopilotCss).not.toMatch(/\.ap-bg\s*>\s*\.ap-head[^{]*\{[^}]*display:\s*none/);
    expect(autopilotCss).toMatch(/\.ap-bg\s*>\s*\.ap-head[^{]*\{[^}]*clip-path:\s*inset\(50%\);/);
    expect(autopilotCss).toMatch(/\.ap-bg\s*>\s*\.ap-head[^{]*\{[^}]*min-height:\s*0\s*!important;/);
    expect(autopilotCss).toMatch(/\.ap-watch-changes\s+\.ap-bg-row\s+\[data-label\]::before\s*\{[^}]*content:\s*attr\(data-label\)\s*": "/);
  });
});
