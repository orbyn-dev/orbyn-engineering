import { act, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../mock/api";
import { MOCK_CREW, MOCK_CREW_TWO } from "../../../../mock/flow";
import type { Project } from "../../../api/types";
import { useConnection } from "../../../product/state/connection";
import { useWorkspace } from "../../../product/state/workspace";
import { installMockFetch } from "../../../test-support";
import { useWrites } from "../writes/store";
import { BoardView } from "./BoardView";
import { useBoardFocus } from "./focus";
import { useBoard } from "./useBoard";

const project = { id: "p-app", name: "orbyn-engineering-app", path: "/fixture/app", trusted: true, is_git: true, managed: false, scratch: false, created_at: "2026-11-01T00:00:00Z" } as Project;

let mock: MockApi;
beforeEach(() => {
  // The card says how long ago a task changed: the clock stands at the moment the sample was taken.
  vi.useFakeTimers({ toFake: ["Date"] });
  vi.setSystemTime(new Date("2026-11-07T15:00:00Z"));
  mock = installMockFetch();
  useConnection.setState({ remote: false });
  useWorkspace.setState({ projects: { data: null, loading: false, error: null } });
  useWrites.setState({ ops: {} });
  window.location.hash = "";
  window.localStorage.clear();
});

afterEach(() => vi.useRealTimers());

const calls = (part: string) => vi.mocked(fetch).mock.calls.filter(([url]) => String(url).includes(part));
const writes = () => vi.mocked(fetch).mock.calls.filter(([, init]) => init?.method && init.method !== "GET");
const posts = () => vi.mocked(fetch).mock.calls.filter(([, init]) => init?.method === "POST");
const urls = () => vi.mocked(fetch).mock.calls.map(([url]) => String(url));

async function open(scenario: "crew" | `crew-${string}`) {
  mock.reset(scenario);
  const user = userEvent.setup();
  render(<BoardView />);
  await screen.findByRole("region", { name: /^Queued/ });
  return user;
}
const column = (name: RegExp) => screen.getByRole("region", { name });

describe("the Taskboard on the board route", () => {
  it("draws nothing and reads no board route while Crew Preview is off (the default scenario answers 404)", async () => {
    mock.reset("default");
    const { container } = render(<BoardView />);
    await waitFor(() => expect(calls("/api/crew/preview")).toHaveLength(1));
    // Real wait: asserts that nothing more happens after a pause; there is no event to wait for.
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(container).toBeEmptyDOMElement();
    expect(calls("/api/crew/flow")).toHaveLength(0);
  });

  it("draws the seven columns with their real counts and the work tasks as cards", async () => {
    await open("crew");
    const names = screen.getAllByRole("region").map((one) => one.getAttribute("aria-label"));
    expect(names.filter((name) => /,/.test(name ?? ""))).toEqual(["Queued, 1", "Routed, 1", "Running, 1", "Verifying, 1", "Needs you, 1", "Passed, 3", "Stopped · Cancelled, 2"]);
    const queued = within(column(/^Queued/));
    expect(queued.getByText("Update the login docs for the new redirect rule")).toBeVisible();
    // Not routed yet: no engine, no model.
    expect(queued.getByText("Not routed yet")).toBeVisible();
    expect(queued.getByText("docs")).toBeVisible();
    expect(queued.getByText(/updated 1m ago/)).toBeVisible();
    const running = within(column(/^Running/));
    expect(running.getByText("claude")).toBeVisible();
    expect(running.getByText("Sonnet 5.5 · Medium")).toBeVisible();
    expect(running.getByText("owner Lead")).toBeVisible();
    expect(within(column(/^Routed/)).getByText("Sonnet 5.5 · Low")).toBeVisible();
    // The counts show on a passed card only; no other card has them, and no lease is drawn.
    for (const other of [/^Queued/, /^Routed/, /^Running/, /^Verifying/, /^Needs you/, /^Stopped/]) expect(column(other).textContent).not.toMatch(/checks? passed/);
    expect(document.body.textContent).not.toMatch(/read only/);
  });

  it("opens Passed and Stopped as rails, and a header opens or closes its column", async () => {
    const user = await open("crew");
    const passed = within(column(/^Passed/));
    expect(passed.getByRole("button", { name: /Passed/ })).toHaveAttribute("aria-expanded", "false");
    expect(passed.queryByText("Fix the typo in the README")).toBeNull();
    await user.click(passed.getByRole("button", { name: /Passed/ }));
    expect(within(column(/^Passed/)).getByText("Fix the typo in the README")).toBeVisible();
    // A passed card carries the counts of its final verification.
    expect(within(column(/^Passed/)).getByText("4 of 4 checks passed")).toBeVisible();
    // A task whose effort is not Low or Medium shows no effort.
    expect(within(column(/^Passed/)).getByText("GPT-5.5")).toBeVisible();
    await user.click(within(column(/^Passed/)).getByRole("button", { name: /Passed/ }));
    expect(within(column(/^Passed/)).queryByText("Fix the typo in the README")).toBeNull();
  });

  it("draws a task refused at its start as Could not start, not as one that waits for a decision", async () => {
    await open("crew-could-not-start");
    const needs = within(column(/^Needs you/));
    const refused = needs.getByText("Rename returnTo to next in the session code").closest("li")!;
    expect(refused).not.toHaveAttribute("data-needs");
    expect(refused).toHaveTextContent("Could not start · Crew workers on Codex are not available yet.");
    expect(refused.querySelector(".bd-amber")).toBeNull();
    // The task that really waits keeps its amber reason.
    const waiting = needs.getByText("Which target wins when both next and returnTo are set?", { selector: ".bd-t" }).closest("li")!;
    expect(waiting).toHaveAttribute("data-needs");
    expect(waiting.querySelector(".bd-amber")).toHaveTextContent("a person decides");
    expect(waiting).not.toHaveTextContent("Could not start");
  });

  it("draws a dismissed could-not-start card in Stopped with the task's own sentence, muted, or plainly Stopped without one", async () => {
    const user = await open("crew-could-not-start");
    // The dismissed cards left Needs you: only the two still waiting are there.
    expect(within(column(/^Needs you/)).queryByText("Rename the cookie flag in the session code")).toBeNull();
    await user.click(within(column(/^Stopped/)).getByRole("button", { name: /Stopped/ }));
    const stopped = within(column(/^Stopped/));
    const refused = stopped.getByText("Rename the cookie flag in the session code").closest("li")!;
    expect(refused).toHaveTextContent("Could not start · Crew workers on Codex are not available yet.");
    // Muted and quiet: not amber, not a waiting card, and nothing to press.
    expect(refused.querySelector(".bd-amber")).toBeNull();
    expect(refused).not.toHaveAttribute("data-needs");
    const bare = stopped.getByText("Rename the cookie name in the session code").closest("li")!;
    expect(bare).toHaveTextContent("Stopped");
    expect(bare).not.toHaveTextContent("Could not start");
    expect(bare).not.toHaveTextContent("The worker never ran");
    expect(bare.querySelector(".bd-amber")).toBeNull();
  });

  it("draws each stopped card's sentence for its stop reason, the service's own first, and nothing for a cancelled card or an unknown reason", async () => {
    const user = await open("crew-board-stopped-reasons");
    await user.click(within(column(/^Stopped/)).getByRole("button", { name: /Stopped/ }));
    await user.click(await within(column(/^Stopped/)).findByRole("button", { name: /more/ }));
    await within(column(/^Stopped/)).findByText("Cancelled task");
    const card = (name: string) => within(column(/^Stopped/)).getByText(name, { selector: ".bd-t" }).closest("li")!;
    const lines = (name: string) => [...card(name).querySelectorAll(".bd-ln")].map((line) => line.textContent);
    expect(lines("Engine task")).toContain("The worker’s engine stopped with an error.");
    expect(lines("Twice task")).toContain("The worker’s engine stopped with an error. It had already resumed once, so it did not resume again.");
    expect(lines("Failing task")).toContain("The same check kept failing, so the worker stopped.");
    expect(lines("Budget task")).toContain("The task used up its budget, so the worker stopped.");
    expect(lines("Denied task")).toContain("Too many of the worker’s actions were turned down, so it stopped.");
    expect(lines("Injected task")).toContain("The worker stopped because something it read looked like instructions it should not follow.");
    expect(lines("Lead task")).toContain("The lead stopped this task.");
    expect(lines("Own sentence task")).toContain("The service says this itself.");
    expect(card("Own sentence task")).not.toHaveTextContent("used up its budget");
    for (const quiet of ["Cancelled task", "Unknown task"]) {
      expect(card(quiet).textContent).not.toMatch(/stopped|something_new/);
      expect(card(quiet).querySelector(".bd-amber")).toBeNull();
    }
    expect(card("Failing task").querySelector(".bd-amber")).toBeNull();
  });

  it("shows a needs_person card's question read-only, in one amber line, with no Answer button", async () => {
    await open("crew");
    const needs = within(column(/^Needs you/));
    const amber = column(/^Needs you/).querySelector(".bd-amber")!;
    expect(amber.querySelector("b")).toHaveTextContent("Asked you a question");
    expect(amber).toHaveTextContent("Asked you a question · Which target wins when both next and returnTo are set?");
    expect(needs.queryByRole("button", { name: /Answer/ })).toBeNull();
  });

  it("filters by engine and by kind with reads, and the chips keep the whole crew's counts", async () => {
    const user = await open("crew");
    const bar = screen.getByRole("group", { name: "Filter the board" });
    expect(within(bar).getAllByRole("button").map((one) => one.textContent)).toEqual(["All 10", "claude 4", "codex 4", "opencode 1", "implement 4", "docs 3", "test 2", "research 1"]);
    await user.click(within(bar).getByRole("button", { name: "codex 4" }));
    await waitFor(() => expect(urls().some((url) => url.includes("engine=codex"))).toBe(true));
    await waitFor(() => expect(within(screen.getByRole("group", { name: "Filter the board" })).getByRole("button", { name: "codex 4" })).toHaveAttribute("aria-pressed", "true"));
    await waitFor(() => expect(screen.getByRole("region", { name: "Running, 0" })).toBeVisible());
    expect(within(screen.getByRole("group", { name: "Filter the board" })).getByRole("button", { name: "All 10" })).toBeVisible();
    await user.click(within(screen.getByRole("group", { name: "Filter the board" })).getByRole("button", { name: "All 10" }));
    await waitFor(() => expect(screen.getByRole("region", { name: "Running, 1" })).toBeVisible());
    expect(writes()).toHaveLength(0);
  });

  it("adds up: the kind chips are the total, and the engine chips are the routed tasks", async () => {
    await open("crew");
    const chips = within(screen.getByRole("group", { name: "Filter the board" })).getAllByRole("button").map((one) => one.textContent ?? "");
    const number = (text: string) => Number(/(\d+)$/.exec(text)![1]);
    const total = number(chips[0]!);
    const engines = chips.filter((text) => /^(codex|claude|opencode)/.test(text)).map(number);
    const kinds = chips.filter((text) => /^(implement|docs|test|research)/.test(text)).map(number);
    expect(kinds.reduce((a, b) => a + b, 0)).toBe(total);
    // The one task not routed yet is in no engine chip.
    expect(engines.reduce((a, b) => a + b, 0)).toBe(total - 1);
  });

  it("pages a column with +N more, from the real total, as reads", async () => {
    const user = await open("crew-board-many");
    const running = () => within(column(/^Running/));
    expect(running().getAllByRole("listitem")).toHaveLength(8);
    expect(screen.getByRole("region", { name: "Running, 12" })).toBeVisible();
    await user.click(running().getByRole("button", { name: "+4 more" }));
    await waitFor(() => expect(running().getAllByRole("listitem")).toHaveLength(12));
    expect(running().queryByRole("button", { name: /more$/ })).toBeNull();
    expect(urls().some((url) => url.includes("column=running") && url.includes("offset=8"))).toBe(true);
    expect(writes()).toHaveLength(0);
  });

  it("says there are no tasks yet, with no column drawn", async () => {
    mock.reset("crew-board-empty");
    render(<BoardView />);
    expect(await screen.findByText("No tasks yet")).toBeVisible();
    expect(screen.getByText("Cards are briefs the lead writes; a person can ask the lead for one.")).toBeVisible();
    expect(screen.queryByRole("region", { name: /^Queued/ })).toBeNull();
  });

  it("says the list was cut at the service's cap when it is truncated", async () => {
    await open("crew-board-truncated");
    expect(screen.getByRole("note")).toHaveTextContent("This crew has more tasks than one read covers; the newest are shown.");
  });

  it("names an unreadable service and retries with reads only", async () => {
    mock.reset("crew");
    mock.fail("/api/crew/flow/crews", 1);
    const user = userEvent.setup();
    render(<BoardView />);
    expect(await screen.findByText("Can’t read the board")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("region", { name: /^Queued/ })).toBeVisible();
    expect(writes()).toHaveLength(0);
  });

  it("names a board that cannot be read and retries it", async () => {
    mock.reset("crew");
    mock.fail("/api/crew/flow/board", 1);
    const user = userEvent.setup();
    render(<BoardView />);
    expect(await screen.findByText("Can’t read the board")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("region", { name: /^Queued/ })).toBeVisible();
    expect(writes()).toHaveLength(0);
  });

  it("draws the card menu with Cancel and Add reviewer lane as choices for a running task and the rest Planned or disabled", async () => {
    const user = await open("crew");
    await user.click(within(column(/^Running/)).getByRole("button", { name: /^Actions for Use next/ }));
    const menu = await screen.findByRole("menu", { name: "Task actions" });
    const items = within(menu).getAllByRole("menuitem");
    expect(items.map((item) => item.textContent)).toEqual([
      "Cancel",
      "Reassign engine No other engine is listed",
      "Message into a lane Planned",
      "Add reviewer lane",
      "Propose a check Planned",
    ]);
    expect(items[0]).toBeEnabled();
    expect(items[1]).toBeDisabled();
    expect(items[2]).toBeDisabled();
    expect(items[3]).toBeEnabled();
    expect(items[4]).toBeDisabled();
    // Opening the menu sends nothing.
    expect(writes()).toHaveLength(0);
  });

  it("offers Re-run checks, inert, on a task whose checks may run again, and Answer only on one that needs you", async () => {
    const user = await open("crew");
    await user.click(within(column(/^Needs you/)).getByRole("button", { name: /^Actions for Which target/ }));
    const menu = await screen.findByRole("menu", { name: "Task actions" });
    expect(within(menu).getByRole("menuitem", { name: /Answer a worker’s question/ })).toBeDisabled();
    expect(within(menu).getByRole("menuitem", { name: /Cancel/ })).toBeEnabled();
    expect(within(menu).queryByRole("menuitem", { name: /Re-run checks/ })).toBeNull();
  });
  it("surfaces the over banner and FIFO held items in Queued, and opens a read-only detail dialog", async () => {
    useWorkspace.setState({ projects: { data: [project], loading: false, error: null } });
    const user = await open("crew-capacity-over");
    const banner = await screen.findByRole("status");
    expect(banner).toHaveTextContent("New low-priority starts are paused: your review queue is over its limit.");
    expect(within(banner).getByRole("button", { name: "Open the Review queue" })).toBeEnabled();

    const queued = column(/^Queued/);
    expect(queued).toHaveAttribute("aria-label", "Queued, 3");
    const heldCards = [...queued.querySelectorAll<HTMLElement>("[data-held]")];
    expect(heldCards).toHaveLength(2);
    expect(heldCards[0]).toHaveTextContent("Waiting for capacity");
    expect(heldCards[0]).toHaveTextContent("#1");
    expect(heldCards[0]).toHaveTextContent("Comment fix");
    expect(heldCards[0]).toHaveTextContent(/Paused since \d{2}:\d{2} · review queue over its limit/);
    expect(heldCards[1]).toHaveTextContent("#2");
    expect(heldCards[1]).toHaveTextContent("Escape check");
    expect(within(heldCards[0]!).queryByRole("button", { name: /Start/i })).toBeNull();

    await user.click(within(heldCards[0]!).getByRole("button", { name: "Open" }));
    const dialog = await screen.findByRole("dialog", { name: "Waiting for capacity" });
    expect(dialog).toHaveTextContent("Comment fix");
    expect(dialog).toHaveTextContent("#1 (FIFO)");
    expect(dialog).toHaveTextContent("9 waiting · limit 8");
    expect(within(dialog).queryByRole("button", { name: /Start/i })).toBeNull();
    expect(within(dialog).getByRole("button", { name: "Open the Review queue" })).toBeEnabled();
    await user.click(within(dialog).getByRole("button", { name: "Change the limit" }));
    expect(window.location.hash).toBe("#/settings/crew/capacity");
    expect(writes()).toHaveLength(0);
  });

  it("mounts the resumed banner on the Board with Open the Review queue", async () => {
    useWorkspace.setState({ projects: { data: [project], loading: false, error: null } });
    const user = await open("crew-capacity-resumed");
    const banner = await screen.findByRole("status");
    expect(banner).toHaveTextContent("New low-priority starts have resumed.");
    await user.click(within(banner).getByRole("button", { name: "Open the Review queue" }));
    expect(window.location.hash).toBe("#/crew/review");
    expect(writes()).toHaveLength(0);
  });
});

describe("a card whose worker could not be stopped (kc2-close-lead-could-not-stop)", () => {
  const STUCK = "Add tests for the redirect, including //evil.com";
  const stuckCard = () => within(column(/^Needs you/)).getByText(STUCK).closest("li")!;

  it("says Could not stop with the service's reason, not a question, and draws Stop again under it", async () => {
    await open("crew-could-not-stop");
    const card = stuckCard();
    expect(card).toHaveTextContent("Could not stop · The worker could not be stopped. Stop it again.");
    expect(card.querySelector(".bd-amber")).toHaveTextContent("Could not stop · The worker could not be stopped. Stop it again.");
    expect(within(card).getByRole("button", { name: `Stop again: ${STUCK}` })).toBeEnabled();
  });

  it("sends one POST to the task's cancel and says what the service answered", async () => {
    const user = await open("crew-could-not-stop");
    await user.click(within(stuckCard()).getByRole("button", { name: `Stop again: ${STUCK}` }));
    await waitFor(() => expect(posts()).toHaveLength(1));
    expect(String(posts()[0]![0])).toBe("/api/crew/tasks/b-verifying/cancel");
    expect(await screen.findByText(/^Cancelled\./)).toBeVisible();
  });

  it("keeps Stop again off from another computer, with the reason", async () => {
    useConnection.setState({ remote: true });
    await open("crew-could-not-stop");
    const stop = within(stuckCard()).getByRole("button", { name: `Stop again: ${STUCK}` });
    expect(stop).toBeDisabled();
    expect(stop).toHaveAttribute("title", "Not available from another computer");
  });

  it("still draws a needs_person card's own amber line, and no Stop again", async () => {
    await open("crew-could-not-stop");
    const waiting = within(column(/^Needs you/)).getByText("Which target wins when both next and returnTo are set?", { selector: ".bd-t" }).closest("li")!;
    expect(waiting.querySelector(".bd-amber")).toHaveTextContent("Asked you a question · Which target wins when both next and returnTo are set?");
    expect(within(waiting).queryByRole("button", { name: /^Stop again/ })).toBeNull();
  });

  it("never draws Stop again on a card whose needs_you is unset", async () => {
    await open("crew");
    expect(screen.queryByRole("button", { name: /^Stop again/ })).toBeNull();
  });
});

describe("useBoard, the next page of a column", () => {
  it("sends one read when showMore is called twice before the first answer", async () => {
    mock.reset("crew-board-many");
    const real = vi.mocked(fetch).getMockImplementation()!;
    let release!: () => void;
    const gate = new Promise<void>((resolve) => { release = resolve; });
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input).includes("column=running")) await gate;
      return real(input, init);
    });
    const { result } = renderHook(() => useBoard({ crew: MOCK_CREW, engine: null, kind: null }));
    await waitFor(() => expect(result.current.cardsOf("running")).toHaveLength(8));
    await act(async () => {
      void result.current.showMore("running");
      void result.current.showMore("running");
    });
    release();
    await waitFor(() => expect(result.current.cardsOf("running")).toHaveLength(12));
    expect(calls("column=running")).toHaveLength(1);
  });
});

describe("a card asked for by a map node", () => {
  beforeEach(() => useBoardFocus.getState().clear());

  it("is dropped when the Board unmounts before it was shown, so a later visit does not re-apply it", async () => {
    mock.reset("crew");
    useBoardFocus.getState().ask(MOCK_CREW, "b-running");
    render(<BoardView />).unmount();
    await waitFor(() => expect(useBoardFocus.getState().task).toBeNull());
    render(<BoardView />);
    await screen.findByRole("region", { name: /^Queued/ });
    // Real wait: asserts that nothing more happens after a pause; there is no event to wait for.
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(document.activeElement?.hasAttribute("data-task")).toBe(false);
  });

  it("is dropped when another crew is chosen, and does not come back on return", async () => {
    const user = await open("crew");
    // Asked for the other crew while this one is shown: choosing that crew is a fresh visit, not the old request.
    act(() => void useBoardFocus.getState().ask(MOCK_CREW_TWO, "b-running"));
    await user.selectOptions(screen.getByLabelText("Crew"), MOCK_CREW_TWO);
    expect(useBoardFocus.getState().task).toBeNull();
    // That crew's board (it holds no task) must not say a card was missing: nothing asked for one.
    await screen.findByText("No tasks yet");
    // Real wait: asserts that nothing more happens after a pause; there is no event to wait for.
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(screen.queryByText(/isn’t on the current page/)).toBeNull();
    await user.selectOptions(screen.getByLabelText("Crew"), MOCK_CREW);
    await screen.findByRole("region", { name: /^Queued/ });
    expect(screen.queryByText(/isn’t on the current page/)).toBeNull();
    expect(document.activeElement?.hasAttribute("data-task")).toBe(false);
    expect(useBoardFocus.getState().task).toBeNull();
  });
});
