import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MockApi } from "../../../../../mock/api";
import { useConnection } from "../../../../product/state/connection";
import { installMockFetch } from "../../../../test-support";
import { HOSTILE_MARKERS } from "../../../../../mock/hostile";
import { CrewNavRow } from "./CrewNavRow";
import { FlowView } from "./FlowView";
import { FlowZoom } from "./FlowZoom";
import { FLOW_REFRESH_MS } from "./useFlow";

let mock: MockApi;
beforeEach(() => {
  mock = installMockFetch();
  useConnection.setState({ remote: false });
  window.location.hash = "";
  window.localStorage.clear();
});

const calls = (part: string) => vi.mocked(fetch).mock.calls.filter(([url]) => String(url).includes(part));
const writes = () => vi.mocked(fetch).mock.calls.filter(([, init]) => init?.method && init.method !== "GET");
const urls = () => vi.mocked(fetch).mock.calls.map(([url]) => String(url));

async function open(scenario: "crew" | `crew-${string}`) {
  mock.reset(scenario);
  const user = userEvent.setup();
  const view = render(<FlowView />);
  return { user, view };
}
const table = () => screen.findByRole("list", { name: "Tasks" });
const rowsOf = async () => within(await table()).getAllByRole("listitem");

describe("Flow on the real routes", () => {
  it("draws nothing and reads no Flow route while Crew Preview is off (the default scenario answers 404)", async () => {
    mock.reset("default");
    const { container } = render(<FlowView />);
    await waitFor(() => expect(calls("/api/crew/preview")).toHaveLength(1));
    // Real wait: asserts that nothing more happens after a pause; there is no event to wait for.
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(container).toBeEmptyDOMElement();
    expect(calls("/api/crew/flow")).toHaveLength(0);
  });

  it("lists the crew's tasks, the ones that need you first, with the ten cells of each and the short crew id", async () => {
    await open("crew");
    const rows = await rowsOf();
    expect(rows).toHaveLength(6);
    expect(rows[0]).toHaveTextContent("Project icon picker");
    expect(rows[0]).toHaveTextContent("Build: Needs you");
    expect(rows[1]).toHaveTextContent("Use next in the auth redirect");
    expect(rows[1]).toHaveTextContent("Checks: Running 2/3");
    expect(rows[1]).toHaveTextContent("Code review: Running ×3");
    expect(rows[1]).toHaveTextContent("Round 1");
    expect(rows[1]).toHaveTextContent("implement · claude · owner Lead");
    const queued = rows.find((row) => within(row).queryByText("Move the CHANGELOG entry"))!;
    expect(queued).toHaveTextContent("Queued");
    const merged = rows.find((row) => within(row).queryByText("Update the login docs"))!;
    expect(merged).toHaveTextContent("Security review: Skipped");
    expect(merged).toHaveTextContent("You: Waiting for your review after the merge");
    const failed = rows.find((row) => within(row).queryByText("Rename the legacy returnTo helper"))!;
    expect(failed).toHaveTextContent("Round 3");
    expect(screen.getByRole("combobox", { name: "Crew" })).toHaveDisplayValue("crew-redirec · 6 tasks, 1 finished");
    expect(screen.getByText("6 of 6 shown")).toBeVisible();
  });

  it("counts the filter chips over the whole crew and a chip narrows the list with a read of its own", async () => {
    const { user } = await open("crew");
    await table();
    const bar = screen.getByRole("group", { name: "Filter tasks" });
    expect(within(bar).getAllByRole("button").map((one) => one.textContent)).toEqual(["All 6", "Needs you 1", "Reviewing 1", "Failed 2", "Passed 1"]);
    expect(within(bar).getByRole("button", { name: "All 6" })).toHaveAttribute("aria-pressed", "true");
    await user.click(within(bar).getByRole("button", { name: "Failed 2" }));
    await waitFor(() => expect(within(bar).getByRole("button", { name: "Failed 2" })).toHaveAttribute("aria-pressed", "true"));
    await waitFor(async () => expect(await rowsOf()).toHaveLength(2));
    expect(urls().some((url) => url.includes("/api/crew/flow/tasks?") && url.includes("filter=failed"))).toBe(true);
    // The counts stay those of the whole crew.
    expect(within(bar).getByRole("button", { name: "All 6" })).toBeVisible();
    expect(screen.getByText("2 of 2 shown")).toBeVisible();
    expect(writes()).toHaveLength(0);
  });

  it("finds a task by its text and narrows by engine, as reads", async () => {
    const { user } = await open("crew");
    await table();
    await user.type(screen.getByRole("searchbox"), "login");
    await waitFor(() => expect(urls().some((url) => url.includes("q=login"))).toBe(true));
    await waitFor(async () => expect(await rowsOf()).toHaveLength(2));
    await user.selectOptions(screen.getByRole("combobox", { name: "Engine" }), "codex");
    await waitFor(() => expect(urls().some((url) => url.includes("engine=codex"))).toBe(true));
    await waitFor(async () => expect(await rowsOf()).toHaveLength(2));
    expect(writes()).toHaveLength(0);
  });

  it("switches to another crew", async () => {
    const { user } = await open("crew");
    await table();
    await user.selectOptions(screen.getByRole("combobox", { name: "Crew" }), "crew-docs-0002");
    await waitFor(async () => expect(await rowsOf()).toHaveLength(1));
    expect(screen.getByText("1 of 1 shown")).toBeVisible();
  });

  it("zooms one task: stages with their lanes, brief, route, findings, gates, rounds, merge, main and you, as plain text", async () => {
    const { user } = await open("crew");
    await user.click(within(await screen.findByRole("list", { name: "Tasks" })).getByRole("button", { name: /Update the login docs/ }));
    expect(await screen.findByRole("heading", { name: "Update the login docs" })).toBeVisible();
    const stages = [...screen.getByRole("list", { name: "Stages" }).querySelectorAll<HTMLElement>(":scope > [role=listitem]")];
    expect(stages).toHaveLength(10);
    expect(stages[3]).toHaveTextContent("Checks2 of 2");
    expect(stages[4]).toHaveTextContent("Code review");
    expect(stages[4]).toHaveTextContent("Docs · codex · GPT-5.5No findings");
    expect(stages[5]).toHaveTextContent("Security reviewSkipped");
    expect(stages[7]).toHaveTextContent("Merge queueMerged");
    expect(stages[8]).toHaveTextContent("MainHealthy");
    const brief = screen.getByRole("region", { name: "Brief" });
    expect(brief).toHaveTextContent("Say how the redirect works");
    expect(brief).toHaveTextContent("40 turns · 30 min");
    expect(screen.getByRole("region", { name: "Route" })).toHaveTextContent("Terra");
    const gates = screen.getByRole("region", { name: "Gates" });
    // A task that is over shows a gate's reason; the service's text is plain text, never markup.
    expect(gates).toHaveTextContent("2 of 2 checks ran on the commit and passed");
    expect(gates).toHaveTextContent("Merged by Crew <b>docs</b>");
    expect(gates.querySelector("b b")).toBeNull();
    expect(screen.getByRole("region", { name: "Rounds" })).toHaveTextContent("Round 1 · passed");
    expect(screen.getByRole("region", { name: "Merge and main" })).toHaveTextContent("low");
    expect(screen.getByRole("region", { name: "You" })).toHaveTextContent("waiting");
    // No check, command, output or "proves" text is in the data, so none is drawn.
    expect(document.body.textContent).not.toMatch(/exit \d|Proves|npm test|tsc --noEmit/);
  });

  it("keeps Review inert, turns Cancel off for a task that is over, and sends nothing for opening a task or choosing an action it then declines", async () => {
    const { user } = await open("crew");
    await user.click(within(await screen.findByRole("list", { name: "Tasks" })).getByRole("button", { name: /Update the login docs/ }));
    await screen.findByRole("heading", { name: "Update the login docs" });
    expect(screen.getByRole("button", { name: "Cancel" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Re-run checks" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Review" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Review" })).toHaveAttribute("aria-description", "The Review queue is not in this app yet");
    // Choosing Re-run checks only asks; Not now sends nothing (the writes themselves are tested in writes.test.tsx).
    await user.click(screen.getByRole("button", { name: "Re-run checks" }));
    await user.click(await screen.findByRole("button", { name: "Not now" }));
    expect(writes()).toHaveLength(0);
    await user.click(screen.getByRole("button", { name: "All tasks" }));
    expect(await screen.findByRole("list", { name: "Tasks" })).toBeVisible();
  });

  it("shows a confirmed finding that blocks, and no gate reason to a task that is not over", async () => {
    const { user } = await open("crew");
    await user.click(within(await screen.findByRole("list", { name: "Tasks" })).getByRole("button", { name: /Add a rate limit/ }));
    const findings = await screen.findByRole("region", { name: "Findings" });
    expect(findings).toHaveTextContent("The limit resets on every request");
    expect(findings).toHaveTextContent("Confirmed");
    expect(findings).toHaveTextContent("auth/login.ts:41");
    expect(findings).toHaveTextContent("blocks");
  });

  it("shows a gate's reason only once the task is over, even if a service sends one for a task that is running", async () => {
    const { user } = await open("crew-flow-leak");
    await user.click(within(await screen.findByRole("list", { name: "Tasks" })).getByRole("button", { name: /Use next in the auth redirect/ }));
    const gates = await screen.findByRole("region", { name: "Gates" });
    expect(gates).toHaveTextContent("checks");
    expect(document.body.textContent).not.toContain("A reason for a task that is not over");
    await user.click(screen.getByRole("button", { name: "All tasks" }));
    await user.click(within(await screen.findByRole("list", { name: "Tasks" })).getByRole("button", { name: /Update the login docs/ }));
    // The same service text for a task that is over is shown, once per gate it decided.
    expect(await screen.findAllByText("A reason for a task that is not over", { selector: "span" })).toHaveLength(4);
  });

  it("says how each reviewer lane ran (tier, commit read, same engine) and words a finding by its check", async () => {
    const { user } = await open("crew");
    await user.click(within(await screen.findByRole("list", { name: "Tasks" })).getByRole("button", { name: /Use next in the auth redirect/ }));
    const stages = await screen.findByRole("list", { name: "Stages" });
    expect(stages).toHaveTextContent("lead tier · read a41c9e2 · Different engine from the author");
    expect(stages).toHaveTextContent("Same engine as author");
    // Each reviewer lane offers its rule on its own row, and asks for no lane read until one is opened.
    expect(within(stages).getAllByRole("button", { name: "Rule" }).length).toBeGreaterThan(0);
    expect(calls("/lanes/")).toHaveLength(0);
    expect(await screen.findByRole("region", { name: "Findings" })).toHaveTextContent("Unconfirmed");
    expect(document.body.textContent).not.toContain("Dropped");
  });

  it("never draws a thread, a worktree, a body or a text a hostile service adds to a lane or a finding, as text or in any attribute", async () => {
    const { user } = await open("crew-flow-hostile");
    await user.click(within(await screen.findByRole("list", { name: "Tasks" })).getByRole("button", { name: /Use next in the auth redirect/ }));
    await screen.findByRole("list", { name: "Stages" });
    await screen.findByRole("region", { name: "Findings" });
    for (const marker of HOSTILE_MARKERS) expect(document.body.innerHTML, marker).not.toContain(marker);
  });

  it("says a task Flow does not know is not there (404 on the zoom)", async () => {
    mock.reset("crew");
    render(<FlowZoom id="task-gone" onBack={() => undefined} />);
    expect(await screen.findByText("This task isn’t in Flow")).toBeVisible();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("says it cannot read a task for any other failure, and Retry reads it again", async () => {
    mock.reset("crew");
    mock.fail("/api/crew/flow/tasks/", 1, 503, "unavailable", "The Flow service is busy.");
    const user = userEvent.setup();
    render(<FlowZoom id="task-redirect" onBack={() => undefined} />);
    expect(await screen.findByText("Can’t read this task")).toBeVisible();
    expect(screen.getByText("The Flow service is busy.")).toBeVisible();
    expect(screen.getByRole("button", { name: "All tasks" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("list", { name: "Stages" })).toBeVisible();
    expect(writes()).toHaveLength(0);
  });

  it("opens the Run page from the zoomed task, built from the same read, and Save as file sends nothing", async () => {
    mock.reset("crew");
    const user = userEvent.setup();
    render(<FlowZoom id="task-redirect" onBack={() => undefined} />);
    await user.click(await screen.findByRole("button", { name: "Run page" }));
    expect(await screen.findByRole("region", { name: "Run page" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Save as file" })).toBeVisible();
    expect(screen.getByRole("button", { name: "Copy PR comment" })).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Task" }));
    expect(await screen.findByRole("list", { name: "Stages" })).toBeVisible();
    expect(writes()).toHaveLength(0);
  });

  it("opens a reviewer lane's detail view from the zoomed task on its own read, and back", async () => {
    mock.reset("crew");
    const user = userEvent.setup();
    render(<FlowZoom id="task-redirect" onBack={() => undefined} />);
    await user.click(await screen.findByRole("button", { name: /Correctness · codex · GPT-5\.5/ }));
    const view = await screen.findByRole("region", { name: "Lane Correctness" });
    expect(view).toHaveTextContent("read a41c9e2");
    expect(view).toHaveTextContent("Author transcript not shared");
    expect(view).toHaveTextContent("2 files · +18 −4");
    expect(view).toHaveTextContent("2 of 3 checks passed");
    expect(view).toHaveTextContent(".orbyn/crew.json");
    await user.click(screen.getByRole("button", { name: "Task" }));
    expect(await screen.findByRole("list", { name: "Stages" })).toBeVisible();
    expect(writes()).toHaveLength(0);
  });

  it("opens the artifacts view from the zoomed task on its own read, and back", async () => {
    mock.reset("crew");
    const user = userEvent.setup();
    render(<FlowZoom id="task-redirect" onBack={() => undefined} />);
    await user.click(await screen.findByRole("button", { name: "Artifacts" }));
    const view = await screen.findByRole("region", { name: "Artifacts" });
    expect(view).toHaveTextContent("Check 1 of 2");
    expect(view).toHaveTextContent("test · check-1 · pass");
    expect(view).toHaveTextContent("2 files · +18 −4");
    expect(view).toHaveTextContent("0b1e5f0");
    await user.click(screen.getByRole("button", { name: "Task" }));
    expect(await screen.findByRole("list", { name: "Stages" })).toBeVisible();
    expect(writes()).toHaveLength(0);
  });

  it("opens a reviewer lane's detail view from the zoomed task on its own read, and back", async () => {
    mock.reset("crew");
    const user = userEvent.setup();
    render(<FlowZoom id="task-redirect" onBack={() => undefined} />);
    await user.click(await screen.findByRole("button", { name: /Correctness · codex · GPT-5\.5/ }));
    const view = await screen.findByRole("region", { name: "Lane Correctness" });
    expect(view).toHaveTextContent("read a41c9e2");
    expect(view).toHaveTextContent("Author transcript not shared");
    expect(view).toHaveTextContent("2 files · +18 −4");
    expect(view).toHaveTextContent("2 of 3 checks passed");
    expect(view).toHaveTextContent(".orbyn/crew.json");
    await user.click(screen.getByRole("button", { name: "Task" }));
    expect(await screen.findByRole("list", { name: "Stages" })).toBeVisible();
    expect(writes()).toHaveLength(0);
  });

  it("says the service has no artifacts read, without an error, and keeps its Planned marks", async () => {
    mock.reset("crew");
    const user = userEvent.setup();
    render(<FlowZoom id="task-queued" onBack={() => undefined} />);
    await user.click(await screen.findByRole("button", { name: "Artifacts" }));
    expect(await screen.findByText("This service has no artifacts read")).toBeVisible();
    expect(screen.queryByRole("alert")).toBeNull();
    expect(screen.getByText(/stay Planned/)).toBeVisible();
    expect(writes()).toHaveLength(0);
  });

  it("opens the gates view from the zoomed task on the task's read, with the served decisions and reasons, and back", async () => {
    mock.reset("crew");
    const user = userEvent.setup();
    render(<FlowZoom id="task-merged" onBack={() => undefined} />);
    await user.click(await screen.findByRole("button", { name: "Gates" }));
    const view = await screen.findByRole("region", { name: "Gates" });
    expect(view).toHaveTextContent("Checks → passed");
    expect(view).toHaveTextContent("Review → passed");
    expect(view).toHaveTextContent("Decided by");
    expect(view).toHaveTextContent("2 of 2 checks ran on the commit and passed");
    expect(view).toHaveTextContent("Merged by Crew <b>docs</b>");
    expect(view).toHaveTextContent("Docs");
    await user.click(screen.getByRole("button", { name: "Task" }));
    expect(await screen.findByRole("list", { name: "Stages" })).toBeVisible();
    expect(writes()).toHaveLength(0);
  });

  it("opens a reviewer lane's detail view from the zoomed task on its own read, and back", async () => {
    mock.reset("crew");
    const user = userEvent.setup();
    render(<FlowZoom id="task-redirect" onBack={() => undefined} />);
    await user.click(await screen.findByRole("button", { name: /Correctness · codex · GPT-5\.5/ }));
    const view = await screen.findByRole("region", { name: "Lane Correctness" });
    expect(view).toHaveTextContent("read a41c9e2");
    expect(view).toHaveTextContent("Author transcript not shared");
    expect(view).toHaveTextContent("2 files · +18 −4");
    expect(view).toHaveTextContent("2 of 3 checks passed");
    expect(view).toHaveTextContent(".orbyn/crew.json");
    await user.click(screen.getByRole("button", { name: "Task" }));
    expect(await screen.findByRole("list", { name: "Stages" })).toBeVisible();
    expect(writes()).toHaveLength(0);
  });

  it("hides a gate's reason on the gates view while the task is not over", async () => {
    mock.reset("crew-flow-leak");
    const user = userEvent.setup();
    render(<FlowZoom id="task-redirect" onBack={() => undefined} />);
    await user.click(await screen.findByRole("button", { name: "Gates" }));
    const view = await screen.findByRole("region", { name: "Gates" });
    expect(view).toHaveTextContent("Checks → passed");
    expect(view).not.toHaveTextContent("A reason for a task that is not over");
    expect(writes()).toHaveLength(0);
  });

  it("says there are no crews, and a crew with no tasks", async () => {
    await open("crew-empty");
    expect(await screen.findByText("No crews running")).toBeVisible();
  });

  it("says no task matches a search, and counts 0 of 0 shown", async () => {
    const { user } = await open("crew");
    await table();
    await user.type(screen.getByRole("searchbox"), "zzzz-no-such-task");
    expect(await screen.findByText("No tasks match")).toBeVisible();
    expect(screen.getByText("0 of 0 shown")).toBeVisible();
  });

  const failFlow = () => {
    const real = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) =>
      String(input).includes("/api/crew/flow/") ? new Response(JSON.stringify({ code: "unavailable", message: "The Flow service is busy." }), { status: 503 }) : real(input, init),
    );
  };
  const tickAndSettle = async () => {
    const before = calls("/api/crew/flow/").length;
    await act(async () => { vi.advanceTimersByTime(FLOW_REFRESH_MS); });
    await waitFor(() => expect(calls("/api/crew/flow/").length).toBeGreaterThan(before));
    // Real wait: asserts that nothing more happens after a pause; there is no event to wait for.
    await act(async () => { await new Promise((resolve) => setTimeout(resolve, 20)); });
  };

  it("keeps the list, shows no error and keeps polling after a periodic read fails", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      await open("crew");
      await rowsOf();
      failFlow();
      await tickAndSettle();
      expect(await rowsOf()).toHaveLength(6);
      expect(screen.queryByText("The Flow service is busy.")).toBeNull();
      expect(screen.queryByRole("alert")).toBeNull();
      // The status stayed ready, so the next tick reads again (a failed read used to stop the polling for good).
      await tickAndSettle();
      expect(await rowsOf()).toHaveLength(6);
    } finally {
      vi.useRealTimers();
    }
  });

  it("says a crew has no tasks yet", async () => {
    await open("crew-flow-empty");
    expect(await screen.findByText("No tasks yet")).toBeVisible();
  });

  it("says the list was cut at the service's cap when it is truncated", async () => {
    await open("crew-flow-truncated");
    expect(await screen.findByRole("note")).toHaveTextContent("This crew has more tasks than one read covers; the newest are shown.");
  });

  it("pages with +N more from the service's total, as reads", async () => {
    const { user } = await open("crew-flow-many");
    expect(await rowsOf()).toHaveLength(50);
    expect(screen.getByText("50 of 60 shown")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "+10 more" }));
    await waitFor(async () => expect(await rowsOf()).toHaveLength(60));
    expect(screen.queryByRole("button", { name: /more$/ })).toBeNull();
    expect(urls().some((url) => url.includes("offset=50"))).toBe(true);
    expect(writes()).toHaveLength(0);
  });

  it("sends one read for a double click on +N more", async () => {
    const real = vi.mocked(fetch).getMockImplementation()!;
    const { user } = await open("crew-flow-many");
    await rowsOf();
    // The next page is slow, so the second click arrives while the first is on its way.
    let release!: () => void;
    const gate = new Promise<void>((resolve) => { release = resolve; });
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input).includes("offset=50")) await gate;
      return real(input, init);
    });
    await user.dblClick(screen.getByRole("button", { name: "+10 more" }));
    release();
    await waitFor(async () => expect(await rowsOf()).toHaveLength(60), { timeout: 8000 });
    expect(urls().filter((url) => url.includes("offset=50"))).toHaveLength(1);
    expect(writes()).toHaveLength(0);
  }, 20_000);

  it("draws Pause crew and Stop crew Planned, inert, and says a task’s Cancel and Re-run checks are built", async () => {
    await open("crew");
    await table();
    for (const name of ["Pause crew", "Stop crew"]) {
      const button = screen.getByRole("button", { name: new RegExp(`^${name}`) });
      expect(button).toBeDisabled();
      expect(button).toHaveTextContent("Planned");
      expect(button.getAttribute("title")).toContain("A task’s Cancel and Re-run checks are built");
      expect(button.getAttribute("aria-description")).toContain("each asks first");
      expect(button.getAttribute("title")).not.toContain("when it is wired");
    }
  });

  it("draws the truncated note, the eye cell and the Waiting chip neutral, not amber", () => {
    const css = readFileSync(join(process.cwd(), "src/features/crew/flow/live/flow-live.css"), "utf8");
    const rule = (selector: string) => css.split("\n").find((line) => line.startsWith(selector)) ?? "";
    expect(rule(".fv-note")).not.toMatch(/warn/);
    expect(rule(".fv-rev")).not.toMatch(/warn/);
    expect(rule(".fv-zoom")).toContain("overflow-wrap: anywhere");
  });

  it("names an unreadable service and retries with reads only", async () => {
    mock.reset("crew");
    mock.fail("/api/crew/flow/crews", 1);
    const user = userEvent.setup();
    render(<FlowView />);
    expect(await screen.findByText("Can’t read Flow")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await table()).toBeVisible();
    expect(writes()).toHaveLength(0);
  });

  it("says the service is not running when the crews cannot be reached", async () => {
    mock.reset("crew");
    const real = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input).includes("/api/crew/flow")) throw new TypeError("Failed to fetch");
      return real(input, init);
    });
    render(<FlowView />);
    expect(await screen.findByText("Can’t read Flow")).toBeVisible();
    expect(screen.getByText("Check that the Orbyn service is running.")).toBeVisible();
    expect(screen.getByRole("button", { name: "Retry" })).toBeVisible();
    expect(screen.queryByText("Details")).toBeNull();
  });

  it("shows the service's own message and a Details disclosure with its code for any other failure", async () => {
    mock.reset("crew");
    mock.fail("/api/crew/flow/crews", 1, 503, "unavailable", "The Flow service is busy.");
    render(<FlowView />);
    expect(await screen.findByText("Can’t read Flow")).toBeVisible();
    expect(screen.getByText("The Flow service is busy.")).toBeVisible();
    expect(screen.getByText("Details")).toBeVisible();
    expect(screen.getByText("unavailable")).toBeInTheDocument();
  });

  it("announces the wait while the crews and the tasks are read", async () => {
    mock.reset("crew");
    const real = vi.mocked(fetch).getMockImplementation()!;
    vi.mocked(fetch).mockImplementation(async (input, init) => {
      if (String(input).includes("/api/crew/flow/tasks?")) return new Promise<Response>(() => undefined);
      return real(input, init);
    });
    render(<FlowView />);
    expect(await screen.findByRole("combobox", { name: "Crew" })).toBeVisible();
    expect(await screen.findByRole("status")).toHaveTextContent("Reading tasks");
  });

  it("says no task matches a search, and the chips keep the counts of the whole crew", async () => {
    const { user } = await open("crew");
    await table();
    await user.type(screen.getByRole("searchbox"), "zzzz-nothing");
    expect(await screen.findByText("No tasks match")).toBeVisible();
    const bar = screen.getByRole("group", { name: "Filter tasks" });
    expect(within(bar).getAllByRole("button").map((one) => one.textContent)).toEqual(["All 6", "Needs you 1", "Reviewing 1", "Failed 2", "Passed 1"]);
    expect(screen.queryByText("No tasks yet")).toBeNull();
  });

  it("names a task list that cannot be read and retries it", async () => {
    mock.reset("crew");
    mock.fail("/api/crew/flow/tasks", 1);
    const user = userEvent.setup();
    render(<FlowView />);
    expect(await screen.findByText("Can’t read Flow")).toBeVisible();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await table()).toBeVisible();
    expect(writes()).toHaveLength(0);
  });

  it("shows route.rejected and finding.commit on the task zoom, and propagates LaneDetail finding dismissal back to FlowZoom", async () => {
    mock.reset("crew");
    const user = userEvent.setup();
    render(<FlowZoom id="task-redirect" onBack={() => undefined} />);

    const routeRegion = await screen.findByRole("region", { name: "Route" });
    expect(routeRegion).toHaveTextContent("Rejected");
    expect(routeRegion).toHaveTextContent("opencode");
    expect(routeRegion).toHaveTextContent("not signed in");
    expect(routeRegion).toHaveTextContent("Not signed in on this device.");

    const taskFindings = screen.getByRole("region", { name: "Findings" });
    expect(taskFindings).toHaveTextContent("a41c9e2");
    expect(taskFindings).toHaveTextContent("Unconfirmed");

    await user.click(screen.getByRole("button", { name: /Docs · opencode · DeepSeek V4/ }));
    const laneView = await screen.findByRole("region", { name: "Lane Docs" });
    await user.click(within(laneView).getByRole("button", { name: "Mark as not a problem" }));
    const dialog = screen.getByRole("dialog");
    await user.type(within(dialog).getByRole("textbox", { name: "Reason (optional)" }), "Doc example is intentional.");
    await user.click(within(dialog).getByRole("button", { name: "Mark as not a problem" }));

    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(await within(laneView).findByText(/Doc example is intentional\./)).toBeVisible();

    await user.click(within(laneView).getByRole("button", { name: "Task" }));
    const refreshedFindings = await screen.findByRole("region", { name: "Findings" });
    expect(refreshedFindings).toHaveTextContent("Dismissed");
    expect(refreshedFindings).toHaveTextContent("Doc example is intentional.");
  });
});

describe("the Crew row of the left bar", () => {
  beforeEach(() => useConnection.setState({ crewPreview: false }));

  it("shows Crew without a Preview badge and opens the Crew view on Flow while the service says Crew Preview is on", () => {
    useConnection.setState({ crewPreview: true });
    render(<CrewNavRow route={{ name: "home" }} />);
    const link = screen.getByRole("link", { name: /Crew/ });
    expect(link).not.toHaveTextContent("Preview");
    expect(link).toHaveAttribute("href", "#/crew/flow");
    expect(link).not.toHaveAttribute("aria-current");
  });

  it("is marked current on a Crew page", () => {
    useConnection.setState({ crewPreview: true });
    render(<CrewNavRow route={{ name: "crew", tab: "flow" }} />);
    expect(screen.getByRole("link", { name: /Crew/ })).toHaveAttribute("aria-current", "page");
  });

  it("counts what waits for the person, the Inbox's own number, and draws no count at zero", async () => {
    useConnection.setState({ crewPreview: true });
    mock.reset("crew-merge-gate-waiting");
    const first = render(<CrewNavRow route={{ name: "home" }} />);
    const count = await screen.findByLabelText("1 thing waits for you");
    expect(count).toHaveTextContent("1");
    first.unmount();
    mock.reset("crew-empty");
    render(<CrewNavRow route={{ name: "home" }} />);
    await waitFor(() => expect(urls().some((url) => url.includes("/api/crew/needs-you"))).toBe(true));
    expect(screen.queryByLabelText(/waits? for you|wait for you/)).toBeNull();
  });

  it("draws nothing and asks no route while Crew Preview is off or not known yet", async () => {
    const { container } = render(<CrewNavRow route={{ name: "home" }} />);
    // Real wait: asserts that nothing more happens after a pause; there is no event to wait for.
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(container).toBeEmptyDOMElement();
    expect(urls()).toEqual([]);
  });
});
