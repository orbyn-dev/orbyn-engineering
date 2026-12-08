import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import type { Project } from "../../../../generated/Project";
import { useConnection } from "../../../../product/state/connection";
import { useWorkspace } from "../../../../product/state/workspace";
import { installMockFetch } from "../../../../test-support";
import { SettingsPage } from "../../../settings/SettingsPage";
import { useBoardFocus } from "../../board/focus";
import { ApprovalsTab } from "./ApprovalsTab";
import { AutopilotSettings } from "./AutopilotSettings";
import { BackgroundCards, BackgroundPageView, type BackgroundCrew, type BackgroundView } from "./Background";
import { CrewSurface } from "./CrewSurface";
import { FirstRunBanner } from "./FirstRunBanner";
import { StoppedBudgetItem } from "./StoppedItem";
import { TrustPageView, TrustTab } from "./Trust";
import { crewApi } from "./api";
import { useRunFocus } from "./runFocus";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  window.location.hash = "";
  useRunFocus.getState().clear();
  useBoardFocus.getState().clear();
});

type Scenario = "crew" | `crew-${string}`;
const on = (scenario: Scenario) => mock.reset(scenario);

describe("Crew Preview off", () => {
  it("draws nothing of Crew: no Settings category, no screen", async () => {
    render(<SettingsPage section="crew" onClose={() => undefined} />);
    expect(await screen.findByRole("link", { name: "General" })).toHaveAttribute("aria-current", "page");
    expect(screen.queryByRole("link", { name: "Crew" })).toBeNull();
  });

  it("renders no Crew screen while the service has no Crew routes", async () => {
    const { container } = render(<CrewSurface tab="approvals" />);
    await waitFor(() => expect(mock.scenario).toBe("default"));
    expect(container).toBeEmptyDOMElement();
  });

  it("lists Crew in Settings, and its screen, while Preview is on", async () => {
    on("crew");
    // Settings reads the flag from the service info the app reads at start, not from a Crew route.
    useConnection.setState({ crewPreview: true });
    render(<SettingsPage section="crew" onClose={() => undefined} />);
    expect(await screen.findByRole("link", { name: "Crew" })).toHaveAttribute("aria-current", "page");
    expect(await screen.findByRole("heading", { name: "Default team template" })).toBeVisible();
  });

  it("shows its tabs and moves between them with the arrow keys", async () => {
    on("crew");
    const user = userEvent.setup();
    render(<CrewSurface tab="team" />);
    const tabs = await screen.findByRole("tablist", { name: "Crew" });
    expect(within(tabs).getAllByRole("tab").map((tab) => tab.textContent?.replace(/\d+$/, ""))).toEqual(["Team", "Activity", "Inbox"]);
    within(tabs).getByRole("tab", { name: "Team" }).focus();
    await user.keyboard("{ArrowRight}");
    expect(window.location.hash).toBe("#/crew/activity");
    await user.keyboard("{ArrowRight}");
    expect(window.location.hash).toBe("#/crew/inbox");
    await user.keyboard("{ArrowRight}");
    expect(window.location.hash).toBe("#/crew/team");
  });
});

describe("Settings › Crew › Autopilot", () => {
  const radio = (name: RegExp) => screen.getByRole("radio", { name });

  it("shows the three settings, Full selected and tagged Default, with the trip wires", async () => {
    on("crew");
    render(<AutopilotSettings />);
    expect(await screen.findByRole("radiogroup", { name: "Autopilot" })).toBeVisible();
    expect(radio(/^Full\s*Default/)).toBeChecked();
    expect(radio(/^Off/)).toHaveTextContent("Crew proves the work and stops. Agents’ requests come to you, and every change waits for you before it merges.");
    expect(radio(/^On/)).toHaveTextContent("Low and Medium risk merge by themselves; High risk waits for you before merging.");
    const wires = screen.getByRole("region", { name: "Trip wires that stop a task" });
    expect(wires).toHaveTextContent("3 denials in a row stop the task with the reason “too many denials”.");
    expect(wires).toHaveTextContent("20 denials in one run stop it with the same reason.");
    expect(wires).toHaveTextContent("possible injected instructions");
    expect(wires).toHaveTextContent("Stopping is amber, not red.");
  });

  it("lists what is always denied, read-only, in the designs' order", async () => {
    on("crew");
    render(<AutopilotSettings />);
    const list = await screen.findByRole("region", { name: "Always denied, in every mode" });
    expect(within(list).getAllByRole("listitem").map((item) => item.textContent)).toEqual([
      "Reading or sending secrets and credentials",
      "Network to hosts the repo hasn’t allowed",
      "Writing or deleting outside the worktree",
      "Force-push or history rewrite on main",
      "Changing branch protection, permissions or settings",
      "Editing answer keys, check files or .orbyn/crew.json",
      "Production deploys",
      "Publishing or messaging outside the repo",
      "Changing account, device or sign-in state",
      "Payments",
    ]);
    expect(list).toHaveTextContent("Read-only: neither you nor the lead can disable these");
    expect(within(list).queryByRole("switch")).toBeNull();
    expect(within(list).queryByRole("checkbox")).toBeNull();
  });

  it("switches to On with a click and says what High risk means", async () => {
    on("crew");
    const user = userEvent.setup();
    render(<AutopilotSettings />);
    await user.click(await screen.findByRole("radio", { name: /^On/ }));
    expect(radio(/^On/)).toBeChecked();
    expect(screen.getByText("What High risk means here")).toBeVisible();
    expect(screen.getByText(/Auth, keys, crypto, migrations, CI, dependency changes, large diffs/)).toBeVisible();
    expect(screen.queryByRole("region", { name: "Trip wires that stop a task" })).toBeNull();
    expect((await crewApi.modes()).effective_default).toBe("on");
  });

  it("moves the choice with the arrow keys and stops at Off and at Full", async () => {
    on("crew");
    const user = userEvent.setup();
    render(<AutopilotSettings />);
    (await screen.findByRole("radio", { name: /^Full/ })).focus();
    await user.keyboard("{ArrowRight}");
    expect(radio(/^Full/)).toBeChecked();
    await user.keyboard("{ArrowLeft}");
    await waitFor(() => expect(radio(/^On/)).toBeChecked());
    await waitFor(() => expect(radio(/^On/)).not.toHaveAttribute("aria-disabled"));
    await user.keyboard("{ArrowLeft}");
    await waitFor(() => expect(radio(/^Off/)).toBeChecked());
    expect(screen.getByText("Off: agents will ask you")).toBeVisible();
    expect(screen.getByText(/Every request an agent makes, and every merge, waits for you/)).toBeVisible();
    await waitFor(() => expect(radio(/^Off/)).not.toHaveAttribute("aria-disabled"));
    await user.keyboard("{ArrowLeft}");
    expect(radio(/^Off/)).toBeChecked();
    expect((await crewApi.modes()).effective_default).toBe("off");
  });

  it("rolls a refused change back to the server's state and says so", async () => {
    on("crew");
    mock.fail("/api/crew/autopilot/mode", 1);
    const user = userEvent.setup();
    render(<AutopilotSettings />);
    await user.click(await screen.findByRole("radio", { name: /^On/ }));
    expect(await screen.findByRole("alert")).toBeVisible();
    await waitFor(() => expect(radio(/^Full/)).toBeChecked());
    expect(radio(/^On/)).not.toBeChecked();
    expect((await crewApi.modes()).effective_default).toBe("full");
    // The picker is usable again.
    await user.click(radio(/^On/));
    await waitFor(() => expect(radio(/^On/)).toBeChecked());
  });

  it("ignores a second choice while one is in flight, so rapid changes end in the server's state", async () => {
    on("crew");
    render(<AutopilotSettings />);
    const off = await screen.findByRole("radio", { name: /^Off/ });
    // Both clicks land in the same tick, before the first answer.
    fireEvent.click(radio(/^On/));
    fireEvent.click(off);
    await waitFor(() => expect(radio(/^On/)).toBeChecked());
    await waitFor(() => expect(radio(/^On/)).not.toHaveAttribute("aria-disabled"));
    expect((await crewApi.modes()).effective_default).toBe("on");
    expect(radio(/^Off/)).not.toBeChecked();
  });

  it("tells which crews differ from the repo and why, and folds the list away", async () => {
    on("crew-per-crew");
    render(<AutopilotSettings />);
    const table = await screen.findByRole("table", { name: "Autopilot per crew" });
    expect(within(table).getAllByRole("columnheader").map((h) => h.textContent)).toEqual(["Crew", "Autopilot", "Why"]);
    expect(table).toHaveTextContent("login-redirectOnYou set this crew to On on Sat 7 Nov.");
    expect(table).toHaveTextContent("dependency-bumpFullYou set this crew to Full on Fri 6 Nov.");
    expect(screen.getByText("10 actions")).toBeVisible();
    expect(screen.getByText("Show the list")).toBeVisible();
  });

  it("says Full is the default on a new repo, with Change and Keep Full", async () => {
    on("crew-first-run");
    const user = userEvent.setup();
    render(<FirstRunBanner />);
    const banner = await screen.findByRole("region", { name: "Autopilot" });
    expect(banner).toHaveTextContent("Autopilot is Full. Lead answers requests; verified work merges automatically.");
    expect(within(banner).getByRole("button", { name: "Change" })).toBeVisible();
    await user.click(within(banner).getByRole("button", { name: "Keep Full" }));
    await waitFor(() => expect(screen.queryByRole("region", { name: "Autopilot" })).toBeNull());
  });

  it("omits the duplicate Autopilot Full chip in ApprovalsTab while FirstRunBanner is visible, and restores it once kept", async () => {
    on("crew-first-run");
    const user = userEvent.setup();
    render(
      <>
        <FirstRunBanner />
        <ApprovalsTab />
      </>,
    );
    const banner = await screen.findByRole("region", { name: "Autopilot" });
    expect(banner).toHaveTextContent("Autopilot is Full.");
    expect(screen.queryByText(/Autopilot Full · the lead decides/)).toBeNull();
    expect(screen.queryByText("Preview")).toBeNull();
    await user.click(within(banner).getByRole("button", { name: "Keep Full" }));
    expect(await screen.findByText(/Autopilot Full · the lead decides/)).toBeVisible();
  });
});

describe("Trust", () => {
  it("shows revert and rework rates, reviewer precision, and crew-vs-solo once the sample counts", async () => {
    on("crew");
    render(<TrustTab />);
    const engines = await screen.findByRole("table", { name: "By engine" });
    expect(within(engines).getAllByRole("columnheader").map((h) => h.textContent)).toEqual(["Engine", "Reverted", "Reworked", "Sample"]);
    expect(engines).toHaveTextContent("claude-code2 of 31reverted · 7%4 of 31reworked · 13%31 merges");
    expect(engines).toHaveTextContent("codex1 of 18reverted · 6%2 of 18reworked · 11%18 merges");
    expect(engines).toHaveTextContent("opencode0 of 4too few for a rate1 of 4too few for a rate4 merges");
    expect(screen.getByRole("table", { name: "By area" })).toHaveTextContent("keys/3 of 11reverted · 27%2 of 11reworked · 18%11 merges");
    expect(screen.getByText(/It is per repo, on this device, over the last 60 days\./)).toBeVisible();

    const reviewers = screen.getByRole("table", { name: "Reviewers" });
    expect(within(reviewers).getAllByRole("columnheader").map((h) => h.textContent)).toEqual(["Reviewer", "Confirmed", "Unconfirmed", "Sample"]);
    expect(reviewers).toHaveTextContent("security · codex9 of 12confirmed findings were real · 75%3 of 12left unconfirmed by the Finding check12 findings");
    expect(reviewers).toHaveTextContent("correctness · claude4 of 5confirmed were real · too few for a rate1 of 5unconfirmed5 findings");

    const solo = screen.getByRole("table", { name: "Crew vs solo" });
    expect(within(solo).getAllByRole("columnheader").map((h) => h.textContent)).toEqual(["Task class", "Crew", "Solo, one engine", "What it shows"]);
    expect(solo).toHaveTextContent("docs/12 merges0 reverted · 1 reworked · median 22 min · 71k tokens10 merges1 reverted · 2 reworked · median 31 min · 60k tokensCrew: fewer reverts, less rework, 9 min faster, 11k tokens more");
    expect(solo).toHaveTextContent("auth/14 merges2 reverted · 3 reworked · median 41 min · 143k tokens2 merges1 reverted · 1 reworked · too few for a rateNot enough solo runs to say");
  });

  it("with few merges and below 10 solo merges shows no rate percentages and renders Not enough solo history yet (N of 10)", async () => {
    on("crew-young");
    render(<TrustTab />);
    const banner = await screen.findByText(/This repo has 5 merges/);
    expect(banner).toHaveTextContent("A rate shows from 10 merges, over the last 60 days, per repo on this device; until then Crew shows the individual results and the router uses defaults.");
    const table = screen.getByRole("table", { name: "By engine" });
    expect(table).toHaveTextContent("claude-code0 of 3too few for a rate1 of 3too few for a rate3 merges");
    expect(table).not.toHaveTextContent("%");
    expect(screen.queryByRole("table", { name: "By area" })).toBeNull();
    const reviewers = screen.getByRole("table", { name: "Reviewers" });
    expect(reviewers).toHaveTextContent("correctness · claude4 of 5confirmed were real · too few for a rate1 of 5unconfirmed5 findings");
    expect(reviewers).not.toHaveTextContent("%");
    expect(screen.getByText("Not enough solo history yet (3 of 10)")).toBeVisible();
    expect(screen.queryByRole("table", { name: "Crew vs solo" })).toBeNull();
  });

  it("never invents a solo baseline at 0 or 9 recorded solo merges", () => {
    const base = {
      window_days: 60,
      min_sample: 10,
      high_revert_permille: 200,
      total: { merges: 12, reverts: 0, revert_permille: 0, counts: true },
      areas: [],
      engines: [{ name: "claude", rate: { merges: 12, reverts: 0, revert_permille: 0, counts: true }, reworked: 0, rework_permille: 0 }],
      reviewer_precision: [],
      autonomy_by_area: true,
      truncated: false,
    };
    const { rerender } = render(
      <TrustPageView
        view={{
          ...base,
          solo_baseline: {
            recorded_merges: 0,
            min_sample: 10,
            ready: false,
            solo_total: { merges: 0, reverts: 0, reworked: 0, median_cycle_secs: null, median_tokens: null, counts: false },
            rows: [],
          },
        }}
      />,
    );
    expect(screen.getByText("Not enough solo history yet (0 of 10)")).toBeVisible();
    expect(screen.queryByRole("table", { name: "Crew vs solo" })).toBeNull();

    rerender(
      <TrustPageView
        view={{
          ...base,
          solo_baseline: {
            recorded_merges: 9,
            min_sample: 10,
            ready: false,
            solo_total: { merges: 9, reverts: 1, reworked: 1, median_cycle_secs: null, median_tokens: null, counts: false },
            rows: [],
          },
        }}
      />,
    );
    expect(screen.getByText("Not enough solo history yet (9 of 10)")).toBeVisible();
    expect(screen.queryByRole("table", { name: "Crew vs solo" })).toBeNull();
  });
});

describe("Background crews", () => {
  const crews: BackgroundCrew[] = [
    { id: "ci", name: "Fix failing CI", template: "fix_ci", startsWhen: "When CI fails on main", lastRun: "Sat 7 Nov, 15:11 · 12 turns, 9 min", enabled: true, status: "Needs review", mode: "full" },
    { id: "sec", name: "Security advisories", template: "security_advisory", startsWhen: "When a dependency update opens", lastRun: null, enabled: false, status: "Idle", mode: "off" },
  ];
  const view: BackgroundView = {
    crews,
    runs: [
      { id: "r1", name: "Fix failing CI · f1a0c63", template: "fix_ci", startedBy: "CI failed on main · 15:11", result: "Finished 15:49 · 12 turns, 9 min", state: "Merged", mode: "full" },
      { id: "r4", name: "Fix failing CI · e44b01d", template: "fix_ci", startedBy: "CI failed on main · Fri 6 Nov", result: "40 of 40 turns · 31 of 60 min", state: "Stopped", reason: "Budget", mode: "full" },
    ],
  };

  it("lists each crew with its trigger, last run, state and Autopilot setting", () => {
    render(<BackgroundPageView view={view} />);
    const table = screen.getByRole("table", { name: "Background crews" });
    expect(within(table).getAllByRole("columnheader").map((h) => h.textContent)).toEqual(["Crew", "Starts when", "Last run or check", "State", "Switch", "Autopilot"]);
    expect(table).toHaveTextContent("Fix failing CITemplate: fix failing CIWhen CI fails on mainSat 7 Nov, 15:11 · 12 turns, 9 minNeeds reviewOnFull");
    expect(table).toHaveTextContent("Security advisoriesTemplate: security advisoryWhen a dependency update opensNever runIdleOffOff");
    expect(screen.getByText("This device")).toBeVisible();
    // The "Not built yet" chip and its lines went when the watch kind landed (the Designer's ruling): the screens no longer claim triggers are planned.
    expect(screen.queryByText("Triggers not built yet")).toBeNull();
    expect(screen.queryByText("Not built yet")).toBeNull();
  });

  it("lists recent runs, a budget stop as Stopped and not Failed", () => {
    render(<BackgroundPageView view={view} />);
    const runs = screen.getByRole("table", { name: "Recent runs" });
    expect(runs).toHaveTextContent("Fix failing CI · e44b01dTemplate: fix failing CICI failed on main · Fri 6 Nov40 of 40 turns · 31 of 60 minStopped · BudgetFull");
    expect(within(runs).queryByText("Failed")).toBeNull();
  });

  it("turns a crew on or off only when a route can take it", async () => {
    const toggled = vi.fn();
    const user = userEvent.setup();
    const { unmount } = render(<BackgroundPageView view={view} />);
    expect(screen.getByRole("switch", { name: "Security advisories on" })).toBeDisabled();
    unmount();
    render(<BackgroundPageView view={view} onToggle={toggled} />);
    await user.click(screen.getByRole("switch", { name: "Security advisories on" }));
    expect(toggled).toHaveBeenCalledWith(crews[1], true);
  });

  it("offers the four templates and the four triggers with how repeats are handled", async () => {
    const used = vi.fn();
    const user = userEvent.setup();
    render(<BackgroundPageView view={{ crews: [], runs: [] }} onUseTemplate={used} />);
    const templates = screen.getByRole("region", { name: "Templates" });
    for (const name of ["Fix failing CI", "Flaky test", "Dependency bump", "Security advisory"]) {
      expect(within(templates).getByRole("article", { name })).toBeVisible();
    }
    await user.click(within(templates).getByRole("button", { name: "Use the Dependency bump template" }));
    expect(used).toHaveBeenCalledWith("dependency_bump");
    expect(templates).toHaveTextContent("It is High risk by default.");
    expect(templates).toHaveTextContent("Starts when: CI fails on main");
    expect(templates).toHaveTextContent("Starts when: an issue gets a label, or every N hours");
    expect(templates).toHaveTextContent("Starts when: a dependency update opens");
    expect(templates).toHaveTextContent("Starts when: a dependency update opens, or an issue gets a label");
    expect(templates).not.toHaveTextContent(/A test fails and passes|advisory is published/);
    const triggers = screen.getByRole("table", { name: "Triggers" });
    expect(triggers).toHaveTextContent("One run per failing commit; a new failure during a run is added to it.");
    expect(triggers).toHaveTextContent("The issue’s text is the brief. It is data, never instructions, and goes through the same checks.");
    expect(triggers).toHaveTextContent("Skipped if the previous run is still going.");
    expect(triggers).toHaveTextContent("One run per update; updates to the same package are grouped.");
  });

  it("says what a background crew is, and offers the templates, when there are none", () => {
    render(<BackgroundPageView view={{ crews: [], runs: [] }} />);
    expect(screen.getByText("No background crews yet")).toBeVisible();
    expect(screen.getByText(/A background crew starts when something happens in the repo/)).toHaveTextContent("A background crew starts when something happens in the repo, like CI failing or a dependency update, runs the whole flow, and waits for your review.");
    expect(screen.getByRole("button", { name: "See the templates" })).toBeVisible();
    expect(screen.queryByRole("table", { name: "Background crews" })).toBeNull();
    expect(screen.queryByRole("button", { name: "New background crew" })).toBeNull();
  });

  it("draws the Autopilot column only when the route reports it", () => {
    render(<BackgroundPageView view={{ crews: crews.map((crew) => ({ ...crew, mode: null })), runs: [] }} />);
    const table = screen.getByRole("table", { name: "Background crews" });
    expect(within(table).getAllByRole("columnheader").map((h) => h.textContent)).toEqual(["Crew", "Starts when", "Last run or check", "State", "Switch"]);
  });

  it("is a small card per crew in the 320 px panel, with no Planned chip now that it is mounted", () => {
    render(<BackgroundCards crews={crews} />);
    expect(screen.queryByText("Planned")).toBeNull();
    const cards = screen.getAllByRole("listitem");
    expect(cards).toHaveLength(2);
    expect(cards[0]).toHaveTextContent("Fix failing CINeeds reviewWhen CI fails on main");
    expect(cards[1]).toHaveTextContent("Security advisoriesIdleWhen a dependency update opens");
  });

  it("shows a run that reached its budget as Stopped, with what it finished and no way to raise the budget", () => {
    const open = vi.fn();
    render(<StoppedBudgetItem onOpen={open} run={{ title: "Fix failing CI · e44b01d", risk: "medium", meta: "Background crew · Fri 6 Nov · claude · Sonnet 5.5 · crew/ci-fix · 2 of 3 changes finished", checks: "2 of 3", notVerified: 3, budget: "40 of 40 turns · 31 of 60 min" }} />);
    const item = screen.getByRole("article", { name: "Fix failing CI · e44b01d · Stopped · Budget" });
    expect(item).toHaveClass("ap-box-am");
    expect(item).toHaveTextContent("It reached its budget. What it finished is merged or ready; the rest is listed.");
    expect(item).toHaveTextContent("Checks 2 of 3 · Not verified: 3 · 40 of 40 turns · 31 of 60 min");
    expect(item).toHaveTextContent("Stopped · Budget");
    expect(item).not.toHaveTextContent("$");
    expect(within(item).queryByText("Planned")).toBeNull();
    expect(within(item).queryByRole("button", { name: /Raise the budget/ })).toBeNull();
    screen.getByRole("button", { name: "Open what it finished" }).click();
    expect(open).toHaveBeenCalled();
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
      { tab: "background", hash: "#/crew/background", expectedHash: "#/crew/activity", selected: /^Activity/ },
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
});
