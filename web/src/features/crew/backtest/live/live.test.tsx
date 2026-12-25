import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { useWorkspace } from "../../../../product/state/workspace";
import { useConnection } from "../../../../product/state/connection";
import { LiveBacktest } from "./LiveBacktest";
import { tokens } from "./model";
import {
  backtestSettings,
  estimate,
  lane,
  notMeasuredLane,
  posts,
  project,
  run,
  startView,
  stubFetch,
  unsetSettings,
  type Answer,
  type Call,
} from "./support";

let calls: Call[] = [];
let answers: {
  preview: Answer;
  projects: Answer;
  estimate: Answer | ((url: string) => Answer);
  startView: Answer;
  report: Answer;
  start?: Answer | ((body: unknown) => Answer);
  saveSettings?: Answer | ((body: unknown) => Answer);
  stop?: Answer;
};

beforeEach(() => {
  calls = [];
  useConnection.setState({ crewPreview: true });
  answers = {
    preview: { status: 200, body: { enabled: true } },
    projects: { status: 200, body: [project] },
    estimate: { status: 200, body: estimate() },
    startView: { status: 200, body: startView() },
    report: { status: 200, body: run() },
  };
  useWorkspace.setState({ projects: { data: [project], loading: false, error: null } });
  stubFetch(answers, calls);
});

const openReport = (id = "run-4n") => render(<LiveBacktest view="report" id={id} />);

describe("the reviewer backtest on the real 4n + pass 505 routes", () => {
  it("reads the estimate and shows the real size of the backtest", async () => {
    render(<LiveBacktest view="estimate" />);
    expect(await screen.findByText("64 merged pull requests are 30 days old or more.")).toBeInTheDocument();
    expect(screen.getByText("The last 180 days")).toBeInTheDocument();
    expect(screen.getByText(/Outcomes: Measured from the escape log/)).toBeInTheDocument();
    expect(calls.some(({ url }) => url.startsWith("/api/crew/backtest/estimate") && url.includes("project=p-app"))).toBe(true);
  });

  it("says Not measured, never a zero, when the escape log cannot say", async () => {
    answers.estimate = { status: 200, body: estimate({ outcomes_measured: false }) };
    render(<LiveBacktest view="estimate" />);
    expect(await screen.findByText(/Outcomes: Not measured/)).toBeInTheDocument();
    expect(screen.getByText(/the report shows finding counts only, never a zero/)).toBeInTheDocument();
  });

  it("opens the run dialog once, even on a double-click, and Escape closes it", async () => {
    const user = userEvent.setup();
    render(<LiveBacktest view="estimate" />);
    const dialog = await screen.findByRole("dialog", { name: "Run a reviewer backtest" });
    fireEvent(dialog, new Event("cancel", { cancelable: true }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    await user.dblClick(screen.getByRole("button", { name: "Run a backtest" }));
    expect(screen.getAllByRole("dialog")).toHaveLength(1);
  });

  it("keeps Start disabled when no run budget is saved yet, and cancels cleanly", async () => {
    answers.startView = { status: 200, body: startView({ run: null, settings: unsetSettings() }) };
    const user = userEvent.setup();
    render(<LiveBacktest view="estimate" />);
    const dialog = await screen.findByRole("dialog", { name: "Run a reviewer backtest" });
    expect(dialog).toHaveClass("dialog");
    expect(within(dialog).getByRole("button", { name: "Start the backtest" })).toBeDisabled();
    expect(within(dialog).getByText(/No run budget is set, so a backtest can’t start/)).toBeVisible();
    await user.dblClick(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("wires Start the backtest and surfaces 422 Unsupported cleanly without faking a run", async () => {
    const user = userEvent.setup();
    render(<LiveBacktest view="estimate" />);
    const dialog = await screen.findByRole("dialog", { name: "Run a reviewer backtest" });
    const start = within(dialog).getByRole("button", { name: "Start the backtest" });
    expect(start).toBeEnabled();
    await user.click(start);
    expect(await within(dialog).findByText(/no replay engine is connected/i)).toBeVisible();
    expect(posts(calls).some(({ url }) => url === "/api/crew/backtest/start")).toBe(true);
  });

  it("renders the backtest-over-budget dialog and handles Use the last 180 days instead, Raise the budgets, and Run one lane", async () => {
    const user = userEvent.setup();
    const overLanes = [
      { lane: "correctness", engine: "claude", model: "sonnet-5-5", replays: 130, estimated_tokens: 2_600_000 },
      { lane: "correctness", engine: "codex", model: "gpt-5-5", replays: 130, estimated_tokens: 1_820_000 },
    ];
    answers.startView = {
      status: 200,
      body: startView({
        settings: backtestSettings({
          history_days: 365,
          lanes: [
            { lane: "correctness", engine: "claude", model: "sonnet-5-5", kind: "review" },
            { lane: "correctness", engine: "codex", model: "gpt-5-5", kind: "review" },
          ],
          budgets: [
            { engine: "claude", tokens: 1_500_000 },
            { engine: "codex", tokens: 1_000_000 },
          ],
        }),
      }),
    };
    answers.estimate = (url) => {
      if (url.includes("history_days=180")) {
        return {
          status: 200,
          body: estimate({
            history_days: 180,
            eligible_prs: 64,
            lanes: [
              { lane: "correctness", engine: "claude", model: "sonnet-5-5", replays: 64, estimated_tokens: 1_280_000 },
            ],
            over_budget: [],
          }),
        };
      }
      if (url.includes("lane=correctness") && !url.includes("codex")) {
        return {
          status: 200,
          body: estimate({
            history_days: 365,
            eligible_prs: 130,
            lanes: [{ lane: "correctness", engine: "claude", model: "sonnet-5-5", replays: 130, estimated_tokens: 1_400_000 }],
            over_budget: [],
          }),
        };
      }
      return {
        status: 200,
        body: estimate({
          history_days: 365,
          eligible_prs: 130,
          lanes: overLanes,
          over_budget: [
            { engine: "claude", estimated_tokens: 2_600_000, budget_tokens: 1_500_000, over_by_tokens: 1_100_000 },
            { engine: "codex", estimated_tokens: 1_820_000, budget_tokens: 1_000_000, over_by_tokens: 820_000 },
          ],
        }),
      };
    };

    render(<LiveBacktest view="estimate" />);
    const dlg = await screen.findByRole("dialog", { name: /This backtest is over your budget/ });
    expect(within(dlg).getByText("Needs you")).toBeVisible();
    expect(within(dlg).getByText("over by 1.1M tokens")).toBeVisible();
    expect(within(dlg).getByText("over by 820k tokens")).toBeVisible();
    expect(within(dlg).getByText("Use the last 180 days instead")).toBeVisible();
    expect(within(dlg).getByText("Raise the budgets")).toBeVisible();
    expect(within(dlg).getByText("Run one lane")).toBeVisible();

    // Option 1: Use the last 180 days instead updates history_days & re-estimates.
    await user.click(within(dlg).getByRole("button", { name: /^Use the last 180 days$/ }));
    expect(await screen.findByRole("dialog", { name: "Run a reviewer backtest" })).toBeVisible();
    expect(calls.some(({ url }) => url.includes("/api/crew/backtest/estimate") && url.includes("history_days=180"))).toBe(true);

    // Switch back to 365 days via the history selector and test Option 3: Run one lane.
    await user.click(screen.getByLabelText("History window in days"));
    await user.click(screen.getByRole("option", { name: "Last 365 days" }));
    const dlg2 = await screen.findByRole("dialog", { name: /This backtest is over your budget/ });
    await user.click(within(dlg2).getByRole("button", { name: /Run one lane/ }));
    await user.click(within(dlg2).getByRole("button", { name: /^Run one lane$/ }));
    expect(await screen.findByRole("dialog", { name: "Run a reviewer backtest" })).toBeVisible();
    expect(calls.some(({ url }) => url.includes("/api/crew/backtest/estimate") && url.includes("lane=correctness") && url.includes("kind=review"))).toBe(true);
  });

  it("raises budgets via POST /api/crew/backtest/settings from the over-budget dialog", async () => {
    const user = userEvent.setup();
    let raised = false;
    answers.startView = {
      status: 200,
      body: startView({
        settings: backtestSettings({
          history_days: 365,
          lanes: [{ lane: "correctness", engine: "claude", model: "sonnet-5-5", kind: "review" }],
          budgets: [{ engine: "claude", tokens: 1_500_000 }],
        }),
      }),
    };
    answers.saveSettings = () => {
      raised = true;
      return {
        status: 200,
        body: backtestSettings({
          history_days: 365,
          lanes: [{ lane: "correctness", engine: "claude", model: "sonnet-5-5", kind: "review" }],
          budgets: [{ engine: "claude", tokens: 2_600_000 }],
        }),
      };
    };
    answers.estimate = () => ({
      status: 200,
      body: estimate({
        history_days: 365,
        eligible_prs: 130,
        lanes: [{ lane: "correctness", engine: "claude", model: "sonnet-5-5", replays: 130, estimated_tokens: 2_600_000 }],
        over_budget: raised
          ? []
          : [{ engine: "claude", estimated_tokens: 2_600_000, budget_tokens: 1_500_000, over_by_tokens: 1_100_000 }],
      }),
    });
    render(<LiveBacktest view="estimate" />);
    const dlg = await screen.findByRole("dialog", { name: /This backtest is over your budget/ });
    await user.click(within(dlg).getByRole("button", { name: /Raise the budgets/ }));
    await user.click(within(dlg).getByRole("button", { name: /^Raise the budgets$/ }));
    await waitFor(() => expect(posts(calls).some(({ url }) => url === "/api/crew/backtest/settings")).toBe(true));
    expect(await screen.findByRole("dialog", { name: "Run a reviewer backtest" })).toBeVisible();
  });

  it("writes token counts with no stray point", () => {
    expect(tokens(1_500_000)).toBe("1.5M tokens");
    expect(tokens(12_500_000)).toBe("12.5M tokens");
    expect(tokens(2_000_000)).toBe("2M tokens");
    expect(tokens(1_280_000)).toBe("1.28M tokens");
    expect(tokens(396_000)).toBe("396k tokens");
    expect(tokens(1_500)).toBe("1.5k tokens");
  });

  it("says so when nothing is old enough to replay", async () => {
    answers.estimate = { status: 200, body: estimate({ eligible_prs: 0 }) };
    render(<LiveBacktest view="estimate" />);
    expect(await screen.findByText("No merged pull requests are 30 days old or more yet.")).toBeInTheDocument();
  });

  it("offers the run in progress from the estimate", async () => {
    answers.estimate = { status: 200, body: estimate({ running: "run-live" }) };
    render(<LiveBacktest view="estimate" />);
    expect(await screen.findByText(/A backtest is running/)).toBeInTheDocument();
    expect(screen.getByText(/Only one runs at a time: it finishes by itself\./)).toBeVisible();
    expect(screen.getByRole("button", { name: "Open the running backtest" })).toBeEnabled();
  });

  it("reads a run by the id in the hash and shows each lane", async () => {
    openReport();
    expect(await screen.findByText("correctness · claude · sonnet-5-5")).toBeInTheDocument();
    expect(screen.getByText("6 of 9")).toBeInTheDocument();
    expect(screen.getByText("recall 66%")).toBeInTheDocument();
    expect(screen.getByText("6 of 21")).toBeInTheDocument();
    expect(screen.getByText("precision 28%")).toBeInTheDocument();
    expect(screen.getByText("21")).toBeInTheDocument();
    expect(screen.getByText("2 unresolved")).toBeInTheDocument();
    expect(screen.getByText("1.28M tokens")).toBeInTheDocument();
    expect(calls.some(({ url }) => url === "/api/crew/backtest/run-4n/report")).toBe(true);
  });

  it("wires the Stop button on a running report", async () => {
    const user = userEvent.setup();
    answers.report = { status: 200, body: run({ id: "run-live", state: "running", finished_unix: null }) };
    openReport("run-live");
    const stopBtn = await screen.findByRole("button", { name: "Stop" });
    expect(stopBtn).toBeEnabled();
    await user.click(stopBtn);
    expect(posts(calls).some(({ url }) => url === "/api/crew/backtest/run-live/stop")).toBe(true);
    expect(await screen.findByText("You stopped this backtest.")).toBeVisible();
    expect(screen.getByText("Partial")).toBeVisible();
  });

  it("labels the stacked narrow report: the run card first, then a card per lane", async () => {
    openReport();
    expect(await screen.findByText("Outcomes")).toBeInTheDocument();
    expect(screen.getByText("Lanes that scored")).toBeInTheDocument();
    expect(screen.getByText("What it used")).toBeInTheDocument();
    expect(screen.getByText("Escapes caught: 6 of 9 · recall 66%")).toBeInTheDocument();
    expect(screen.getByText("Findings raised: 21 · 2 unresolved")).toBeInTheDocument();
    expect(screen.getByText("Matched an escape: 6 of 21 · precision 28%")).toBeInTheDocument();
  });

  it("keeps every stacked lane cell's column heading in the narrowed table", async () => {
    openReport();
    await screen.findByText("correctness · claude · sonnet-5-5");
    const table = document.querySelector<HTMLElement>(".cx-bt-report .cx-aptb");
    expect(table).not.toBeNull();
    const headings = [...table!.querySelectorAll(":scope > .cx-h")].map((cell) => cell.textContent);
    expect(headings).toEqual(["Lane", "Escapes it would have caught", "Findings raised", "Findings that matched an escape"]);
    const labels = [...table!.querySelectorAll(".cx-bt-narrow")].map((label) => label.textContent ?? "");
    expect(labels).toEqual([
      "Escapes caught: 6 of 9 · recall 66%",
      "Findings raised: 21 · 2 unresolved",
      "Matched an escape: 6 of 21 · precision 28%",
    ]);
    expect(table!.querySelectorAll(".cx-bt-wide")).toHaveLength(6);
  });

  it("hides the header row and shows those labels only in the narrow container and < 640px media", () => {
    const css = readFileSync(join(process.cwd(), "src", "features", "crew", "backtest", "live", "backtest-live.css"), "utf8");
    const [wide = "", narrow = ""] = css.split("@container (max-width: 640px)");
    expect(wide).toMatch(/\.cx-t14pg \.cx-aptb \.cx-bt-narrow \{\s*display: none;/);
    expect(narrow).toMatch(/\.cx-bt-report \.cx-aptb > div\.cx-h \{\s*display: none;/);
    expect(narrow).toMatch(/\.cx-bt-report \.cx-aptb \.cx-bt-wide \{\s*display: none;/);
    expect(narrow).toMatch(/\.cx-bt-report \.cx-aptb \.cx-bt-narrow \{\s*display: block;/);
    expect(css).toContain("@container (max-width: 639px)");
    expect(css).toContain("@media (max-width: 639px)");
    expect(css).toContain(".cx-cwsheet .cx-setrow");
    expect(css).toContain(".cx-cwdlg .cx-aptb");
    expect(css).toContain(".cx-t14pg .cx-bt-estimate.cx-aptb");
  });

  it("states that replay count is not served, never a number, and shows no Planned pill", async () => {
    openReport();
    expect(await screen.findByText("The report route does not serve how many pull requests each lane replayed.")).toBeInTheDocument();
    expect(screen.queryByText(/pull requests replayed/i)).toBeNull();
    expect(screen.queryByText("Planned")).toBeNull();
  });

  it("shows Not measured where the escape log cannot score a lane, never a zero rate", async () => {
    answers.report = { status: 200, body: run({ lanes: [lane(), notMeasuredLane()] }) };
    openReport();
    expect(await screen.findByText("security · opencode · deepseek-v4")).toBeInTheDocument();
    expect(screen.getAllByText("Not measured").length).toBeGreaterThan(0);
    expect(screen.getAllByText("the escape log can’t say").length).toBeGreaterThan(0);
    expect(screen.queryByText("0%")).toBeNull();
  });

  it("shows a stopped run as Partial, in the service's own reason", async () => {
    answers.report = { status: 200, body: run({ state: "stopped", stop_reason: "stopped by the person" }) };
    openReport();
    expect(await screen.findByText("You stopped this backtest.")).toBeInTheDocument();
    expect(screen.getByText("Partial")).toBeInTheDocument();
    expect(screen.getByText(/The counts below are for the pull requests it replayed and no others/)).toBeInTheDocument();
  });

  it("names a budget stop in the service's own reason", async () => {
    answers.report = { status: 200, body: run({ state: "stopped", stop_reason: "token budget spent: codex" }) };
    openReport();
    expect(await screen.findByText(/The token budget was spent for codex/)).toBeInTheDocument();
  });

  it("omits Run again rather than drawing a disabled Planned button", async () => {
    openReport();
    await screen.findByText("correctness · claude · sonnet-5-5");
    expect(screen.queryByRole("button", { name: "Run again" })).toBeNull();
    expect(screen.queryByText("Planned")).toBeNull();
  });

  it("shows the design's rate rule under the table", async () => {
    openReport();
    expect(await screen.findByText(/rate from 5 escapes/)).toBeInTheDocument();
    expect(screen.getByText(/rate from 10 findings/)).toBeInTheDocument();
  });

  it("says so when the frame names no run", async () => {
    render(<LiveBacktest view="report" />);
    expect(await screen.findByText("No backtest to show")).toBeInTheDocument();
    expect(calls.some(({ url }) => url.includes("/report"))).toBe(false);
  });

  it("fails closed when the report cannot be read, and a retry reads again", async () => {
    answers.report = { status: 500, body: { code: "unreadable", message: "The backtest store can’t be read." } };
    const user = userEvent.setup();
    openReport();
    expect(await screen.findByText(/Can’t read the backtest/)).toBeInTheDocument();
    expect(screen.getByText(/unreadable: The backtest store can’t be read/)).toBeInTheDocument();
    answers.report = { status: 200, body: run() };
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText("correctness · claude · sonnet-5-5")).toBeInTheDocument();
  });

  it("draws nothing and reads no backtest route while Crew Preview is off", async () => {
    useConnection.setState({ crewPreview: false });
    const { container } = render(<LiveBacktest view="estimate" />);
    await waitFor(() => expect(container).toBeEmptyDOMElement());
    expect(calls.some(({ url }) => url.includes("/api/crew/preview"))).toBe(false);
    expect(calls.some(({ url }) => url.includes("/api/crew/backtest"))).toBe(false);
  });

  it("loads the project list itself when the shell has not", async () => {
    useWorkspace.setState({ projects: { data: null, loading: false, error: null } });
    render(<LiveBacktest view="estimate" />);
    expect(await screen.findByText("64 merged pull requests are 30 days old or more.")).toBeInTheDocument();
    expect(calls.some(({ url }) => url.startsWith("/api/projects"))).toBe(true);
  });

  it("sends no write to draw: only reads ran", async () => {
    render(<LiveBacktest view="estimate" />);
    await screen.findByText("64 merged pull requests are 30 days old or more.");
    openReport();
    await screen.findByText("correctness · claude · sonnet-5-5");
    expect(posts(calls)).toHaveLength(0);
  });

  it("renders a static project badge on LiveReport even when multiple projects exist", async () => {
    const other = { ...project, id: "p-other", name: "other-repo" };
    answers.projects = { status: 200, body: [project, other] };
    useWorkspace.setState({ projects: { data: [project, other], loading: false, error: null } });
    openReport();
    expect(await screen.findByText("orbyn-engineering")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /orbyn-engineering/ })).toBeNull();
  });

  it("labels check lanes as runs in the LiveEstimate confirmation dialog", async () => {
    answers.startView = {
      status: 200,
      body: startView({
        settings: backtestSettings({
          lanes: [
            { lane: "correctness", engine: "claude", model: "sonnet-5-5", kind: "review" },
            { lane: "checks", engine: "local", model: "ci", kind: "check" },
          ],
          budgets: [
            { engine: "claude", tokens: 2_000_000 },
            { engine: "local", tokens: 0 },
          ],
        }),
      }),
    };
    answers.estimate = {
      status: 200,
      body: estimate({
        lanes: [
          { lane: "correctness", engine: "claude", model: "sonnet-5-5", replays: 64, estimated_tokens: 1_280_000 },
          { lane: "checks", engine: "local", model: "ci", replays: 64, estimated_tokens: 0 },
        ],
      }),
    };
    render(<LiveBacktest view="estimate" />);
    const dialog = await screen.findByRole("dialog", { name: "Run a reviewer backtest" });
    expect(within(dialog).getByText("64 reviews")).toBeInTheDocument();
    expect(within(dialog).getByText("64 runs")).toBeInTheDocument();
  });
});
