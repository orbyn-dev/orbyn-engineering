import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it } from "vitest";
import { PullsToolbar } from "../PullsToolbar";
import { defaultSort, noFilters, pullData } from "../../model/pullModel";

const PULLS_CSS = readFileSync(join(process.cwd(), "src/features/pulls/pulls.css"), "utf8");
const TOOLBAR_CSS = readFileSync(join(process.cwd(), "src/features/pulls/pullsToolbar.css"), "utf8");

function ToolbarInPage({
  projectId = null,
  repoId = null,
  initialTokens = [] as string[],
}: {
  projectId?: string | null;
  repoId?: string | null;
  initialTokens?: string[];
}) {
  const [filters, setFilters] = useState({ ...noFilters, project: projectId });
  const [selectedRepo, setSelectedRepo] = useState<string | null>(repoId);
  const [sort, setSort] = useState(defaultSort);
  const [text, setText] = useState("");
  const [tokens, setTokens] = useState(initialTokens);
  return (
    <div className="pulls-page">
      <PullsToolbar
        openCount={8}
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
        projects={[
          { id: "p1", name: "extremely-long-monorepo-workspace-name-for-reviews", color: "blue", count: 8 },
        ]}
        allCount={8}
        repositories={[
          { id: "r1", name: "very-long-repository-service-backend-monorepo", color: "blue", count: 5 },
          { id: "r2", name: "docs", color: "green", count: 3 },
        ]}
        selectedRepo={selectedRepo}
        onSelectRepo={setSelectedRepo}
        authors={["ada", "grace"]}
        labels={[{ name: "bug", count: 3 }]}
        shown={8}
        phone={false}
        oneRepo={false}
        has={pullData}
      />
    </div>
  );
}

describe("UX-594: pull requests toolbar wrapping and non-overlap", () => {
  it("queries .pulls-page container width instead of viewport 900px so docked sidebar and UI zoom wrap cleanly without CSS reordering", () => {
    expect(PULLS_CSS).toMatch(/\.pulls-page\s*\{[^}]*container:\s*pulls-page\s*\/\s*inline-size;/s);
    expect(TOOLBAR_CSS).not.toMatch(/@media\s*\(max-width:\s*900px\)/);
    expect(TOOLBAR_CSS).not.toMatch(/@media\s*\(max-width:\s*768px\)/);

    const containerMatch = TOOLBAR_CSS.match(/@container pulls-page \(max-width:\s*920px\)\s*\{([\s\S]*?)\n\}/);
    expect(containerMatch).not.toBeNull();
    const containerBlock = containerMatch![1]!;
    expect(containerBlock).toMatch(/\.pulls-tbr\s*\{\s*display:\s*contents;\s*\}/);
    expect(containerBlock).toMatch(/\.pulls-searchrow\s*\{\s*flex:\s*1 0 100%;\s*\}/);
    expect(containerBlock).toMatch(/\.pulls-sels\s*\{\s*margin-left:\s*0;\s*\}/);
    expect(containerBlock).not.toMatch(/\border\s*:/);
  });

  it("prevents Search from collapsing underneath selectors and truncates long selector labels", () => {
    expect(TOOLBAR_CSS).toMatch(/\.pulls-tb\s*\{[^}]*flex-wrap:\s*wrap;/s);
    expect(TOOLBAR_CSS).toMatch(/\.pulls-tbr\s*\{[^}]*flex-wrap:\s*wrap;[^}]*max-width:\s*100%;/s);
    expect(TOOLBAR_CSS).toMatch(/\.pulls-searchrow\s*\{[^}]*flex:\s*1 0 210px;[^}]*min-width:\s*min\(210px,\s*100%\);/s);
    expect(TOOLBAR_CSS).toMatch(/\.pulls-sels\s*\{[^}]*flex-wrap:\s*wrap;[^}]*max-width:\s*100%;/s);
    expect(TOOLBAR_CSS).toMatch(/\.pulls-sel\s*\{[^}]*max-width:\s*100%;/s);
    expect(TOOLBAR_CSS).toMatch(/\.pulls-sel-label\s*\{[^}]*min-width:\s*0;[^}]*overflow:\s*hidden;[^}]*text-overflow:\s*ellipsis;/s);
    expect(TOOLBAR_CSS).toMatch(/\.pulls-fld:has\(\.pulls-tok\)\s*\{[^}]*width:\s*auto;/s);
    expect(TOOLBAR_CSS).toMatch(/@media \(max-width:\s*599px\)\s*\{[\s\S]*?\.pulls-tbr\s*\{\s*display:\s*contents;\s*\}/);
  });

  it("keeps DOM and Shift+Tab keyboard order aligned across quick filters, Search, Project, Repository, Filters, and Sort", async () => {
    const user = userEvent.setup();
    const longProject = "extremely-long-monorepo-workspace-name-for-reviews";
    const longRepo = "very-long-repository-service-backend-monorepo";
    render(<ToolbarInPage projectId="p1" repoId="r1" />);

    const closed = screen.getByRole("button", { name: "Closed" });
    const search = screen.getByRole("textbox", { name: "Search pull requests" });
    const projectBtn = screen.getByRole("button", { name: longProject });
    const repoBtn = screen.getByRole("button", { name: longRepo });
    const filtersBtn = screen.getByRole("button", { name: "Filters" });
    const sortBtn = screen.getByRole("button", { name: "Sort: Updated" });

    expect(projectBtn).toHaveAttribute("title", longProject);
    expect(projectBtn.querySelector(".pulls-sel-label")).toHaveTextContent(longProject);
    expect(repoBtn).toHaveAttribute("title", longRepo);
    expect(repoBtn.querySelector(".pulls-sel-label")).toHaveTextContent(longRepo);

    const ordered = [closed, search, projectBtn, repoBtn, filtersBtn, sortBtn];
    for (let i = 0; i < ordered.length - 1; i++) {
      expect(ordered[i]!.compareDocumentPosition(ordered[i + 1]!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    }

    // Reproduces UX-594: open Project, dismiss with Shift+Tab, focus lands on Search pull requests.
    projectBtn.focus();
    await user.keyboard("{Enter}");
    expect(screen.getByRole("menu", { name: "Project" })).toBeInTheDocument();
    await user.keyboard("{Shift>}{Tab}{/Shift}");
    expect(search).toHaveFocus();
  });

  it("preserves non-overlapping DOM order when active search tokens are present", async () => {
    const user = userEvent.setup();
    render(<ToolbarInPage initialTokens={["bug", "urgent"]} />);
    const search = screen.getByRole("textbox", { name: "Search pull requests" });
    const clear = screen.getByRole("button", { name: "Clear search" });
    const projectBtn = screen.getByRole("button", { name: "All projects" });

    expect(search.compareDocumentPosition(clear) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(clear.compareDocumentPosition(projectBtn) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();

    projectBtn.focus();
    await user.keyboard("{Shift>}{Tab}{/Shift}");
    expect(clear).toHaveFocus();
    await user.keyboard("{Shift>}{Tab}{/Shift}");
    expect(search).toHaveFocus();
  });
});
