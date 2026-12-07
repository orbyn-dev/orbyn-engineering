// pr-tb-narrow: the toolbar at about 900 px. jsdom lays nothing out, so the DOM order and words are read from the real
// toolbar and the width rule is read from its stylesheet; the pixels themselves are not measured.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, within } from "@testing-library/react";
import { useState } from "react";
import { describe, expect, it } from "vitest";
import { PullsToolbar } from "./PullsToolbar";
import { defaultSort, noFilters, pullData, type PullFilters } from "../model/pullModel";

function Narrow() {
  const [filters, setFilters] = useState<PullFilters>({ ...noFilters, review: ["review_required"], checks: ["failing"] });
  const [sort, setSort] = useState(defaultSort);
  const [text, setText] = useState("");
  const [tokens, setTokens] = useState(["bug"]);
  return (
    <PullsToolbar
      openCount={4}
      draftCount={1}
      loading={false}
      filters={filters}
      onFilters={setFilters}
      sort={sort}
      onSort={setSort}
      text={text}
      onText={setText}
      tokens={tokens}
      onTokens={setTokens}
      onSubmit={() => undefined}
      projects={[{ id: "pr-tb-narrow-p", name: "orbyn-engineering", color: "blue", count: 2 }]}
      allCount={2}
      authors={["ada"]}
      labels={[{ name: "bug", count: 3 }]}
      shown={2}
      phone={false}
      oneRepo
      has={pullData}
    />
  );
}

describe("the toolbar at a narrow window", () => {
  it("pr-tb-narrow: the search sits in its own row that takes the full width at 900 px, and the pills, selectors and chips keep their words", () => {
    render(<Narrow />);
    const pills = within(screen.getByRole("group", { name: "Quick filters" })).getAllByRole("button");
    expect(pills.map((pill) => pill.textContent)).toEqual(["Open · 4", "Drafts · 1", "Merged", "Closed"]);
    expect(pills[0]).toHaveAttribute("aria-pressed", "true");
    const selectors = [...document.querySelectorAll(".pulls-sels .pulls-sel")].map((one) => one.textContent);
    expect(selectors).toEqual(["All projects", "Filters · 2", "Sort: Updated"]);
    // The search is a child of its own row, apart from the pills.
    const searchRow = document.querySelector(".pulls-searchrow")!;
    expect(within(searchRow as HTMLElement).getByRole("textbox", { name: "Search pull requests" })).toBeInTheDocument();
    expect(searchRow.closest(".pulls-tbp")).toBeNull();
    expect(within(searchRow as HTMLElement).getByText("label:bug")).toBeInTheDocument();
    const chips = within(screen.getByRole("group", { name: "Active filters" }));
    expect([...document.querySelectorAll(".pulls-fchip")].map((one) => one.textContent)).toEqual(["Review: needs my review", "Checks: failing"]);
    expect(chips.getByRole("button", { name: "Clear all" })).toBeInTheDocument();
    // The width rule: at 900 px and under the toolbar wraps and the search row takes the whole line, 36 px high.
    const css = readFileSync(join(process.cwd(), "src/features/pulls/pullsToolbar.css"), "utf8");
    const narrow = /@media \(max-width: 900px\) \{([\s\S]*?)\n\}\n/.exec(css)![1]!;
    expect(narrow).toMatch(/\.pulls-tb \{\s*flex-wrap: wrap;/);
    expect(narrow).toMatch(/\.pulls-tbr \{\s*display: contents;/);
    expect(narrow).toMatch(/\.pulls-searchrow \{\s*flex: 1 0 100%;/);
    expect(narrow).toMatch(/\.pulls-searchrow \.pulls-inp \{\s*height: 36px;/);
  });

  it("left-aligns wrapped selector rows at 768 px and 640 px instead of floating row 2 to the right, while preserving the 599 px phone rails", () => {
    const css = readFileSync(join(process.cwd(), "src/features/pulls/pullsToolbar.css"), "utf8");
    const tablet = /@media \(max-width: 768px\) \{([\s\S]*?)\n\}\n/.exec(css)?.[1] ?? "";
    expect(tablet).toMatch(/\.pulls-tbp\s*\{[^}]*flex-wrap:\s*wrap;/s);
    expect(tablet).toMatch(/\.pulls-sels\s*\{[^}]*flex-wrap:\s*wrap;[^}]*margin-left:\s*0;/s);
    const phone = /@media \(max-width: 599px\) \{([\s\S]*?)\n\}\n/.exec(css)?.[1] ?? "";
    expect(css.indexOf("@media (max-width: 599px)")).toBeGreaterThan(css.indexOf("@media (max-width: 768px)"));
    expect(phone).toMatch(/\.pulls-sels\s*\{[^}]*margin-left:\s*-16px;/s);
  });
});
