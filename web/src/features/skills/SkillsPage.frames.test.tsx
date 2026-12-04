// The Skills frames of the Engineer designs (t-skills, t-skills-empty, t-skills-no-match, t-skill). The library the app
// reads carries a name, a category and a description per skill: the frame's version, licence, Used in and Files are not
// in that read, so they are not drawn and not asserted.
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { api } from "../../api/client";
import type { SkillPackStatus } from "../../generated/SkillPackStatus";
import { DRAFT_KEY } from "../../product/state/draftStore";
import { useUi } from "../../product/state/ui";
import { SkillsPage } from "./SkillsPage";
import { resetSkillsStore } from "./skillsStore";

const long = "Design focused contract tests, failing-before regressions or verification of critical properties; use for requested TDD, model checking and verification drift, with practical boundaries and explicit evidence limits.";
const catalog: SkillPackStatus = {
  version: "t-skills", digest: "t-skills", signature_valid: true, source: "/library",
  skills: [
    { name: "orbyn-workflow", category: "Workflow and planning", description: "Route engineering work through investigation, design, implementation and verification.", enabled: true },
    { name: "architect", category: "Engineering practice", description: "Design data shapes, interfaces, ownership, statecharts and module boundaries.", enabled: true },
    { name: "tdd", category: "Engineering practice", description: long, enabled: true },
    { name: "social-content", category: "Social content and visuals", description: "Draft and revise LinkedIn and other social posts.", enabled: true },
  ],
};

beforeEach(() => {
  resetSkillsStore();
  vi.spyOn(api, "skills").mockResolvedValue(catalog);
  window.location.hash = "#/skills";
  window.history.replaceState(null, "");
  useUi.getState().setDraft(DRAFT_KEY, "");
});
afterEach(() => vi.restoreAllMocks());

// A card is a button named by its skill, then its description.
const CARD = /^(orbyn-workflow|architect|tdd|social-content)/;
const cardName = (card: HTMLElement) => CARD.exec(card.textContent ?? "")?.[1];

it("t-skills: the library lists every skill as a card with its description, Built in and its category, under a count and the category filters", async () => {
  render(<SkillsPage />);
  await screen.findByRole("button", { name: /orbyn-workflow/ });
  expect(screen.getByRole("heading", { name: "Skills" })).toBeVisible();
  expect(screen.getByText("4 built in")).toBeVisible();
  const pills = within(screen.getByRole("group", { name: "Filter skills" })).getAllByRole("button").map((button) => button.textContent);
  expect(pills).toEqual(["All", "Workflow and planning", "Engineering practice", "Social content and visuals"]);
  expect(screen.getByRole("button", { name: "All" })).toHaveAttribute("aria-pressed", "true");
  expect(screen.getByRole("textbox", { name: "Search skills" })).toBeVisible();
  const cards = screen.getAllByRole("button", { name: CARD });
  expect(cards.map(cardName)).toEqual(["orbyn-workflow", "architect", "tdd", "social-content"]);
  expect(cards[0]).toHaveTextContent("Route engineering work through investigation, design, implementation and verification.");
  expect(within(cards[0]!).getByText("Built in")).toBeVisible();
  expect(within(cards[0]!).getByText("Workflow and planning")).toBeVisible();
  // A category filter narrows the grid.
  await userEvent.click(screen.getByRole("button", { name: "Engineering practice" }));
  expect(screen.getAllByRole("button", { name: CARD }).map(cardName)).toEqual(["architect", "tdd"]);
  // The frame's Check for updates button and its "from this project" count are not drawn.
  expect(screen.queryByRole("button", { name: "Check for updates" })).toBeNull();
});

it("t-skills-empty: with no skills the header stays and one quiet line says so, with no count, filters or grid", async () => {
  vi.mocked(api.skills).mockResolvedValue({ ...catalog, skills: [] });
  render(<SkillsPage />);
  expect(await screen.findByRole("heading", { name: "Skills" })).toBeVisible();
  expect(screen.getByText("No skills in this workspace yet.")).toBeVisible();
  expect(screen.queryByText(/built in/)).toBeNull();
  expect(screen.queryByRole("group", { name: "Filter skills" })).toBeNull();
  expect(document.querySelector(".skills-grid")).toBeNull();
});

it("t-skills-no-match: a search that matches nothing keeps the filters, says what was searched with a hint and Clear search, and 0 of N", async () => {
  render(<SkillsPage />);
  await screen.findByRole("button", { name: /orbyn-workflow/ });
  await userEvent.type(screen.getByRole("textbox", { name: "Search skills" }), "kubernetes");
  expect(screen.getByRole("status")).toHaveTextContent("No skills match “kubernetes”");
  expect(screen.getByText("Try a skill name or a word from what it does.")).toBeVisible();
  expect(screen.getByText("0 of 4")).toBeVisible();
  expect(screen.getByRole("group", { name: "Filter skills" })).toBeVisible();
  await userEvent.click(screen.getByRole("button", { name: "Engineering practice" }));
  expect(screen.getByRole("status")).toHaveTextContent("No skills match “kubernetes” in Engineering practice");
  await userEvent.click(screen.getByRole("button", { name: "Clear search" }));
  expect(screen.getByRole("textbox", { name: "Search skills" })).toHaveValue("");
  expect(screen.getByRole("button", { name: "Engineering practice" })).toHaveAttribute("aria-pressed", "true");
  await waitFor(() => expect(screen.getByRole("button", { name: /tdd/ })).toBeVisible());
});

it("t-skill: a skill's own page shows its name, Built in and its category, Use in a new thread, and What it does with the whole description", async () => {
  render(<SkillsPage skill="tdd" />);
  expect(await screen.findByRole("heading", { name: "tdd" })).toBeVisible();
  expect(screen.getByText("Built in · Engineering practice")).toBeVisible();
  expect(screen.getByRole("button", { name: "Use in a new thread" })).toBeVisible();
  expect(screen.getByRole("heading", { name: "What it does" })).toBeVisible();
  expect(screen.getByText(long)).toBeVisible();
  // The frame also draws Open folder, Used in and Files, and the version and licence in the subtitle: the read has none of them.
  for (const text of ["Open folder", "Used in", "Files"]) expect(screen.queryByText(text)).toBeNull();
});
