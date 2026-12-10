import { execFileSync } from "node:child_process";
import { expect, test } from "@playwright/test";
import { openDetails, send, settled, startProject, threadIdOf, type Service } from "./service";
import { startForgejoStandIn, type ForgejoStandIn } from "./forgejo-standin";
import { frameEvidence } from "./frame-evidence";

/**
 * A tracker that does not answer a search, on a real `orbynd` with `ORBYN_ISSUES=1`. No browser route is mocked.
 *
 * Real: the service, its `GET /api/issues/find` (plain and `detail=1`), the connect routes for GitHub (scope `o/r`) and Forgejo
 * (host and token), and the Link an issue dialog in the page with its Retry buttons.
 * Stand-in: GitHub is the fixture `gh` (`stand-in-gh.mjs`), Forgejo is `forgejo-standin.ts` through the debug-only
 * `ORBYN_E2E_TRACKER_ORIGIN_FORGEJO` override, with tokens kept in memory. Neither is a real tracker.
 * Damaged on purpose: a tracker that cannot answer is made so by its stand-in: `failSearch(true)` makes the Forgejo stand-in answer
 * `500` to its issue list, and `issueListError` in the `gh` state makes `gh issue list` exit non-zero with a message on stderr, as real gh
 * does. The service's status and the failure messages are asserted as the service sends them.
 *
 * Covered: find with both answering (`failed` empty), with Forgejo failing (GitHub's issues and `failed` naming `forgejo`), the
 * dialog's one strip naming Forgejo above the GitHub rows (and not the empty state), Retry after Forgejo is back, and both failing,
 * which shows the Can’t read your trackers block. Not covered: the token trackers other than Forgejo, and a real Forgejo or GitHub.
 */

test.setTimeout(120_000);

const HOST = "https://forge.example.test";
const SCOPE = "acme/widgets";

interface Find {
  issues: { tracker: string; scope: string; key: string; display_key: string; title: string }[];
  failed: { tracker: string; message: string }[];
}

let service: Service;
let forgejo: ForgejoStandIn;
let projectId = "";

const find = (query: string) => service.api<Find>("GET", `/api/issues/find?q=${encodeURIComponent(query)}&detail=1`);
const githubDown = (on: boolean) => service.ghEdit(0, { issueListError: on ? "gh: HTTP 502: Bad Gateway (stand-in)" : "" });

test.beforeAll(async () => {
  forgejo = await startForgejoStandIn({ scope: SCOPE });
  ({ service, projectId } = await startProject({
    forge: true,
    issues: true,
    fakeEngines: true,
    env: { ORBYN_E2E_TRACKER_ORIGIN_FORGEJO: forgejo.origin, ORBYN_E2E_MEMORY_CREDENTIALS: "1" },
  }));
  // Forgejo's scope comes from the project's origin remote, which names the connection's host; GitHub's is the stored `o/r`.
  execFileSync("git", ["-C", service.repo, "remote", "set-url", "origin", `${HOST}/${SCOPE}.git`]);
  await service.api("POST", "/api/issues/trackers/github/connect", { scope: "o/r" });
  await service.api("POST", "/api/issues/trackers/forgejo/connect", { host: HOST, token: forgejo.token });
});
test.afterAll(async () => {
  await service?.stop();
  await forgejo?.stop();
});

test("find names the tracker that did not answer, and the Link dialog shows one strip, Retry and the all-failed block", async ({ page }) => {
  await page.setViewportSize({ width: 1500, height: 1000 });

  // Both answer: each tracker's issue is found and nothing failed.
  const both = await find("queue");
  expect(both.failed).toEqual([]);
  expect(both.issues.map((issue) => `${issue.tracker} ${issue.display_key}`)).toEqual(expect.arrayContaining(["github #7", "forgejo #1"]));

  // Forgejo answers 500 to its list while GitHub answers: GitHub's issues stay and Forgejo is named.
  forgejo.failSearch(true);
  try {
    // A listing is cached per scope and text for a short while, so each step asks with words no earlier step used.
    const partial = await find("retry");
    expect(partial.issues.some((issue) => issue.tracker === "github" && issue.key === "7")).toBe(true);
    expect(partial.issues.some((issue) => issue.tracker === "forgejo")).toBe(false);
    expect(partial.failed).toHaveLength(1);
    expect(partial.failed[0]?.tracker).toBe("forgejo");
    const reason = partial.failed[0]?.message ?? "";
    expect(reason.length).toBeGreaterThan(0);
    expect(forgejo.requests.some((request) => request.path.endsWith("/issues") && request.status === 500)).toBe(true);
    // The plain answer stays the issue list alone.
    const plain = await service.api<Find["issues"]>("GET", "/api/issues/find?q=retry");
    expect(Array.isArray(plain)).toBe(true);
    expect(plain.some((issue) => issue.tracker === "github")).toBe(true);

    await page.goto(`${service.page}#/new/${projectId}`);
    await send(page, "start on the retry issue");
    await expect(page).toHaveURL(/#\/threads\//);
    await settled(service, threadIdOf(page));
    const card = await openDetails(page);
    await card.getByRole("button", { name: "Link an issue…" }).click();
    const dialog = page.getByRole("dialog", { name: "Link an issue" });
    await expect(dialog).toBeVisible();
    await dialog.getByLabel("Search issues").fill("the queue");

    const row = dialog.getByRole("option", { name: /#7 Retry the queue/ });
    await expect(row).toBeVisible();
    await expect(row).toContainText("GitHub · o/r");
    const strips = dialog.locator(".iss-strip");
    await expect(strips).toHaveCount(1);
    await expect(strips.first()).toContainText(`Forgejo can’t be reached: ${reason}`);
    await expect(dialog.getByText("No issue matches.")).toHaveCount(0);
    await expect(dialog.getByRole("heading", { name: "Can’t read your trackers" })).toHaveCount(0);
    await expect(dialog.getByRole("option", { name: /#1 Retry the queue/ })).toHaveCount(0);
    const strip = await strips.first().boundingBox();
    const first = await row.boundingBox();
    expect(strip && first && strip.y < first.y).toBe(true);
    await frameEvidence(page, "t3gap-thread-link-issue-partial");

    // Forgejo is back: Retry asks again, the strip goes and Forgejo's row appears beside GitHub's.
    forgejo.failSearch(false);
    await strips.first().getByRole("button", { name: "Retry", exact: true }).click();
    await expect(dialog.getByRole("option", { name: /#1 Retry the queue/ })).toBeVisible();
    await expect(dialog.getByRole("option", { name: /#1 Retry the queue/ })).toContainText("Forgejo · acme/widgets");
    await expect(dialog.getByRole("option", { name: /#7 Retry the queue/ })).toBeVisible();
    await expect(strips).toHaveCount(0);

    // Both fail: no tracker answered, so the block takes the rows' place, with its own Retry.
    forgejo.failSearch(true);
    githubDown(true);
    await dialog.getByLabel("Search issues").fill("retry the");
    const block = dialog.getByRole("alert").filter({ has: page.getByRole("heading", { name: "Can’t read your trackers" }) });
    await expect(block).toBeVisible();
    await expect(block).toContainText("did not answer. Nothing is changed. Retry asks again.");
    await expect(dialog.getByRole("option")).toHaveCount(0);
    await expect(dialog.locator(".iss-strip")).toHaveCount(0);

    // Both back: the block's Retry reads again and the rows return.
    forgejo.failSearch(false);
    githubDown(false);
    await block.getByRole("button", { name: "Retry", exact: true }).click();
    await expect(dialog.getByRole("option", { name: /#7 Retry the queue/ })).toBeVisible();
    await expect(block).toHaveCount(0);
  } finally {
    forgejo.failSearch(false);
    githubDown(false);
  }
});
