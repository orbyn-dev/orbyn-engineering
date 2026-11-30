import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { useWorkspace } from "../../../../product/state/workspace";
import { LiveEscapes } from "./LiveEscapes";
import { log, project, stubFetch, type Answer, type Call } from "./support";

let calls: Call[] = [];
let answers: {
  preview: Answer;
  projects: Answer;
  log: Answer;
  logConfirmed: Answer;
  possible: Answer;
  detail: Answer;
  decide: Answer;
  gap: Answer;
};

beforeEach(() => {
  calls = [];
  answers = {
    preview: { status: 200, body: { enabled: true } },
    projects: { status: 200, body: [project] },
    log: { status: 200, body: log() },
    logConfirmed: { status: 200, body: log() },
    possible: { status: 200, body: { project: "p-app", as_of: 1, total: 0, rows: [] } },
    detail: { status: 200, body: { escape: log().rows[0], events: [], truncated: false, check: null } },
    decide: { status: 200, body: log().rows[0] },
    gap: { status: 200, body: log().rows[0] },
  };
  useWorkspace.setState({ projects: { data: [project], loading: false, error: null } });
  stubFetch(answers, calls);
});

describe("the escape table when the shared 460 px rule stacks it", () => {
  it("labels the stacked escape table with its own column words, not the backtest report's", async () => {
    render(<LiveEscapes view="log" />);
    expect(await screen.findByText("When found")).toBeInTheDocument();
    // The escape table's columns are its own words (When found, What escaped, State, Gap, Counts against), not the
    // backtest report's (Lane, Escapes it would have caught, Findings raised, Findings that matched an escape).
    expect(screen.getByText("Gap: Test gap")).toBeInTheDocument();
    expect(screen.getAllByText("Counts against: claude · web/auth")).toHaveLength(2);
    expect(screen.getByText("Gap: Tooling gap")).toBeInTheDocument();
    expect(screen.getByText("Counts against: codex · web/auth")).toBeInTheDocument();
    expect(screen.getByText("Gap: Not set")).toBeInTheDocument();
  });

  it("keeps every stacked cell's column heading in the narrowed table", async () => {
    render(<LiveEscapes view="log" />);
    await screen.findByText("When found");
    const table = document.querySelector<HTMLElement>(".cx-esc-table");
    expect(table).not.toBeNull();
    const headings = [...table!.querySelectorAll(":scope > .cx-h")].map((cell) => cell.textContent);
    expect(headings).toEqual(["When found", "What escaped", "State", "Gap", "Counts against"]);
    // Each cell that does not say itself repeats its column's words in a label the stacked layout shows and the wide one hides.
    const labels = [...table!.querySelectorAll(".cx-esc-narrow")].map((label) => label.textContent ?? "");
    expect(labels).toEqual([
      "Gap: Test gap",
      "Counts against: claude · web/auth",
      "Gap: Tooling gap",
      "Counts against: codex · web/auth",
      "Gap: Not set",
      "Counts against: claude · web/auth",
    ]);
    // The wide table's own cells stay for the wide layout, and are what the stacked breakpoint hides.
    expect(table!.querySelectorAll(".cx-esc-wide")).toHaveLength(9);
  });

  it("hides those labels above the breakpoint and shows them only where the shared rule hides the header row", () => {
    // jsdom runs no container query: the shared rule that hides the header row is .cx-t14pg .cx-aptb>div.cx-h in
    // shared/design.css, and these are the escape-live.css rules that answer it. Read them from their source.
    const css = readFileSync(join(process.cwd(), "src", "features", "crew", "escape", "live", "escape-live.css"), "utf8");
    const [wide = "", stacked = ""] = css.split("@container (max-width: 460px)");
    expect(wide).toMatch(/\.cx-t14pg \.cx-aptb \.cx-esc-narrow \{\s*display: none;/);
    expect(stacked).toMatch(/\.cx-t14pg \.cx-esc-table \.cx-esc-wide \{\s*display: none;/);
    expect(stacked).toMatch(/\.cx-t14pg \.cx-esc-table \.cx-esc-narrow \{\s*display: block;/);
  });
});
