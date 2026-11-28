import { expect, test, type Locator, type Page, type Response } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { startProject, threadIdOf, type PullFixture, type Service } from "./service";

/** The pull request surface through the real service and a stand-in `gh` that keeps state. */

const PATCH = "@@ -1,2 +1,3 @@\n keep\n-old\n+new\n+more";
const fixtures: PullFixture[] = [
  {
    number: 1,
    title: "First layer",
    createdAt: "2026-08-01T00:00:00Z",
    body: "Why this exists.",
    headRefName: "feat-one",
    baseRefName: "main",
    author: { login: "ada" },
    labels: [{ name: "bug" }],
    reviewDecision: "APPROVED",
    statusCheckRollup: [{ conclusion: "SUCCESS", status: "COMPLETED" }],
    checks: [
      { name: "unit", state: "SUCCESS", bucket: "pass", link: "https://example.com/1", workflow: "CI", description: "" },
      { name: "fork", state: "PENDING", bucket: "pending", link: "https://github.com/o/r/actions/runs/555", workflow: "CI", description: "Awaiting approval" },
    ],
    issueComments: [{ id: 11, body: "Looks close.", user: { login: "grace" }, created_at: "2026-10-01T00:00:00Z" }],
    threads: [
      {
        id: "T_1",
        isResolved: false,
        path: "src/a.ts",
        line: 2,
        comments: { nodes: [{ databaseId: 21, body: "Rename this.", author: { login: "grace" }, createdAt: "2026-10-01T00:00:00Z" }] },
      },
    ],
    timeline: [
      { id: 31, event: "labeled", actor: { login: "ada" }, created_at: "2026-10-01T00:00:00Z" },
      { id: 32, event: "reviewed", user: { login: "grace" }, submitted_at: "2026-10-02T00:00:00Z" },
    ],
    files: [
      { filename: "src/a.ts", status: "modified", additions: 2, deletions: 1, patch: PATCH },
      { filename: "src/b.ts", status: "added", additions: 1, deletions: 0, patch: "@@ -0,0 +1 @@\n+b" },
    ],
    // GitHub's own state: the viewer marked the first file viewed on GitHub itself.
    viewed: ["src/a.ts"],
    commits: [
      {
        sha: "a1b2c3d4e5f6",
        commit: { message: "Rename the helper\n\nWith more detail.", committer: { date: "2026-10-01T00:00:00Z" } },
        author: { login: "ada" },
        files: [{ filename: "src/a.ts", status: "modified", additions: 2, deletions: 1, patch: PATCH }],
      },
      {
        sha: "f6e5d4c3b2a1",
        commit: { message: "Add the second file", committer: { date: "2026-10-02T00:00:00Z" } },
        author: { login: "grace" },
        files: [{ filename: "src/b.ts", status: "added", additions: 1, deletions: 0, patch: "@@ -0,0 +1 @@\n+b" }],
      },
    ],
  },
  { number: 2, title: "Second layer", createdAt: "2026-08-02T00:00:00Z", headRefName: "feat-two", baseRefName: "feat-one", isDraft: true, author: { login: "grace" }, labels: [{ name: "docs" }] },
  // The viewer is asked to review it, so its page offers the review.
  { number: 3, title: "Unrelated fix", createdAt: "2026-08-03T00:00:00Z", headRefName: "fix-three", author: { login: "ada" }, reviewers: ["me"] },
  { number: 4, title: "Old idea", createdAt: "2026-08-04T00:00:00Z", headRefName: "old-four", state: "CLOSED", author: { login: "ada" } },
  { number: 5, title: "Shipped work", createdAt: "2026-08-05T00:00:00Z", headRefName: "shipped-five", state: "MERGED", author: { login: "ada" } },
  {
    number: 6,
    title: "Marked later",
    createdAt: "2026-08-06T00:00:00Z",
    headRefName: "feat-six",
    state: "MERGED",
    author: { login: "ada" },
    files: [
      { filename: "src/g.ts", status: "modified", additions: 2, deletions: 1, patch: PATCH },
      { filename: "src/h.ts", status: "added", additions: 1, deletions: 0, patch: "@@ -0,0 +1 @@\n+h" },
    ],
  },
];

let service: Service;
let projectId = "";
let ambientForgeCalls = "";

const detail = (page: Page, title: string) => page.getByRole("article", { name: title });
const openPull = async (page: Page, title: string) => {
  await page.goto(`${service.page}#/pulls`);
  await page.getByRole("button", { name: new RegExp(title) }).click();
  await expect(detail(page, title)).toBeVisible();
  return detail(page, title);
};
/** Shows the side panel, with its tabs, unless the window is already wide enough to have it open. */
const openPanel = async (page: Page) => {
  const toggle = page.getByRole("button", { name: "Show side panel", exact: true });
  await expect(toggle).toBeVisible();
  if ((await toggle.getAttribute("aria-pressed")) !== "true") await toggle.click();
};
const moreAction = async (page: Page, article: Locator, name: string) => {
  await article.getByRole("button", { name: "More actions" }).click();
  await page.getByRole("menuitem", { name }).click();
};

test.beforeAll(async () => {
  const ambientBin = test.info().outputPath("ambient-forges");
  mkdirSync(ambientBin, { recursive: true });
  ambientForgeCalls = join(ambientBin, "calls.jsonl");
  writeFileSync(ambientForgeCalls, "");
  // Quick sentinels stand in for ambient tools, so the regression never probes an installed forge CLI.
  for (const program of ["glab", "az", "tea"]) {
    const script = `import { appendFileSync } from "node:fs";\nappendFileSync(${JSON.stringify(ambientForgeCalls)}, JSON.stringify({ program: ${JSON.stringify(program)}, args: process.argv.slice(2) }) + "\\n");\nprocess.exit(1);\n`;
    if (process.platform === "win32") {
      writeFileSync(join(ambientBin, `${program}.mjs`), script);
      writeFileSync(join(ambientBin, `${program}.cmd`), `@echo off\r\nnode "%~dp0${program}.mjs" %*\r\n`);
    } else {
      writeFileSync(join(ambientBin, program), `#!/usr/bin/env node\n${script}`, { mode: 0o755 });
    }
  }
  ({ service, projectId } = await startProject({ fakeEngines: true, forge: fixtures, path: [ambientBin] }));
});
test.afterAll(() => service.stop());
test.beforeEach(({ page }) => page.setViewportSize({ width: 1500, height: 1000 }));

test("the GitHub fixture keeps unselected ambient forge CLIs out of discovery", async () => {
  const forges = await service.api<{ id: string; signed_in: boolean; viewer: string | null }[]>("GET", "/api/forges");
  expect(forges.find((forge) => forge.id === "github")).toMatchObject({ signed_in: true, viewer: "me" });
  expect(readFileSync(ambientForgeCalls, "utf8")).toBe("");
});

test("the list filters by author, label, checks and draft, and by a label typed in the search", async ({ page }) => {
  await page.goto(`${service.page}#/pulls`);
  const rows = page.locator(".pull-rows > li");
  await expect(rows).toHaveCount(3);
  const panel = page.getByRole("dialog", { name: "Filters" });
  /** A popover is hidden from the page at once but only leaves the DOM when its fade is over. */
  const popovers = page.locator(".pulls-pop");
  /** Opens Filters, runs the change, and closes it again with Escape. */
  const inPanel = async (change: () => Promise<void>) => {
    await page.getByRole("button", { name: /^Filters/ }).click();
    await change();
    await page.keyboard.press("Escape");
    await expect(popovers).toHaveCount(0);
  };
  const tick = (name: string) => inPanel(() => panel.getByRole("checkbox", { name: new RegExp(`^${name}( \\d+)?$`) }).click());
  const chip = (name: string) => page.getByRole("button", { name: `Remove filter ${name}` });

  await inPanel(async () => {
    await panel.getByLabel("Search people").fill("gra");
    await panel.getByRole("option", { name: /grace/ }).click();
  });
  await expect(rows).toHaveCount(1);
  await expect(rows).toContainText("Second layer");
  await chip("Author: grace").click();
  await expect(rows).toHaveCount(3);

  await tick("bug");
  await expect(rows).toHaveCount(1);
  await expect(rows).toContainText("First layer");
  await chip("Label: bug").click();

  await inPanel(() => panel.getByRole("radio", { name: "Only" }).click());
  await expect(rows).toHaveCount(1);
  await expect(page.getByRole("button", { name: "Filters · 1" })).toBeVisible();
  await chip("Draft: only").click();

  await tick("Approved");
  await expect(rows).toHaveCount(1);
  await chip("Review: approved").click();
  await expect(rows).toHaveCount(3);
  await tick("Passing");
  await expect(rows).toHaveCount(1);
  await expect(rows).toContainText("#1 ");
  await page.getByRole("button", { name: "Clear all" }).click();
  await expect(rows).toHaveCount(3);

  // A label typed in the search becomes a token and filters like the menu does.
  const search = page.getByLabel("Search pull requests");
  await search.fill("label:docs ");
  await expect(page.getByRole("button", { name: "Remove label:docs" })).toBeVisible();
  await expect(rows).toHaveCount(1);
  await search.press("Escape");
  await expect(rows).toHaveCount(3);

});

test("a row's comment count comes from the service's details, review comments included", async ({ page }) => {
  await page.goto(`${service.page}#/pulls`);
  const first = page.locator(".pull-rows > li", { hasText: "First layer" });
  // The tooltip shows on hover; its words are in the page, hidden until then.
  await expect(first.locator('.pull-comments-cell [role="tooltip"]')).toHaveText("2 comments, including review comments");
});

test("the list sorts, switches state from the pills and comes back from a pull request", async ({ page }) => {
  await page.goto(`${service.page}#/pulls`);
  const rows = page.locator(".pull-rows > li");
  await expect(rows).toHaveCount(3);
  const panel = page.getByRole("dialog", { name: "Filters" });
  const sorted = async (item: string) => {
    await page.getByRole("button", { name: /^Sort:/ }).click();
    await page.getByRole("menuitemradio", { name: item }).click();
    await expect(page.locator(".pulls-pop")).toHaveCount(0);
  };
  await sorted("Oldest");
  await expect(rows.first()).toContainText("First layer");
  await sorted("Created");
  await expect(rows.first()).toContainText("Unrelated fix");

  const open = page.getByRole("button", { name: /^Open · / });
  const drafts = page.getByRole("button", { name: /^Drafts · / });
  await expect(open).toHaveAttribute("aria-pressed", "true");
  await drafts.click();
  await expect(drafts).toHaveAttribute("aria-pressed", "true");
  await expect(open).toHaveAttribute("aria-pressed", "false");
  await expect(rows).toHaveCount(1);
  await page.getByRole("button", { name: /^Filters/ }).click();
  await panel.getByRole("radio", { name: "Exclude" }).click();
  await page.keyboard.press("Escape");
  await expect(page.locator(".pulls-pop")).toHaveCount(0);
  await expect(open).toHaveAttribute("aria-pressed", "false");
  await expect(drafts).toHaveAttribute("aria-pressed", "false");
  await open.click();
  await expect(rows).toHaveCount(3);
  await page.getByRole("button", { name: "Closed", exact: true }).click();
  await expect(rows).toHaveCount(1);
  await expect(rows).toContainText("Old idea");
  await page.getByRole("button", { name: "Merged", exact: true }).click();
  // Both merged pull requests list, newest creation first (the Created sort set above), and each
  // row says Merged: the second row is listed rather than hidden by the once-single expectation.
  await expect(rows).toHaveCount(2);
  await expect(rows).toHaveText([/Marked later/, /Shipped work/]);
  await expect(rows.filter({ hasText: "Merged" })).toHaveCount(2);
  await open.click();

  // A pull request is a page of its own in history: Back returns to the list.
  await page.getByRole("button", { name: /First layer/ }).click();
  await expect(page).toHaveURL(/#\/pulls\/[^/]+\/1$/);
  await expect(page.getByRole("article", { name: "First layer" })).toBeVisible();
  await page.goBack();
  await expect(rows).toHaveCount(3);
});

test("summary edits the title, description, reviewers and labels", async ({ page }) => {
  const article = await openPull(page, "First layer");
  await moreAction(page, article, "Edit title");
  await article.getByLabel("Title").fill("First layer, renamed");
  await article.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.getByRole("article", { name: "First layer, renamed" })).toBeVisible();
  const renamed = page.getByRole("article", { name: "First layer, renamed" });
  await renamed.getByRole("button", { name: "Edit description" }).click();
  await renamed.getByLabel("Description").fill("A better reason.");
  await renamed.getByRole("button", { name: "Save description" }).click();
  await expect(renamed.getByText("A better reason.")).toBeVisible();
  // The base branch is plain text: the service reports no permission to change it, so there is no field.
  await expect(renamed.getByLabel("Base branch")).toHaveCount(0);
  await renamed.getByRole("button", { name: "Change reviewers" }).click();
  await page.getByRole("menuitem", { name: "grace" }).or(page.getByRole("menuitemradio", { name: "grace" })).first().click();
  await expect(renamed.locator(".pull-people").first()).toContainText("grace");
  await renamed.getByRole("button", { name: "Change labels" }).click();
  await page.getByRole("menuitem", { name: "docs" }).or(page.getByRole("menuitemradio", { name: "docs" })).first().click();
  await expect(renamed.locator(".pull-people").nth(1)).toContainText("docs");
  await moreAction(page, renamed, "Edit title");
  await renamed.getByLabel("Title").fill("First layer");
  await renamed.getByRole("button", { name: "Save", exact: true }).click();
  await expect(detail(page, "First layer")).toBeVisible();
  // The forge stand-in has taken the restored title before the next test reads it (the page shows it sooner).
  await expect.poll(() => service.ghPull(1).title).toBe("First layer");
});

test("checks show state and a fork's workflow is approved from here", async ({ page }) => {
  const article = await openPull(page, "First layer");
  await article.getByRole("tab", { name: /^Checks/ }).click();
  await expect(article.getByRole("img", { name: "Passing" })).toBeVisible();
  await article.getByRole("button", { name: "Approve workflow" }).click();
  await expect.poll(() => service.ghCalls().some((call) => call.join(" ").includes("actions/runs/555/approve"))).toBe(true);
});

test("comments edit, react, reply and resolve", async ({ page }) => {
  const article = await openPull(page, "First layer");
  await article.getByRole("tab", { name: /^Conversation/ }).click();
  const comment = article.getByRole("article", { name: "Comment by grace" }).first();
  await comment.getByRole("button", { name: "Edit comment" }).click();
  await comment.getByLabel("Edit comment text").fill("Looks done.");
  await comment.getByRole("button", { name: "Save" }).click();
  await expect(article.getByText("Looks done.")).toBeVisible();
  await article.getByRole("article", { name: "Comment by grace" }).first().getByRole("button", { name: "React" }).click();
  await page.getByRole("menuitem", { name: /rocket/ }).click();
  await expect.poll(() => (service.ghPull(1).issueComments as { reactions?: string[] }[])[0]?.reactions).toEqual(["rocket"]);

  await article.getByLabel("Reply on src/a.ts").fill("Done, renamed.");
  await article.getByRole("button", { name: "Reply" }).click();
  await expect(article.getByText("Done, renamed.")).toBeVisible();
  await article.getByRole("button", { name: "Resolve", exact: true }).click();
  await expect(article.getByText("Resolved", { exact: true })).toBeVisible();

  await article.getByLabel("Leave a comment").fill("Thanks.");
  await article.getByRole("button", { name: "Comment", exact: true }).click();
  await expect(article.getByText("Thanks.")).toBeVisible();
});

test("the timeline filters by kind", async ({ page }) => {
  const article = await openPull(page, "First layer");
  await article.getByRole("tab", { name: /^Conversation/ }).click();
  await expect(article.locator(".pull-timeline li")).toHaveCount(2);
  await article.getByLabel("Filter activity").selectOption("labeled");
  await expect(article.locator(".pull-timeline li")).toHaveCount(1);
  await expect(article.locator(".pull-timeline li")).toContainText("ada");
});

test("the code tab marks files viewed and submits line comments as one review", async ({ page }) => {
  const article = await openPull(page, "First layer");
  await article.getByRole("tab", { name: /^Files changed/ }).click();
  // src/a.ts was marked viewed on GitHub itself, so its mark is read from there.
  await expect(article.getByRole("status")).toHaveText("Viewed 1 of 2");
  await article.getByRole("checkbox", { name: "Viewed src/b.ts" }).click();
  await expect(article.getByRole("status")).toHaveText("Viewed 2 of 2");
  await expect.poll(() => service.ghPull(1).viewed).toEqual(["src/a.ts", "src/b.ts"]);
  // The pull request is in the address, so a reload stays on it, back on its Summary tab.
  await page.reload();
  await expect(page).toHaveURL(/#\/pulls\/[^/]+\/1$/);
  await page.getByRole("article", { name: "First layer" }).getByRole("tab", { name: /^Files changed/ }).click();
  const again = page.getByRole("article", { name: "First layer" });
  await expect(again.getByRole("status")).toHaveText("Viewed 2 of 2");

  // Both rows are marked viewed, so both diffs start folded; open the one to comment on.
  await again.getByText("src/a.ts", { exact: true }).click();
  await again.getByRole("button", { name: "Comment on line 2 of src/a.ts" }).focus();
  await again.getByRole("button", { name: "Comment on line 2 of src/a.ts" }).click();
  await again.getByLabel("Comment for line 2").fill("Not this name.");
  await again.getByRole("button", { name: "Add to review" }).click();
  await expect(again.getByRole("heading", { name: "Review, 1 comment" })).toBeVisible();
  await again.getByLabel("Review summary").fill("One thing.");
  await again.getByRole("button", { name: "Request changes" }).click();
  await expect.poll(() => service.ghPull(1).submitted).toMatchObject({
    event: "REQUEST_CHANGES",
    body: "One thing.",
    comments: [{ path: "src/a.ts", line: 2, body: "Not this name.", side: "RIGHT" }],
  });
});

test("a viewed mark removed here is removed on GitHub too", async ({ page }) => {
  // GitHub holds both marks before this test reads the files, whatever an earlier test left.
  service.ghEdit(1, { viewed: ["src/a.ts", "src/b.ts"] });
  const article = await openPull(page, "First layer");
  await article.getByRole("tab", { name: /^Files changed/ }).click();
  await expect(article.getByRole("status")).toHaveText("Viewed 2 of 2");
  await article.getByRole("checkbox", { name: "Viewed src/a.ts" }).click();
  await expect(article.getByRole("status")).toHaveText("Viewed 1 of 2");
  await expect.poll(() => service.ghPull(1).viewed).toEqual(["src/b.ts"]);
});

test("a viewed mark GitHub does not save is kept here and the toast says so", async ({ page }) => {
  await page.goto(`${service.page}#/pulls`);
  await page.getByRole("button", { name: "Merged", exact: true }).click();
  await page.getByRole("button", { name: /Marked later/ }).click();
  const article = detail(page, "Marked later");
  await expect(article).toBeVisible();
  await article.getByRole("tab", { name: /^Files changed/ }).click();
  await expect(article.getByRole("status")).toHaveText("Viewed 0 of 2");
  // GitHub's GraphQL limit is spent, as it is for a busy account, so the mark mutation cannot
  // run. The person's mark is kept by this service, and the toast says GitHub did not save it.
  service.ghEdit(0, { rateLimited: true });
  try {
    await article.getByRole("checkbox", { name: "Viewed src/g.ts" }).click();
    await expect(page.getByText(/It is kept in Orbyn/)).toBeVisible();
    await expect(article.getByRole("status")).toHaveText("Viewed 1 of 2");
    await expect(article.getByRole("checkbox", { name: "Viewed src/g.ts" })).toBeChecked();
  } finally {
    service.ghEdit(0, { rateLimited: false });
  }
});

test("Request changes opens a review card, sends the note as a review and becomes a timeline entry", async ({ page }) => {
  const article = await openPull(page, "Unrelated fix");
  await article.getByRole("button", { name: "Request changes" }).click();
  const send = article.getByRole("region", { name: "Request changes" }).getByRole("button", { name: "Request changes" });
  await expect(send).toBeDisabled();
  await article.getByRole("textbox", { name: "What needs to change?" }).fill("Please add a test.");
  await send.click();
  await expect(article.getByRole("region", { name: "You requested changes" })).toBeVisible();
  await expect(article.locator(".pull-changes-label")).toHaveText("Changes requested");
  await expect(article.getByText("You requested changes.", { exact: true })).toBeVisible();
  await expect.poll(() => service.ghPull(3)).toMatchObject({ reviewed: "--request-changes", reviewBody: "Please add a test." });
});

test("the code tab shows one commit at a time, then every change again", async ({ page }) => {
  const article = await openPull(page, "First layer");
  await article.getByRole("tab", { name: /^Files changed/ }).click();
  const revision = article.getByRole("combobox", { name: "Revision" });
  await revision.selectOption({ label: "2. Add the second file (f6e5d4c)" });
  await expect(article.getByRole("status")).toHaveText("1 file in this commit");
  await expect(article.getByText("src/b.ts")).toBeVisible();
  await expect(article.getByText("src/a.ts")).toBeHidden();
  await expect(article.getByRole("button", { name: /^Comment on line/ })).toHaveCount(0);
  await article.getByRole("combobox", { name: "Revision" }).selectOption({ label: "All changes" });
  await expect(article.getByRole("status")).toHaveText(/^Viewed \d of 2$/);
});

test("the actions menu changes draft state, updates the branch and allows maintainer edits", async ({ page }) => {
  const article = await openPull(page, "Second layer");
  await moreAction(page, article, "Ready for review");
  await expect.poll(() => service.ghPull(2).isDraft).toBe(false);
  await moreAction(page, article, "Convert to draft");
  await expect.poll(() => service.ghPull(2).isDraft).toBe(true);
  await moreAction(page, article, "Update branch");
  await expect.poll(() => service.ghCalls().some((call) => call.join(" ") === "pr update-branch 2")).toBe(true);
  await moreAction(page, article, "Update with rebase");
  await expect.poll(() => service.ghCalls().some((call) => call.join(" ") === "pr update-branch 2 --rebase")).toBe(true);
  await moreAction(page, article, "Allow maintainer edits");
  await expect.poll(() => service.ghPull(2).maintainerCanModify).toBe(true);
  await moreAction(page, article, "Delete branch");
  await page.getByRole("dialog", { name: "Delete the branch?" }).getByRole("button", { name: "Delete branch" }).click();
  await expect.poll(() => service.ghCalls().some((call) => call.join(" ").includes("git/refs/heads/feat-two"))).toBe(true);
});

test("a stack shows its position, moves between layers and acts as one", async ({ page }) => {
  const article = await openPull(page, "First layer");
  const stack = article.getByRole("navigation", { name: "Stack" });
  await expect(stack).toContainText("1 of 2");
  await stack.getByRole("button", { name: "#2" }).click();
  await expect(detail(page, "Second layer").getByRole("navigation", { name: "Stack" })).toContainText("2 of 2");
  await detail(page, "Second layer").getByRole("button", { name: "Rebase stack" }).click();
  await expect.poll(() => service.ghCalls().filter((call) => call.join(" ").startsWith("pr update-branch 1 --rebase")).length).toBeGreaterThan(0);
});

test("merge takes a method from the menu, strips credits and can wait for checks; the list comes back through the sidebar", async ({ page }) => {
  const article = await openPull(page, "Second layer");
  // The earlier test left it a draft, which cannot be merged until it is ready.
  await expect(article.getByText("Mark it ready for review to merge.")).toBeVisible();
  await article.getByRole("button", { name: "Ready for review" }).click();
  await expect(article.getByRole("button", { name: "Merge", exact: true })).toBeEnabled();
  await article.getByRole("button", { name: /Squash and merge/ }).click();
  await page.getByRole("menuitemcheckbox", { name: "Merge when checks pass" }).click();
  await article.getByRole("button", { name: "Merge", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Merge pull request" });
  await dialog.getByLabel("Commit message").fill("Second layer\n\nCo-Authored-By: Claude <noreply@example.com>");
  await dialog.getByLabel("Remove agent credits").check();
  await dialog.getByRole("button", { name: "Enable auto-merge" }).click();
  await expect(dialog).toBeHidden();
  await expect(article.getByText("Merges when checks pass")).toBeVisible();
  expect(service.ghPull(2).mergeBody).toBe("Second layer");

  // Back to the list the way a person goes: the sidebar.
  await page.getByRole("link", { name: /^Pull requests/ }).click();
  await expect(page.locator(".pull-rows > li").first()).toBeVisible();
});

test("a merge is refused when the branch moved after the page was read, and Reload reads it again", async ({ page }) => {
  const article = await openPull(page, "Unrelated fix");
  // The branch gets a commit after the page was read, for this test only.
  service.ghEdit(3, { headNow: "ddddddd" });
  await article.getByRole("button", { name: "Merge", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Merge pull request" });
  await dialog.getByRole("button", { name: "Merge", exact: true }).click();
  await expect(dialog.getByText("This pull request changed")).toBeVisible();
  await expect(dialog.getByRole("button", { name: "Reload" })).toBeFocused();
  await expect(dialog.getByRole("button", { name: "Merge", exact: true })).toHaveCount(0);
  expect(service.ghPull(3).state ?? "OPEN").toBe("OPEN");
  // A changed field proves the returned detail reached the screen, not merely that gh started.
  const title = "Unrelated fix after the push";
  service.ghEdit(3, { title, headRefOid: "ddddddd" });
  // The page reads this pull request on its own, so a response arriving now can answer an
  // earlier read with the data from before the push, or an aborted one. Wait for the read
  // carrying what the click asked for instead of whichever detail response arrives first.
  const reads: Response[] = [];
  const isDetailRead = (response: Response) =>
    response.request().method() === "GET" && new URL(response.url()).pathname === `/api/projects/${projectId}/pulls/3`;
  const collect = (response: Response) => {
    if (isDetailRead(response)) reads.push(response);
  };
  page.on("response", collect);
  try {
    await dialog.getByRole("button", { name: "Reload" }).click();
    let reloaded: { head_sha: string; pull: { title: string } } | null = null;
    await expect
      .poll(
        async () => {
          for (const response of reads.splice(0)) {
            const body = (await response.json().catch(() => null)) as { head_sha: string; pull: { title: string } } | null;
            if (response.ok() && body?.head_sha === "ddddddd" && body.pull?.title === title) reloaded = body;
          }
          return reloaded;
        },
        { timeout: 15_000 },
      )
      .not.toBeNull();
    await expect(dialog).toBeHidden();
    await expect(detail(page, title)).toBeVisible();
  } finally {
    page.off("response", collect);
  }
  // Keep the changed head until the reload has finished reading it.
  service.ghEdit(3, { headNow: undefined });
});

test("a merged pull request can be reverted", async ({ page }) => {
  await page.goto(`${service.page}#/pulls`);
  await page.getByRole("button", { name: "Merged", exact: true }).click();
  await page.getByRole("button", { name: /Shipped work/ }).click();
  await moreAction(page, detail(page, "Shipped work"), "Revert changes");
  await expect.poll(() => service.ghCalls().some((call) => call.join(" ") === "pr revert 5")).toBe(true);
});

test("rows close and reopen, one at a time or selected together", async ({ page }) => {
  await page.goto(`${service.page}#/pulls`);
  await page.getByRole("button", { name: "Close #1" }).click();
  await page.getByRole("dialog", { name: "Close #1?" }).getByRole("button", { name: "Close pull request" }).click();
  await expect.poll(() => service.ghPull(1).state).toBe("CLOSED");
  await page.getByRole("button", { name: "Closed", exact: true }).click();
  await page.getByRole("button", { name: "Reopen #1" }).click();
  await expect.poll(() => service.ghPull(1).state).toBe("OPEN");
  await page.getByRole("button", { name: /^Open · / }).click();
  await expect(page.getByRole("button", { name: "Close #1" })).toBeVisible();
  await page.getByRole("checkbox", { name: "Select #1" }).check();
  await page.getByRole("checkbox", { name: "Select #2" }).check();
  await page.getByRole("button", { name: "Close selected" }).click();
  await expect.poll(() => [service.ghPull(1).state, service.ghPull(2).state]).toEqual(["CLOSED", "CLOSED"]);
  await page.getByRole("button", { name: "Closed", exact: true }).click();
  await page.getByRole("button", { name: "Reopen #1" }).click();
  await expect.poll(() => service.ghPull(1).state).toBe("OPEN");
});

test("the chip lists this thread's pull request, and a thread without one has no chip", async ({ page }) => {
  const thread = await service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "codex", title: "Surface menu" });
  await service.api("POST", `/api/threads/${thread.id}/pulls`, { number: 1 });
  await page.goto(`${service.page}#/threads/${thread.id}`);
  const chip = page.locator(".pr-chip");
  await expect(chip).toHaveText("#1");
  await openPanel(page);
  await expect(page.getByRole("tab", { name: "Pull requests" })).toHaveCount(0);
  await chip.click();
  const row = page.getByRole("dialog", { name: "Pull requests" }).getByRole("button", { name: /#1 First layer/ });
  await expect(row).toBeVisible();
  await row.click();
  await expect(detail(page, "First layer")).toBeVisible();
  expect((await service.api<{ number: number }[]>("GET", `/api/threads/${thread.id}/pulls`)).map((pull) => pull.number)).toEqual([1]);

  const unlinked = await service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "codex", title: "No linked pull" });
  await page.goto(`${service.page}#/threads/${unlinked.id}`);
  await expect(page.getByRole("heading", { name: "No linked pull" })).toBeVisible();
  await expect(chip).toHaveCount(0);
});

test("Work on this opens a thread on the pull request's branch", async ({ page }) => {
  execFileSync("git", ["push", "-q", "origin", "main:refs/heads/feat-one"], { cwd: service.repo });
  const article = await openPull(page, "First layer");
  await moreAction(page, article, "Check out in a worktree");
  await expect(page.getByText("This checkout is not on the pull request's latest commit.")).toBeVisible();
  await moreAction(page, article, "Work on this");
  await expect(page).toHaveURL(/#\/threads\//);
  const thread = threadIdOf(page);
  const current = await service.api<{ title: string; worktree: { branch: string } | null }>("GET", `/api/threads/${thread}`);
  expect(current.title).toBe("First layer");
  expect(current.worktree?.branch).toBe("feat-one");
  await expect.poll(async () => (await service.api<{ number: number }[]>("GET", `/api/threads/${thread}/pulls`)).map((pull) => pull.number)).toEqual([1]);
  expect(projectId).not.toBe("");
});

// Kept apart from Work on this above: creating a worktree is forge work, and sharing one 30 s test budget
// with the dialog's own answer left the assertion too little of it under load, so the failure read as a
// dialog with no error. Each behaviour now has a budget of its own.
test("a thread links, watches and unlinks, and a missing number keeps its input with the 404", async ({ page }) => {
  const thread = await service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "codex", title: "Link and unlink" });
  await service.api("POST", `/api/threads/${thread.id}/pulls`, { number: 1 });
  await page.goto(`${service.page}#/threads/${thread.id}`);
  await expect(page.getByRole("heading", { name: "Link and unlink", exact: true })).toBeVisible();

  await page.locator(".pr-chip").click();
  const popover = page.getByRole("dialog", { name: "Pull requests" });
  await popover.getByRole("switch", { name: "Watch" }).check();
  await expect.poll(async () => (await service.api<{ number: number }[]>("GET", `/api/threads/${thread.id}/watches`)).map((watch) => watch.number)).toEqual([1]);
  await popover.getByRole("button", { name: "Unlink #1" }).click();
  await expect(page.locator(".pr-chip")).toHaveCount(0);
  // With none linked the details card still offers to link one.
  await page.getByRole("button", { name: "Details" }).click();
  await page.getByRole("button", { name: "Link by number" }).click();
  const link = page.getByRole("dialog", { name: "Link by number" });
  const input = link.getByRole("textbox", { name: "Pull request number" });
  await input.fill("9999");
  const linkUrl = new URL(`/api/threads/${thread.id}/pulls`, page.url()).href;
  // The service's answer is recorded, never waited on: the test follows what the person sees, so a slow or
  // missing answer fails on the dialog's own state and not on a request wait that hides it.
  const answers: number[] = [];
  const collect = (response: Response) => {
    if (response.url() === linkUrl && response.request().method() === "POST") answers.push(response.status());
  };
  page.on("response", collect);
  try {
    await link.getByRole("button", { name: "Link", exact: true }).click();
    await expect(link.getByText("No pull request #9999 in this repository.")).toBeVisible();
    await expect(input).toHaveValue("9999");
    // The forge's own "could not resolve" answer is a 404 from the service.
    expect(answers).toEqual([404]);
  } finally {
    page.off("response", collect);
  }
  await input.fill("1");
  await link.getByRole("button", { name: "Link", exact: true }).click();
  await expect(page.locator(".pr-chip")).toHaveText("#1");
});

test("a pending link keeps its input through a thread refresh and shows the service's 404", async ({ page }) => {
  const thread = await service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "codex", title: "Pending link" });
  await page.goto(`${service.page}#/threads/${thread.id}`);
  await expect(page.getByRole("heading", { name: "Pending link", exact: true })).toBeVisible();
  await page.getByRole("button", { name: "Details", exact: true }).click();
  await page.getByRole("button", { name: "Link by number" }).click();
  const link = page.getByRole("dialog", { name: "Link by number" });
  const input = link.getByRole("textbox", { name: "Pull request number" });
  await input.fill("9999");
  const originalInput = await input.elementHandle();
  if (!originalInput) throw new Error("The link input is missing.");

  const linkUrl = new URL(`/api/threads/${thread.id}/pulls`, page.url()).href;
  let release!: () => void;
  const held = new Promise<void>((resolve) => { release = resolve; });
  let received!: (status: number) => void;
  const upstreamStatus = new Promise<number>((resolve) => { received = resolve; });
  await page.route(linkUrl, async (route) => {
    if (route.request().method() !== "POST" || route.request().postDataJSON()?.number !== 9999) {
      await route.continue();
      return;
    }
    // Hold the real service's answer, rather than inventing an error or delaying by a fixed duration.
    const response = await route.fetch();
    received(response.status());
    await held;
    await route.fulfill({ response });
  });
  try {
    const [response] = await Promise.all([
      page.waitForResponse((response) =>
        response.url() === linkUrl && response.request().method() === "POST" && response.request().postDataJSON()?.number === 9999,
      ),
      (async () => {
        await link.getByRole("button", { name: "Link", exact: true }).click();
        expect(await upstreamStatus).toBe(404);
        await expect(link.getByRole("button", { name: "Link", exact: true })).toBeDisabled();
        // The real thread.updated event causes a GET and a new thread prop for DetailsCard while Link is pending.
        const threadUrl = new URL(`/api/threads/${thread.id}`, page.url()).href;
        const [refreshed] = await Promise.all([
          page.waitForResponse((response) => response.url() === threadUrl && response.request().method() === "GET"),
          service.api("PATCH", `/api/threads/${thread.id}`, { title: "Pending link, refreshed" }),
        ]);
        expect(refreshed.status()).toBe(200);
        await expect(page.getByRole("heading", { name: "Pending link, refreshed", exact: true })).toBeVisible();
        await expect(input).toHaveValue("9999");
        expect(await originalInput.evaluate((node) => node.isConnected)).toBe(true);
        await expect(link.getByRole("alert")).toHaveCount(0);
        release();
      })(),
    ]);
    expect(response.status()).toBe(404);
    expect(await response.finished()).toBeNull();
    await expect(link.getByText("No pull request #9999 in this repository.")).toBeVisible();
    await expect(input).toHaveValue("9999");
  } finally {
    release();
    await page.unrouteAll({ behavior: "wait" });
  }
});

test("a spent rate limit pauses the details filters: every row, a neutral banner, a paused chip", async ({ page }) => {
  await page.goto(`${service.page}#/pulls`);
  // Earlier tests left some pull requests closed, so only that there are rows is asserted.
  await expect(page.locator(".pull-rows > li").first()).toBeVisible();
  // The reviewer filter is offered once reviews are known.
  await page.getByRole("button", { name: /^Filters/ }).click();
  await page.getByRole("dialog", { name: "Filters" }).getByRole("checkbox", { name: "Needs my review" }).click();
  await page.keyboard.press("Escape");
  // The forge's limit is spent before the person refreshes, which asks for every row's details afresh.
  service.ghEdit(0, { rateLimited: true });
  try {
    await page.getByRole("button", { name: "Refresh", exact: true }).click();
    await expect(page.getByText(/GitHub is limiting requests, so the reviewer and check filters are paused\. They resume (at \d\d:\d\d|soon)\./)).toBeVisible();
    await expect(page.getByRole("button", { name: "Retry", exact: true })).toHaveCount(0);
    await expect(page.locator(".pull-rows > li").first()).toBeVisible();
    await expect(page.locator(".pulls-chipwrap-tip .pull-tip")).toHaveText("Paused");
  } finally {
    service.ghEdit(0, { rateLimited: false });
  }
});

test("the pull request reads answer from the stand-in forge: breakdown, linked threads, revisions, guide, candidates and stack", async () => {
  const base = `/api/projects/${projectId}/pulls`;
  // The breakdown counts the changed files by kind and the lines from the same file rows the Code tab reads.
  expect(await service.api("GET", `${base}/1/breakdown`)).toEqual({ files: 2, added: 1, modified: 1, deleted: 0, renamed: 0, additions: 3, deletions: 1 });
  // A thread that linked the pull request is listed on it, and only then.
  expect(await service.api<unknown[]>("GET", `${base}/3/linked-threads`)).toEqual([]);
  const thread = await service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "codex", title: "Linked for the read" });
  await service.api("POST", `/api/threads/${thread.id}/pulls`, { number: 3 });
  const linked = await service.api<{ id?: string; thread_id?: string }[]>("GET", `${base}/3/linked-threads`);
  expect(linked.map((row) => row.id ?? row.thread_id)).toEqual([thread.id]);
  // Revisions are the commits, oldest first, with the first line of the message.
  expect(await service.api("GET", `${base}/1/revisions`)).toEqual([
    { sha: "a1b2c3d4e5f6", message: "Rename the helper", author: "ada", committed_at: "2026-10-01T00:00:00Z" },
    { sha: "f6e5d4c3b2a1", message: "Add the second file", author: "grace", committed_at: "2026-10-02T00:00:00Z" },
  ]);
  // The review guide is off until a person turns it on, and says so without inventing one.
  expect(await service.api("GET", `${base}/1/guide`)).toEqual({ enabled: false, guide: null });
  // Candidates come from the forge's own people and labels.
  expect((await service.api<{ name: string }[]>("GET", `${base}/reviewers`)).map((row) => row.name)).toEqual(["ada", "grace"]);
  expect((await service.api<{ name: string }[]>("GET", `${base}/labels`)).map((row) => row.name)).toEqual(["bug", "docs"]);
  // The stack puts the first layer first and marks the draft second layer, each with its checks summary.
  const stack = await service.api<{ position: number; layers: { number: number; draft: boolean; base: string; checks_state: string }[] }>("GET", `${base}/1/stack`);
  expect(stack.position).toBe(0);
  expect(stack.layers.map((layer) => [layer.number, layer.draft, layer.base, layer.checks_state])).toEqual([
    [1, false, "main", "pass"],
    [2, true, "feat-one", "none"],
  ]);
});
