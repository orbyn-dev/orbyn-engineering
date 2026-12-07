import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import type { MockApi } from "../../../mock/api";
import type { Project } from "../../api/types";
import { useWorkspace } from "../../product/state/workspace";
import { installMockFetch, setViewportWidth } from "../../test-support";
import { resetSkillsStore } from "./skillsStore";
import { SkillsPage } from "./SkillsPage";

/**
 * kc9-skills-added-group-narrow: the Added from lessons group at 320, 520 and
 * 640 px. The phone layouts (under 600) add the page's Back link, and the grid
 * rules below 800 and 500 are read from the stylesheet source because jsdom
 * lays out no grid.
 */
let mock: MockApi;

const project = { id: "p-app", name: "orbyn-engineering", trusted: true, is_git: true, path: "/fixture/app" } as Project;
const NOTE = "Available to threads on the Default profile through Orbyn's skills tools. Saved in skills-local on this device, not in your repository.";
const DESCRIPTION = "Check where a redirect or returnTo link goes before changing code that follows it.";

/** The CSS with its comments stripped, so a rule match cannot land inside one. */
function stylesheet(path: string): string {
  return readFileSync(join(process.cwd(), path), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
}

/** No inline width or min-width asks a narrow window for room it does not have. */
function expectNoInlineWidthPast(root: ParentNode, width: number) {
  for (const element of root.querySelectorAll<HTMLElement>("[style]")) {
    for (const property of ["width", "minWidth"] as const) {
      const value = element.style[property];
      const pixels = /^(\d+(?:\.\d+)?)px$/.exec(value);
      if (pixels) expect(Number(pixels[1]), `${property}: ${value} in a ${width} px window`).toBeLessThanOrEqual(width);
    }
  }
}

/** The body of the first block with this header, braces balanced. */
function narrowBlock(css: string, header: string): string {
  const at = css.indexOf(header);
  expect(at, header).toBeGreaterThanOrEqual(0);
  const open = css.indexOf("{", at);
  expect(open, `${header} opens a block`).toBeGreaterThanOrEqual(0);
  let depth = 0;
  let end = open;
  for (; end < css.length; end++) {
    if (css[end] === "{") depth++;
    else if (css[end] === "}") {
      depth--;
      if (depth === 0) break;
    }
  }
  return css.slice(open + 1, end);
}

beforeEach(() => {
  resetSkillsStore();
  mock = installMockFetch();
  mock.reset("crew-proposals-approved");
  useWorkspace.setState({ projects: { data: [project], loading: false, error: null } });
  window.location.hash = "#/skills";
});

describe("kc9-skills-added-group-narrow", () => {
  it.each([320, 520, 640])("groups added skills in a collapsible list at %i px and keeps source/count reachable", async (width) => {
    setViewportWidth(width);
    const user = userEvent.setup();
    const { container } = render(<SkillsPage />);

    const heading = await screen.findByRole("heading", { name: /^Added from lessons/ });
    const group = heading.closest(".skills-group") as HTMLElement;
    const toggle = within(group).getByRole("button", { name: /Added from lessons/ });
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(within(toggle).getByText("1")).toBeVisible();
    expect(within(group).queryByText("redirect-checks")).toBeNull();

    await user.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    expect(within(group).getByRole("link", { name: "redirect-checks" })).toHaveAttribute("href", "#/skills/redirect-checks");
    expect(within(group).getByText(DESCRIPTION)).toBeVisible();
    expect(within(group).getByText("Personal")).toBeVisible();
    expect(within(group).getByText(/From 3 lessons in/)).toBeVisible();
    expect(within(group).getByText(NOTE)).toBeVisible();

    await user.click(toggle);
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(within(group).queryByText("redirect-checks")).toBeNull();

    await user.click(toggle);
    const repo = within(group).getByRole("button", { name: "orbyn-engineering" });
    expect(repo).toBeEnabled();
    await user.click(repo);
    expect(window.location.hash).toBe("#/settings/crew/lessons?repo=p-app");

    // The phone layouts (under 600 px) give every Skills page its own way back, since the sidebar is not docked.
    if (width < 600) {
      const back = screen.getByRole("link", { name: "Back to threads" });
      expect(back).toBeVisible();
      expect(back).toHaveAttribute("href", "#/");
    } else {
      expect(screen.queryByRole("link", { name: "Back to threads" })).toBeNull();
    }
    expectNoInlineWidthPast(container, width);
  });

  it("keeps Added from lessons expanded on wide desktop without a collapse toggle", async () => {
    setViewportWidth(1024);
    render(<SkillsPage />);
    const heading = await screen.findByRole("heading", { name: /^Added from lessons/ });
    const group = heading.closest(".skills-group") as HTMLElement;
    expect(within(group).queryByRole("button", { name: /Added from lessons/ })).toBeNull();
    expect(within(group).getByRole("link", { name: "redirect-checks" })).toBeVisible();
    expect(within(group).getByText(NOTE)).toBeVisible();
  });

  it("declares the 800, 640 and 500 px grid steps and the phone padding", () => {
    const css = stylesheet("src/features/skills/skills.css");
    const two = narrowBlock(css, "@media (max-width: 800px)");
    expect(two).toMatch(/\.skills-grid,\s*\.skills-loading\s*\{\s*grid-template-columns: repeat\(2, minmax\(0, 1fr\)\);/);
    const one = narrowBlock(css, "@media (max-width: 500px)");
    expect(one).toMatch(/\.skills-grid,\s*\.skills-loading,\s*\.skills-detail\s*\{\s*grid-template-columns: minmax\(0, 1fr\);/);
    const phone = narrowBlock(css, "@media (max-width: 599px)");
    expect(phone).toMatch(/\.skills-heading\s*\{[^}]*padding: 8px 8px 6px;/);
    expect(phone).toMatch(/\.skills-content,\s*\.skills-detail\s*\{[^}]*padding-left: 16px;[^}]*padding-right: 16px;/);
    const addedNarrow = narrowBlock(css, "@media (max-width: 640px)");
    expect(addedNarrow).toMatch(/\.skills-group-added \.skills-grid\s*\{\s*grid-template-columns: minmax\(0, 1fr\);/);
    expect(addedNarrow).toMatch(/\.skills-filters\s*\{[^}]*flex-direction:\s*column;/);
    expect(addedNarrow).toMatch(/\.skills-search\s*\{[^}]*order:\s*-1;/);
    expect(addedNarrow).toMatch(/\.skills-chip-rail\s*\{[^}]*overflow-x:\s*auto;/);
    const twoWide = narrowBlock(css, "@media (max-width: 1020px)");
    expect(twoWide).toMatch(/\.skills-grid,\s*\.skills-loading\s*\{\s*grid-template-columns: repeat\(2, minmax\(0, 1fr\)\);/);
  });
});
