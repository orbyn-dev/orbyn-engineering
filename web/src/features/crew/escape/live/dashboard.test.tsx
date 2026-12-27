import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { escapeReportOf } from "../../../../../mock/escapeReport";
import type { EscapeReport } from "../../../../generated/EscapeReport";
import type { EscapeReportRow } from "../../../../generated/EscapeReportRow";
import { useWorkspace } from "../../../../product/state/workspace";
import { useConnection } from "../../../../product/state/connection";
import { LiveEscapes } from "./LiveEscapes";
import { json, project, stubWidth, type Answer } from "./support";

const AS_OF = 1_793_984_400;
let reports: string[] = [];
let reply: (days: number) => Answer;
let storedWindow = 60;

beforeEach(() => {
  reports = [];
  storedWindow = 60;
  useConnection.setState({ crewPreview: true });
  reply = (days) => ({ status: 200, body: escapeReportOf("figures", days, AS_OF) });
  useWorkspace.setState({ projects: { data: [project], loading: false, error: null } });
  vi.stubGlobal(
    "fetch",
    vi.fn(async (input: string) => {
      const url = String(input);
      if (url.startsWith("/api/projects")) return json({ status: 200, body: [project] });
      if (url.includes("/api/crew/preview")) return json({ status: 200, body: { enabled: true } });
      if (url.includes("/api/crew/escapes/thresholds")) return json({ status: 200, body: { report_days: storedWindow, follow_up_days: 14, min_merges: 10, rate_multiple: 2, stored: false } });
      if (url.includes("/api/crew/escapes/report")) {
        reports.push(url);
        return json(reply(Number(new URL(url, "http://x").searchParams.get("days"))));
      }
      return json({ status: 404, body: { code: "not_found", message: "No such route." } });
    }),
  );
});

afterEach(() => {
  vi.unstubAllGlobals();
});

/** A row of the table, by its first cell's name: its cells in order. */
const cellsOf = (name: string): string[] => {
  const cell = screen.getAllByText(name).map((node) => node.closest("div")).find((node) => node?.parentElement?.classList.contains("cx-aptb"));
  if (!cell) throw new Error(`no row ${name}`);
  const cells: string[] = [];
  for (let next: Element | null = cell; next && cells.length < 5; next = next.nextElementSibling) cells.push(next.textContent ?? "");
  return cells;
};

const withReport = (over: Partial<EscapeReport>, kind: "figures" | "low" | "quiet" = "figures"): ((days: number) => Answer) => (days) => ({ status: 200, body: { ...escapeReportOf(kind, days, AS_OF), ...over } });
const rowOf = (key: string, over: Partial<EscapeReportRow> = {}): EscapeReportRow => ({ key, model: null, merges: 20, possible: 0, confirmed: 2, dismissed: 0, rate: 0.1, low_sample: false, ...over });

describe("the escape Dashboard on the report", () => {
  it("escape-dashboard: reads the report for the log's window, counts the three states apart and draws no project-wide rate", async () => {
    render(<LiveEscapes view="dashboard" />);
    expect(await screen.findByRole("img", { name: "Merges and confirmed escapes per week" })).toBeInTheDocument();
    expect(reports).toHaveLength(1);
    expect(reports[0]).toContain("project=p-app");
    expect(reports[0]).toContain("days=60");
    expect(screen.getByText(/2 possible · 1 dismissed, counted apart and never added/)).toBeInTheDocument();
    expect(screen.getByText(/of 38 merges · last 60 days/)).toBeInTheDocument();
    expect(screen.getAllByText("Rate")).toHaveLength(2);
  });

  it("escape-dashboard: has the columns Merges, Confirmed and Rate, with one row per engine", async () => {
    render(<LiveEscapes view="dashboard" />);
    await screen.findByRole("img", { name: /per week/ });
    expect(cellsOf("claude")).toEqual(["claude", "21", "2", "1 · 1", "9.5%"]);
    expect(cellsOf("codex").slice(0, 3)).toEqual(["codex", "12", "1"]);
    expect(screen.getAllByText("Merges").length).toBeGreaterThan(0);
    expect(screen.queryByText(/overall rate|project rate/i)).toBeNull();
  });

  it("escape-dashboard-figures: draws a bar for every week, oldest first, and the gaps, checks and reverts apart", async () => {
    render(<LiveEscapes view="dashboard" />);
    const chart = await screen.findByRole("img", { name: "Merges and confirmed escapes per week" });
    const bars = Array.from(chart.children).map((node) => node.getAttribute("title"));
    expect(bars).toHaveLength(9);
    expect(bars[0]).toBe("week of 7 Sep: 2 merges, 0 confirmed, 0 possible");
    expect(bars[8]).toBe("week of 2 Nov: 4 merges, 3 confirmed, 1 possible");
    expect(screen.getByText("Week of 26 Oct")).toBeInTheDocument();
    expect(screen.getByText("3 confirmed · 1 possible")).toBeInTheDocument();
    const gaps = screen.getByText("Why it got through").closest("div") as HTMLElement;
    expect(within(gaps).getByText("test gaps")).toBeInTheDocument();
    expect(within(gaps).getByText("Tooling gap")).toBeInTheDocument();
    expect(within(gaps).getByText("Not set")).toBeInTheDocument();
    const checks = screen.getByText("Checks from escapes").closest("div") as HTMLElement;
    expect(within(checks).getByText("Being written")).toBeInTheDocument();
    expect(screen.getByText("of 6 escapes")).toBeInTheDocument();
    expect(screen.getByText("came from a revert, in any state")).toBeInTheDocument();
  });

  it("escape-dashboard-figures: a row with enough merges and no confirmed escape shows 0.0%, one under the minimum shows no rate", async () => {
    render(<LiveEscapes view="dashboard" />);
    await screen.findByRole("img", { name: /per week/ });
    expect(cellsOf("web/app")[4]).toBe("0.0%");
    expect(cellsOf("web/auth")[4]).toBe("21.4%");
    expect(cellsOf("docs/guides")[4]).toBe("Not enough merges yet9 merges of the 10 needed");
  });

  it("escape-dashboard-low-sample: says the page's own banner when the window holds fewer merges than the minimum, and shows no rate", async () => {
    reply = withReport({}, "low");
    render(<LiveEscapes view="dashboard" />);
    expect(await screen.findByText(/Fewer than 10 merges in the last 60 days \(6\)/)).toBeInTheDocument();
    expect(screen.getByText(/of 6 merges · last 60 days · not enough merges yet for a rate/)).toBeInTheDocument();
    expect(cellsOf("claude")[4]).toBe("Not enough merges yet4 merges of the 10 needed");
    expect(cellsOf("codex")[4]).toContain("2 merges of the 10 needed");
    expect(screen.queryByText(/\d%/)).toBeNull();
    expect(screen.getByText(/Weeks with no merges are drawn as zeros/)).toBeInTheDocument();
  });

  it("escape-dashboard-low-sample: draws no banner when the window has the minimum sample", async () => {
    render(<LiveEscapes view="dashboard" />);
    await screen.findByRole("img", { name: /per week/ });
    expect(screen.queryByText(/Fewer than 10 merges/)).toBeNull();
  });

  it("escape-dashboard-cut-list: says how many areas are shown when the report cut the list, and counts the whole window above it", async () => {
    const rows = Array.from({ length: 16 }, (_, index) => rowOf(`area/${index}`, { merges: 100 - index }));
    reply = withReport({ merges: 9870, confirmed: 1412, possible: 3602, dismissed: 531, by_area: { rows, truncated: true } });
    render(<LiveEscapes view="dashboard" />);
    expect(await screen.findByText("Showing the 16 busiest areas. More areas had merges.")).toBeInTheDocument();
    expect(screen.getByText(/of 9,870 merges · last 60 days. These totals count every area, cut or not/)).toBeInTheDocument();
    expect(screen.getByText("1,412")).toBeInTheDocument();
    expect(screen.queryByText(/Showing the \d+ busiest engines/)).toBeNull();
  });

  it("escape-dashboard-cut-list: each list with its own cut says so with its own noun", async () => {
    reply = withReport({ by_engine: { rows: [rowOf("claude")], truncated: true }, by_lane: { rows: [rowOf("review", { merges: null, rate: null, low_sample: true })], truncated: true } });
    render(<LiveEscapes view="dashboard" />);
    expect(await screen.findByText("Showing the 1 busiest engines. More engines had merges.")).toBeInTheDocument();
    expect(screen.getByText("Showing the 1 busiest lanes. More lanes had escapes.")).toBeInTheDocument();
    expect(screen.queryByText(/busiest areas/)).toBeNull();
  });

  it("escape-dashboard-cut-list: names engine and model groups, and does not claim more engines, when the engine list holds model rows", async () => {
    reply = withReport({ by_engine: { rows: [rowOf("claude"), { ...rowOf("claude", { merges: null, rate: null, low_sample: true }), model: "opus" }], truncated: true } });
    render(<LiveEscapes view="dashboard" />);
    expect(await screen.findByText("Showing the 2 busiest engine and model groups. More groups were left out.")).toBeInTheDocument();
    expect(screen.queryByText(/More engines had merges/)).toBeNull();
  });

  it("escape-dashboard-stored: the report mock takes the stored minimum, and the 90 day groups match its weeks", () => {
    const stored = escapeReportOf("figures", 60, AS_OF, 20);
    expect(stored.min_merges).toBe(20);
    expect(stored.by_engine.rows.find((row) => row.key === "codex")).toMatchObject({ merges: 12, rate: null, low_sample: true });
    const wide = escapeReportOf("figures", 90, AS_OF);
    const sum = (key: "possible" | "confirmed") => wide.by_engine.rows.reduce((total, row) => total + row[key], 0);
    expect([sum("confirmed"), sum("possible")]).toEqual([wide.confirmed, wide.possible]);
    expect(wide.gaps.test_gap + wide.gaps.tooling_gap + wide.gaps.unset).toBe(wide.confirmed);
  });

  it("escape-dashboard-weeks: the chart's description gives every week's merges to assistive technology", async () => {
    render(<LiveEscapes view="dashboard" />);
    const chart = await screen.findByRole("img", { name: /per week/ });
    const description = document.getElementById(chart.getAttribute("aria-describedby") ?? "")?.textContent ?? "";
    expect(description.match(/Week of/g)).toHaveLength(9);
    expect(description).toContain("4 merges, 3 confirmed, 1 possible");
  });

  it("escape-dashboard-model-lane: groups a model under its engine, and reads Not measured on merges and rate where merges are not recorded", async () => {
    reply = withReport({
      by_engine: {
        rows: [
          rowOf("claude", { merges: 21, possible: 1, confirmed: 2, dismissed: 1, rate: 2 / 21 }),
          rowOf("codex", { merges: 12, possible: 1, confirmed: 1, rate: 1 / 12 }),
          rowOf("claude", { model: "Sonnet 5.5", merges: null, possible: 1, confirmed: 1, dismissed: 1, rate: null, low_sample: true }),
          rowOf("codex", { model: "GPT-5.5", merges: null, possible: 1, confirmed: 1, rate: null, low_sample: true }),
        ],
        truncated: false,
      },
      by_lane: {
        rows: [rowOf("review", { merges: null, possible: 1, confirmed: 2, rate: null, low_sample: true }), rowOf("unknown", { merges: null, possible: 0, confirmed: 1, rate: null, low_sample: true })],
        truncated: false,
      },
    });
    render(<LiveEscapes view="dashboard" />);
    expect(await screen.findByText("By engine and model")).toBeInTheDocument();
    expect(cellsOf("claude")).toEqual(["claude", "21", "2", "1 · 1", "9.5%"]);
    expect(cellsOf("Sonnet 5.5")).toEqual(["Sonnet 5.5", "Not measured", "1", "1 · 1", "Not measured"]);
    // Sonnet sits straight under claude, ahead of codex: the model rows are grouped under their engine.
    const order = screen.getAllByText(/^(claude|Sonnet 5\.5|codex|GPT-5\.5)$/).map((node) => node.textContent);
    expect(order).toEqual(["claude", "Sonnet 5.5", "codex", "GPT-5.5"]);
    expect(screen.getByText("By lane")).toBeInTheDocument();
    expect(cellsOf("Unknown")).toEqual(["Unknown", "Not measured", "1", "0 · 0", "Not measured"]);
    expect(screen.getByText("Why merges and rate read Not measured")).toBeInTheDocument();
  });

  it("escape-dashboard-window: offers only 30, 60 and 90 days, asks again for the one pressed and replaces the figures", async () => {
    const user = userEvent.setup();
    render(<LiveEscapes view="dashboard" />);
    await screen.findByText(/of 38 merges · last 60 days/);
    expect(screen.getByRole("button", { name: "60 days" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getAllByRole("button", { name: /days$/ })).toHaveLength(3);
    await user.click(screen.getByRole("button", { name: "90 days" }));
    expect(await screen.findByText(/last 90 days/)).toBeInTheDocument();
    expect(reports.at(-1)).toContain("days=90");
    expect(screen.queryByText(/last 60 days/)).toBeNull();
    expect(screen.getByText(/14 weeks, each starting on a UTC Monday/)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "90 days" })).toHaveAttribute("aria-pressed", "true");
  });

  it("escape-dashboard-window: carries the log's stored window when the report takes it", async () => {
    storedWindow = 30;
    render(<LiveEscapes view="dashboard" />);
    await screen.findByText(/last 30 days/);
    await waitFor(() => expect(reports).toHaveLength(1));
    expect(reports[0]).toContain("days=30");
  });

  it("escape-dashboard-loading: holds placeholders while the report is read, keeps nothing of the other window and keeps the switch usable", async () => {
    const user = userEvent.setup();
    render(<LiveEscapes view="dashboard" />);
    await screen.findByText(/of 38 merges · last 60 days/);
    reply = () => "never";
    await user.click(screen.getByRole("button", { name: "90 days" }));
    expect(await screen.findByText("Reading the last 90 days")).toBeInTheDocument();
    expect(screen.queryByText(/of 38 merges/)).toBeNull();
    expect(screen.queryByText("Merges and escapes by week")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "90 days" })).toHaveAttribute("aria-pressed", "true");
    reply = (days) => ({ status: 200, body: escapeReportOf("figures", days, AS_OF) });
    await user.click(screen.getByRole("button", { name: "30 days" }));
    expect(await screen.findByText(/last 30 days/)).toBeInTheDocument();
  });

  it("escape-dashboard-refused: a log window the report does not take marks no window, sends no read and offers 60 days", async () => {
    storedWindow = 45;
    const user = userEvent.setup();
    render(<LiveEscapes view="dashboard" />);
    expect(await screen.findByText(/No window chosen/)).toBeInTheDocument();
    expect(screen.getByText(/This project’s log window is 45 days, which the report does not take/)).toBeInTheDocument();
    for (const button of screen.getAllByRole("button", { name: /^(30|60|90) days$/ })) expect(button).toHaveAttribute("aria-pressed", "false");
    expect(reports).toHaveLength(0);
    expect(screen.getAllByText("Shown once a window is chosen").length).toBeGreaterThan(0);
    await user.click(screen.getByRole("button", { name: "Show 60 days" }));
    expect(await screen.findByText(/last 60 days/)).toBeInTheDocument();
    expect(reports).toHaveLength(1);
  });

  it("escape-dashboard-empty: one line, not an empty chart, when the window has no merge, and it offers the longer window", async () => {
    const user = userEvent.setup();
    reply = (days) => ({
      status: 200,
      body: days === 90
        ? escapeReportOf("figures", 90, AS_OF)
        : { ...escapeReportOf("quiet", days, AS_OF), merges: 0, weeks: escapeReportOf("quiet", days, AS_OF).weeks.map((week) => ({ ...week, merges: 0 })), by_engine: { rows: [], truncated: false }, by_area: { rows: [], truncated: false } },
    });
    render(<LiveEscapes view="dashboard" />);
    expect(await screen.findByText("No merges in the last 60 days")).toBeInTheDocument();
    expect(screen.queryByRole("img", { name: /per week/ })).toBeNull();
    expect(screen.queryByText("By engine")).toBeNull();
    await user.click(screen.getByRole("button", { name: "Show 90 days" }));
    expect(await screen.findByRole("img", { name: /per week/ })).toBeInTheDocument();
  });

  it("escape-dashboard-empty: merges and no escape is figures with zero escapes and a rate of 0.0% where the sample is enough", async () => {
    reply = withReport({ by_engine: { rows: [rowOf("claude", { merges: 30, confirmed: 0, rate: 0 })], truncated: false } }, "quiet");
    render(<LiveEscapes view="dashboard" />);
    await screen.findByRole("img", { name: /per week/ });
    expect(cellsOf("claude")[4]).toBe("0.0%");
    expect(screen.queryByText(/No merges in the last/)).toBeNull();
  });

  it("escape-dashboard-error: a damaged log fails closed with dashes, copies the error and reads again on Try again", async () => {
    const user = userEvent.setup();
    const write = vi.fn(async () => undefined);
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText: write } });
    reply = () => ({ status: 500, body: { code: "unreadable", message: "The escape log on this device can’t be read." } });
    render(<LiveEscapes view="dashboard" />);
    expect(await screen.findByText(/Can’t read the report/)).toBeInTheDocument();
    expect(screen.getByText(/Nothing was changed, and no escape was counted or removed/)).toBeInTheDocument();
    expect(screen.getAllByText("—").length).toBeGreaterThan(0);
    expect(screen.getAllByText("Not shown while the report can’t be read").length).toBeGreaterThan(0);
    expect(screen.queryByText(/^0$/)).toBeNull();
    await user.click(screen.getByRole("button", { name: "Copy the error" }));
    expect(write).toHaveBeenCalledWith("unreadable: The escape log on this device can’t be read.");
    reply = (days) => ({ status: 200, body: escapeReportOf("figures", days, AS_OF) });
    await user.click(screen.getByRole("button", { name: "Try again" }));
    expect(await screen.findByText(/of 38 merges/)).toBeInTheDocument();
    await waitFor(() => expect(screen.queryByText(/Can’t read the report/)).toBeNull());
  });

  it("escape-dashboard-error: an unknown project reads as not on this device", async () => {
    reply = () => ({ status: 404, body: { code: "not_found", message: "No such project on this device." } });
    render(<LiveEscapes view="dashboard" />);
    expect(await screen.findByText(/This project is not on this device/)).toBeInTheDocument();
  });

  it("escape-dashboard-narrow: below 640 px each engine and area is a card with the same facts as its row", async () => {
    stubWidth(600);
    render(<LiveEscapes view="dashboard" />);
    expect(await screen.findByText("21 merges · rate 9.5%")).toBeInTheDocument();
    expect(screen.getByText("2 confirmed")).toBeInTheDocument();
    expect(screen.getByText("5 merges · Not enough merges yet (5 of the 10 needed)")).toBeInTheDocument();
    expect(document.querySelector(".cx-aptb")).toBeNull();
    expect(screen.getByText("of 6 escapes")).toBeInTheDocument();
  });

  it("escape-dashboard: draws nothing and reads no report while Crew Preview is off", async () => {
    useConnection.setState({ crewPreview: false });
    const { container } = render(<LiveEscapes view="dashboard" />);
    await waitFor(() => expect(container.textContent).toBe(""));
    expect(reports).toHaveLength(0);
  });

  it("swallows async clipboard rejection when clicking Copy the error", async () => {
    const user = userEvent.setup();
    const rejected = vi.fn().mockRejectedValue(new Error("permission denied"));
    vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText: rejected } });
    reply = () => ({ status: 500, body: { code: "unreadable", message: "Broken log." } });
    render(<LiveEscapes view="dashboard" />);
    await user.click(await screen.findByRole("button", { name: "Copy the error" }));
    expect(rejected).toHaveBeenCalledWith("unreadable: Broken log.");
  });

  it("styles active WindowSwitch buttons in .cx-cwseg and marks only the chosen range pressed (UX-216)", async () => {
    const css = readFileSync(resolve(__dirname, "../../shared/design.css"), "utf8");
    expect(css).toMatch(/\.cx-cwseg\s+span\s*,\s*\.cx-cwseg\s+a\s*,\s*\.cx-cwseg\s+button\s*\{/);
    expect(css).toMatch(/\.cx-cwseg\s+button\.cx-on/);
    expect(css).toMatch(/\.cx-cwseg\s+button\[aria-pressed="true"\]/);

    const user = userEvent.setup();
    render(<LiveEscapes view="dashboard" />);
    await screen.findByText(/of 38 merges/);
    const group = screen.getByRole("group", { name: "Window" });
    const b30 = within(group).getByRole("button", { name: "30 days" });
    const b60 = within(group).getByRole("button", { name: "60 days" });
    const b90 = within(group).getByRole("button", { name: "90 days" });
    expect(b60).toHaveClass("cx-on");
    expect(b60).toHaveAttribute("aria-pressed", "true");
    expect(b30).not.toHaveClass("cx-on");
    expect(b90).not.toHaveClass("cx-on");

    await user.click(b90);
    await waitFor(() => expect(b90).toHaveClass("cx-on"));
    expect(b90).toHaveAttribute("aria-pressed", "true");
    expect(b60).not.toHaveClass("cx-on");
    expect(b60).toHaveAttribute("aria-pressed", "false");
  });

  it("uses theme-independent bottom-segment wording in the weekly escapes legend and keeps weekly text counts (UX-482)", async () => {
    render(<LiveEscapes view="dashboard" />);
    await screen.findByText(/of 38 merges/);
    const chart = screen.getByRole("img", { name: "Merges and confirmed escapes per week" });
    const describedById = chart.getAttribute("aria-describedby");
    expect(describedById).toBeTruthy();
    const description = document.getElementById(describedById!);
    expect(description?.textContent).toMatch(/confirmed/);
    expect(screen.getByText(/the bottom segment is its confirmed escapes/)).toBeInTheDocument();
    expect(document.body.textContent).not.toMatch(/dark part/i);
  });
});
