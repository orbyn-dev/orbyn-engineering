import { readFileSync } from "node:fs";
import { join } from "node:path";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, it } from "vitest";
import { createIssuesMock, type IssuesMock } from "../../../../mock/issues";
import { applyTheme, useUi } from "../../../product/state/ui";
import { setViewportWidth } from "../../../test-support";
import { IssuesPage } from "../list/IssuesPage";
import { setIssuesApi } from "../api";
import type { IssueList, IssueState, IssueSummary, TrackerKind, TrackerRow } from "../contract";
import { TRACKER_BADGES } from "../model/model";

/** t3gap-issues-list-tracker-menu and t3gap-issues-list-all: five trackers in one list, and five distinguishable badges. */

let prevStyle: string | null = null;
let prevTypography = useUi.getState().typography;
let prevInnerWidth = window.innerWidth;

beforeEach(() => {
  window.location.hash = "#/issues";
  prevStyle = document.documentElement.getAttribute("style");
  prevTypography = useUi.getState().typography;
  prevInnerWidth = window.innerWidth;
});
afterEach(() => {
  setIssuesApi(null);
  window.location.hash = "";
  setViewportWidth(prevInnerWidth);
  useUi.setState({ typography: prevTypography });
  const root = document.documentElement;
  if (prevStyle === null) root.removeAttribute("style");
  else root.setAttribute("style", prevStyle);
});

const KINDS = ["github", "gitlab", "azure_devops", "forgejo", "linear"] as const;
const rows = () => Array.from(document.querySelectorAll(".iss-rows > li")) as HTMLElement[];
const minutesAgo = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();
const OPEN: IssueState = { category: "open", name: "Open" };
const allConnected = (): TrackerRow[] => KINDS.map((tracker) => ({ tracker, connected: true, scope: `${tracker}-scope`, host: null, detail: null }));

const summary = (tracker: TrackerKind, key: string, title: string, minutes: number, over: Partial<IssueSummary> = {}): IssueSummary => ({
  tracker, scope: `${tracker}-scope`, key, display_key: key, title, url: `https://example.test/${key}`, author: { login: "riley" },
  state: OPEN, created_at: minutesAgo(minutes + 3000), updated_at: minutesAgo(minutes), assignees: [], labels: [], comment_count: 0, ...over,
});

it("draws one fixed two-letter badge per tracker, and the five are distinct (GitHub and GitLab are not both GI)", async () => {
  setIssuesApi(createIssuesMock({ trackers: allConnected(), issues: [summary("github", "#1", "A", 5)] }));
  const user = userEvent.setup();
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "A" });
  expect(TRACKER_BADGES).toEqual({ github: "GH", gitlab: "GL", forgejo: "FJ", azure_devops: "AZ", linear: "LN" });
  await user.click(screen.getByRole("button", { name: /^Tracker/ }));
  const menu = await screen.findByRole("dialog", { name: "Tracker" });
  const badges = Array.from(menu.querySelectorAll(".iss-badge")).map((one) => one.textContent);
  expect([...badges].sort()).toEqual(["AZ", "All", "FJ", "GH", "GL", "LN"]);
  expect(new Set(badges).size).toBe(badges.length);
  // Picking GitLab puts its own badge on the toolbar button.
  await user.click(within(menu).getByRole("button", { name: /GitLab/ }));
  await waitFor(() => expect(screen.getByRole("button", { name: /^Tracker/ }).querySelector(".iss-badge")).toHaveTextContent("GL"));
});

it("draws five trackers' rows in one list, newest update first, with the closed wording, and a strip for the tracker that is turned down", async () => {
  const user = userEvent.setup();
  const mock: IssuesMock = createIssuesMock({
    trackers: allConnected(),
    issues: [
      summary("github", "#412", "GitHub newest", 5),
      summary("azure_devops", "1042", "Azure second", 30, { state: { category: "closed", name: "Resolved", close_reason: "completed" }, closed_at: minutesAgo(30) }),
      summary("forgejo", "#7", "Forgejo third", 90),
      summary("linear", "ORB-87", "Linear fourth", 300),
      summary("github", "#377", "GitHub not planned", 600, { state: { category: "closed", name: "Closed", close_reason: "not_planned" }, closed_at: minutesAgo(600) }),
    ],
  });
  const list = mock.list;
  const failed: IssueList["failed"] = [{ tracker: "gitlab", message: "GitLab did not answer." }];
  mock.list = async (...args) => ({ ...(await list(...args)), counts: null, failed });
  setIssuesApi(mock);
  render(<IssuesPage />);
  expect(await screen.findByRole("alert")).toHaveTextContent("GitLab can’t be reached: GitLab did not answer.");
  expect(screen.getByRole("button", { name: "Retry" })).toBeVisible();
  await user.click(await screen.findByRole("button", { name: /^All/ }));
  await waitFor(() => expect(rows()).toHaveLength(5));
  expect(rows().map((row) => row.querySelector(".iss-open")?.textContent)).toEqual(["GitHub newest", "Azure second", "Forgejo third", "Linear fourth", "GitHub not planned"]);
  expect(rows()[1]!.querySelector(".iss-state")).toHaveTextContent("Closed · Resolved");
  expect(rows()[4]!.querySelector(".iss-state")).toHaveTextContent("Closed as not planned");
  expect(within(rows()[2]!).getByText("#7 · Forgejo · opened by riley")).toBeVisible();
  expect(within(rows()[3]!).getByText("ORB-87 · Linear · opened by riley")).toBeVisible();
});

it("says Add the project to read its issues. on the strip of a connected tracker that has no stored scope and nothing in the list, and on no other", async () => {
  const rowsOf = allConnected().map((row) => (row.tracker === "gitlab" ? { ...row, scope: null } : row.tracker === "forgejo" ? { ...row, scope: null } : row));
  setIssuesApi(createIssuesMock({ trackers: rowsOf, issues: [summary("github", "#1", "Only GitHub has rows", 5), summary("forgejo", "#2", "Forgejo has one", 7, { scope: "forgejo-scope" })] }));
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Only GitHub has rows" });
  const lines = (await screen.findAllByRole("status")).filter((one) => one.classList.contains("iss-strip"));
  // GitLab has no scope and no row: told. Forgejo has no stored scope but its rows came, so it reads fine: not told.
  expect(lines).toHaveLength(1);
  expect(lines[0]).toHaveTextContent("GitLab: Add the project to read its issues.");
  expect(screen.queryByRole("alert")).toBeNull();
});

it("UX-580: defines narrow shrinking, separated scope/status wrapping, Connect stacking, and inset focus clearance in issues.css", () => {
  const css = readFileSync(join(process.cwd(), "src/features/issues/issues.css"), "utf8");
  expect(css).toMatch(/\.iss-pop-list,\s*\.iss-panel\s*\{[^}]*min-width:\s*0;[^}]*max-width:\s*100%;[^}]*padding:\s*6px;/s);
  expect(css).toMatch(/\.iss-pick-row\s*\{[^}]*display:\s*flex;[^}]*flex-wrap:\s*wrap;[^}]*min-width:\s*0;[^}]*max-width:\s*100%;/s);
  expect(css).toMatch(/\.iss-pick\s*\{[^}]*min-width:\s*0;[^}]*max-width:\s*100%;/s);
  expect(css).toMatch(/\.iss-pop-list\s*>\s*\.iss-pick\s*\{[^}]*flex:\s*none;[^}]*width:\s*100%;/s);
  expect(css).toMatch(/\.iss-pick-row\s*>\s*\.iss-pick\s*\{[^}]*flex:\s*1\s+1\s+160px;/s);
  expect(css).toMatch(/\.iss-pick-row\s*>\s*\.btn\s*\{[^}]*flex:\s*none;[^}]*max-width:\s*100%;/s);
  expect(css).toMatch(/\.iss-pick:focus-visible,\s*\.iss-pop-foot:focus-visible\s*\{[^}]*outline:\s*2px solid var\(--color-focus\);[^}]*outline-offset:\s*-2px;/s);
  expect(css).toMatch(/\.iss-pick-name\s*\{[^}]*min-width:\s*0;[^}]*max-width:\s*100%;/s);
  expect(css).toMatch(/\.iss-pick-name\s*>\s*\.iss-pick-meta\s*\{[^}]*display:\s*flex;[^}]*flex-wrap:\s*wrap;[^}]*min-width:\s*0;[^}]*max-width:\s*100%;[^}]*white-space:\s*normal;/s);
  expect(css).toMatch(/\.iss-pick-scope\s*\{[^}]*min-width:\s*0;[^}]*max-width:\s*100%;[^}]*overflow-wrap:\s*anywhere;/s);
  expect(css).toMatch(/\.iss-pick-status\s*\{[^}]*flex:\s*none;[^}]*white-space:\s*nowrap;/s);
});

it.each([
  { width: 320, uiSize: 14, expectedZoom: "0.875", phone: true },
  { width: 320, uiSize: 16, expectedZoom: "", phone: true },
  { width: 320, uiSize: 18, expectedZoom: "1.125", phone: true },
  { width: 320, uiSize: 20, expectedZoom: "1.25", phone: true },
  { width: 1400, uiSize: 20, expectedZoom: "1.25", phone: false },
])("UX-580: separates tracker scope and status badge and keeps Connect actions reachable at $width px (UI $uiSize)", async ({ width, uiSize, expectedZoom, phone }) => {
  setViewportWidth(width);
  useUi.setState({ typography: { ...prevTypography, uiSize } });
  applyTheme("light");
  expect(document.documentElement.style.getPropertyValue("zoom")).toBe(expectedZoom);

  setIssuesApi(createIssuesMock({
    trackers: [
      { tracker: "github", connected: true, scope: "orbyn-dev/orbyn-engineering-very-long-repository-name" },
      { tracker: "gitlab", connected: false, scope: null },
      { tracker: "azure_devops", connected: false, scope: null },
      { tracker: "forgejo", connected: true, scope: null },
      { tracker: "linear", connected: true, scope: "ORB" },
    ],
  }));
  const user = userEvent.setup();
  render(<IssuesPage />);
  await screen.findByRole("button", { name: "Login sends people back to /home" });

  await user.click(screen.getByRole("button", { name: phone ? "Filters" : /^Tracker/ }));
  const dialog = await screen.findByRole("dialog", { name: phone ? "Filters" : "Tracker" });
  const group = within(dialog).getByRole("group", { name: "Tracker" });
  expect(group).toHaveClass("iss-pop-list");
  if (phone) expect(dialog).toHaveClass("pulls-sheet");

  const githubBtn = within(group).getByRole("button", { name: /GitHub/ });
  const scopeEl = githubBtn.querySelector(".iss-pick-scope");
  const statusEl = githubBtn.querySelector(".iss-pick-status");
  expect(scopeEl).toHaveTextContent("orbyn-dev/orbyn-engineering-very-long-repository-name");
  expect(statusEl).toHaveTextContent("Connected");
  expect(scopeEl).not.toBe(statusEl);
  expect(githubBtn.querySelector(".iss-pick-meta")).toHaveTextContent("orbyn-dev/orbyn-engineering-very-long-repository-name · Connected");
  expect(githubBtn.querySelector(".iss-pick-sep")).toHaveAttribute("aria-hidden", "true");
  expect(githubBtn).toHaveAccessibleName("GitHub orbyn-dev/orbyn-engineering-very-long-repository-name Connected");

  const connectGitLab = within(group).getByRole("button", { name: "Connect GitLab" });
  expect(connectGitLab.closest(".iss-pick-row")).not.toBeNull();
  expect(within(group).getByRole("button", { name: "Connect Azure DevOps" }).closest(".iss-pick-row")).not.toBeNull();
  await user.click(connectGitLab);
  expect(window.location.hash).toBe("#/settings/source-control?tab=forges");
});
