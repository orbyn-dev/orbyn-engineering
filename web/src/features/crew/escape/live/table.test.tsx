import { render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { LiveEscapes } from "./LiveEscapes";
import { setupEscapeTest } from "./support";

beforeEach(() => {
  setupEscapeTest();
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
});
