import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, test, type Page } from "@playwright/test";
import type { AutopilotReviewQueue } from "../../src/generated/AutopilotReviewQueue";
import type { CrewDashboard } from "../../src/generated/CrewDashboard";
import { libraryReady, startProject, startService, type Service } from "./service";

/**
 * G18, the Crew dashboard on the real routes: the Dashboard sub-view of the Crew Review tab (`#/crew/review/dashboard`) reads
 * `GET /api/crew/dashboard` with the project, the period and the person's UTC offset; on a repository with no merges the service
 * answers real zero figures and its own sample thresholds, the page draws those as "0 of 0 / too few for a rate", "Not measured"
 * and "no merges" rather than invented numbers, and the Right now row reads the one needs-you field. A project the service does
 * not know answers 404. The designs draw this page inside the Review tab (Crew Designs "23. Dashboard"), and so does the app.
 *
 * THE POPULATED MERGE ROWS ARE SEEDED. Crew workers are refused off macOS, so this Linux run cannot execute a Crew worker to land
 * a merge naturally; the populated suite uses real commits in a throwaway git repository and stores 10 merge rows (6 under a
 * `codex` lead thread, 4 under a `claude` lead thread, including 1 reverted merge and 1 `needs_person` wait) via the debug-only
 * `POST /api/crew/dev/seed-merges` seam (`ORBYN_DEV_SEED_MERGES=1`). Seeded merges carry `cost: null` (rendered honestly as
 * "No engine reported a cost" on the Cost tile and "No cost reported" in the By engine table) and `merged_unix` before task
 * creation (`cycle: null`, rendered honestly as "Not measured" on the Cycle time tile). `reverted_reason` is verified on the
 * Review queue route (`GET /api/crew/autopilot/review`), as `CrewDashboardRevert` carries `{ title, at, by, certain }`.
 */

const WINDOW = { width: 1500, height: 1000 };
const PAGE_READY = 30_000;

const dashboardReads = (page: Page, reads: URL[]) => {
  page.on("response", (response) => {
    const url = new URL(response.url());
    if (response.request().method() === "GET" && url.pathname === "/api/crew/dashboard") reads.push(url);
  });
};

test.describe("empty repository and unknown project", () => {
  test.describe.configure({ mode: "serial" });

  let service: Service;
  let projectId: string;

  test.beforeAll(async () => {
    ({ service, projectId } = await startProject({ crewPreview: true, fakeEngines: true }));
  });

  test.afterAll(async () => {
    await service?.stop();
  });

  test("the dashboard reads the real route with the period and offset, and draws its real zero figures", async ({ page }) => {
    test.setTimeout(120_000);
    await page.setViewportSize(WINDOW);
    const offset = await page.evaluate(() => -new Date().getTimezoneOffset());

    // The service answers the route the page reads, with its own sample thresholds and zero figures.
    const history = await service.api<CrewDashboard>("GET", `/api/crew/dashboard?project=${encodeURIComponent(projectId)}&days=60&utc_offset_minutes=${offset}`);
    expect(history.project).toBe(projectId);
    expect(history.days).toBe(60);
    expect(history.min_rate_sample).toBe(10);
    expect(history.min_median_sample).toBeGreaterThan(0);
    expect([history.merges, history.unaided, history.reverted]).toEqual([0, 0, 0]);
    expect([history.weeks, history.engines, history.areas, history.reverts, history.recent]).toEqual([[], [], [], [], []]);
    expect(history.live.needs_you).toEqual([]);
    expect(history.live.working).toEqual([]);

    // The page's own read carries the project, the 60-day period and the person's offset.
    const reads: URL[] = [];
    dashboardReads(page, reads);
    await page.goto(`${service.page}#/crew/review/dashboard?repo=${projectId}`);
    await expect(page.getByRole("heading", { name: "Dashboard", exact: true })).toBeVisible({ timeout: PAGE_READY });
    await expect.poll(() => reads.length).toBeGreaterThan(0);
    const asked = reads.at(-1)!;
    expect(asked.searchParams.get("project")).toBe(projectId);
    expect(asked.searchParams.get("days")).toBe("60");
    expect(asked.searchParams.get("utc_offset_minutes")).toBe(String(offset));

    // A repository with no merges draws its real empty state, not four tiles of invented figures. Its live Right now row still shows
    // (869654c66), with only its two live tiles (Needs you and Working) at zero; none of the window's tiles are drawn.
    await expect(page.getByText("No merges yet", { exact: true })).toBeVisible({ timeout: PAGE_READY });
    await expect(page.getByRole("link", { name: "Open the Review queue" })).toBeVisible();
    const live = page.getByRole("group", { name: "Right now" });
    await expect(live).toBeVisible();
    await expect(page.locator("[data-tile]")).toHaveCount(2);
    await expect(live.locator('[data-tile="Needs you"]')).toContainText("Nothing waits for you.");
    await expect(live.locator('[data-tile="Working"]')).toContainText("Nothing is running.");

    // The period is a read: picking 30 days asks the service again with that period and marks the choice.
    const period = page.getByRole("radiogroup", { name: "Period" });
    await expect(period.getByRole("radio", { name: "60 days" })).toHaveAttribute("aria-checked", "true");
    const read30 = page.waitForResponse(
      (response) => response.request().method() === "GET" && new URL(response.url()).pathname === "/api/crew/dashboard" && new URL(response.url()).searchParams.get("days") === "30",
      { timeout: 20_000 },
    );
    await period.getByRole("radio", { name: "30 days" }).click();
    expect((await read30).status()).toBe(200);
    await expect(period.getByRole("radio", { name: "30 days" })).toHaveAttribute("aria-checked", "true");
  });

  test("a project the service does not know answers 404 on the dashboard route", async () => {
    const refused = await service.api("GET", "/api/crew/dashboard?project=01missingproject0000000000&days=60&utc_offset_minutes=0").then(
      () => {
        throw new Error("the dashboard read answered a project it does not have");
      },
      (error: Error) => error.message,
    );
    expect(refused).toContain("404");
    expect(refused).toContain("not_found");
  });
});

test.describe("populated dashboard via dev seed-merges", () => {
  test.describe.configure({ mode: "serial" });

  interface Made {
    before: string;
    merge: string;
    candidate: string;
  }

  let service: Service;
  let scratch: string;
  let folder: string;
  let projectId: string;
  let revertedMergeSha: string;
  let revertedTaskId: string;

  const git = (...args: string[]) => execFileSync("git", args, { cwd: folder, encoding: "utf8" }).trim();

  const makeMerge = (index: number): Made => {
    const name = `task-${index}`;
    const before = git("rev-parse", "HEAD");
    git("checkout", "-q", "-b", name);
    writeFileSync(join(folder, `file-${index}.txt`), `change ${index}\n`);
    git("add", ".");
    git("commit", "-q", "-m", name);
    const candidate = git("rev-parse", "HEAD");
    git("checkout", "-q", "crew-main");
    git("merge", "-q", "--no-ff", "-m", `merge ${name}`, name);
    return { before, merge: git("rev-parse", "HEAD"), candidate };
  };

  test.beforeAll(async () => {
    service = await startService({ crewPreview: true, seedMerges: true, fakeEngines: true });
    await libraryReady(service);
    const info = await service.api<{ crew_preview?: boolean }>("GET", "/api/info");
    expect(info.crew_preview, "the service reports Crew Preview on").toBe(true);

    scratch = realpathSync(mkdtempSync(join(tmpdir(), "orbyn-crew-dashboard-")));
    folder = join(scratch, "dashboard-repo");
    mkdirSync(folder, { recursive: true });
    git("init", "-q", "-b", "main");
    git("config", "user.email", "spec@example.test");
    git("config", "user.name", "Spec");
    git("config", "commit.gpgsign", "false");
    git("config", "core.hooksPath", join(scratch, "no-hooks"));
    writeFileSync(join(folder, "README.md"), "# Dashboard Repo\n");
    git("add", ".");
    git("commit", "-q", "-m", "base");
    git("checkout", "-q", "-b", "crew-main");

    const made: Made[] = [];
    let revertedCommit = "";
    for (let i = 1; i <= 10; i++) {
      const m = makeMerge(i);
      made.push(m);
      if (i === 3) {
        revertedMergeSha = m.merge;
        git("revert", "-m", "1", "--no-edit", m.merge);
        revertedCommit = git("rev-parse", "HEAD");
      }
    }
    git("checkout", "-q", "main");

    const project = await service.api<{ id: string }>("POST", "/api/projects/add", { path: folder });
    projectId = project.id;
    await service.api("POST", `/api/projects/${projectId}/trust`);

    const codexLead = await service.api<{ id: string }>("POST", "/api/threads", {
      project_id: projectId,
      engine: "codex",
      title: "Codex crew lead",
    });
    const claudeLead = await service.api<{ id: string }>("POST", "/api/threads", {
      project_id: projectId,
      engine: "claude",
      title: "Claude crew lead",
    });

    const codexBatch = made.slice(0, 6).map((m, idx) => ({
      branch: "crew-main",
      before_commit: m.before,
      merge_commit: m.merge,
      candidate: m.candidate,
      ...(idx === 0 ? { risk: "high", needs_person: "A person must look at this merge." } : {}),
      ...(idx === 2 ? { reverted_commit: revertedCommit, reverted_reason: "Broke the build." } : {}),
    }));
    const seededCodex = await service.api<{ tasks: string[] }>("POST", "/api/crew/dev/seed-merges", {
      repo: projectId,
      lead: codexLead.id,
      merges: codexBatch,
    });
    expect(seededCodex.tasks).toHaveLength(6);
    revertedTaskId = seededCodex.tasks[2]!;

    const claudeBatch = made.slice(6, 10).map((m) => ({
      branch: "crew-main",
      before_commit: m.before,
      merge_commit: m.merge,
      candidate: m.candidate,
    }));
    const seededClaude = await service.api<{ tasks: string[] }>("POST", "/api/crew/dev/seed-merges", {
      repo: projectId,
      lead: claudeLead.id,
      merges: claudeBatch,
    });
    expect(seededClaude.tasks).toHaveLength(4);
  });

  test.afterAll(async () => {
    await service?.stop();
    if (scratch) rmSync(scratch, { recursive: true, force: true });
  });

  test("the populated dashboard clears min_rate_sample, renders real rates, breakdowns, reverts, live needs-you and project count", async ({ page }) => {
    test.setTimeout(120_000);
    await page.setViewportSize(WINDOW);
    const offset = await page.evaluate(() => -new Date().getTimezoneOffset());

    const history = await service.api<CrewDashboard>(
      "GET",
      `/api/crew/dashboard?project=${encodeURIComponent(projectId)}&days=60&utc_offset_minutes=${offset}`,
    );
    expect(history.project).toBe(projectId);
    expect(history.days).toBe(60);
    expect(history.min_rate_sample).toBe(10);
    expect(history.merges).toBe(10);
    expect(history.unaided).toBe(10);
    expect(history.reverted).toBe(1);
    expect(history.reverted_auto).toBe(0);
    expect(history.reverted_by_person).toBe(1);
    expect(history.cycle).toBeNull();
    expect(history.weeks.length).toBeGreaterThan(0);
    expect(history.weeks.reduce((sum, week) => sum + week.merges, 0)).toBe(10);
    expect(history.engines).toEqual([
      expect.objectContaining({ name: "codex", merges: 6, unaided: 6, reverted: 1, cost: null }),
      expect.objectContaining({ name: "claude", merges: 4, unaided: 4, reverted: 0, cost: null }),
    ]);
    expect(history.areas).toEqual([{ name: "src", merges: 10, unaided: 10, reverted: 1 }]);
    expect(history.reverts).toHaveLength(1);
    expect(history.reverts[0]).toMatchObject({ title: `Dev seed merge ${revertedMergeSha}.`, by: "person" });
    expect(history.live.needs_you).toEqual([{ kind: "merge_waiting", count: 1 }]);
    expect(history.live.working).toEqual([]);

    const review = await service.api<AutopilotReviewQueue>("GET", "/api/crew/autopilot/review");
    const revertedItem = review.items.find((item) => item.task_id === revertedTaskId);
    expect(revertedItem).toMatchObject({ review_state: "reverted", reverted_reason: "Broke the build." });

    await page.goto(`${service.page}#/crew/review/dashboard?repo=${projectId}`);
    await expect(page.getByRole("heading", { name: "Dashboard", exact: true })).toBeVisible({ timeout: PAGE_READY });

    const autonomy = page.locator('[data-tile="Autonomy"]');
    await expect(autonomy).toContainText("100%", { timeout: PAGE_READY });
    await expect(page.getByText("No merges yet", { exact: true })).toHaveCount(0);
    await expect(page.getByRole("note")).toHaveCount(0);
    await expect(page.locator("[data-tile]")).toHaveCount(6);

    const live = page.getByRole("group", { name: "Right now" });
    await expect(live.locator('[data-tile="Needs you"]')).toContainText("1");
    await expect(live.locator('[data-tile="Needs you"]')).toContainText("A merge that waits");
    await expect(live.locator('[data-tile="Working"]')).toContainText("Nothing is running.");

    await expect(autonomy).toContainText("10 of 10 merges · last 60 days");
    await expect(autonomy).not.toContainText("too few for a rate");

    const cycle = page.locator('[data-tile="Cycle time"]');
    await expect(cycle).toContainText("Not measured");
    await expect(cycle).toContainText("10 merges");

    const cost = page.locator('[data-tile="Cost"]');
    await expect(cost).toContainText("Per engine");
    await expect(cost).toContainText("No engine reported a cost");
    await expect(cost).toContainText("10 merges · last 60 days");

    const revertTile = page.locator('[data-tile="Revert rate"]');
    await expect(revertTile).toContainText("10%");
    await expect(revertTile).toContainText("1 of 10 merges reverted");
    await expect(revertTile).toContainText("0 reverted automatically, 1 by you · 10 merges");
    await expect(revertTile).not.toContainText("too few for a rate");

    const byEngine = page.locator("h5:has-text('By engine') + .cx-aptb");
    await expect(byEngine).toContainText("codex");
    await expect(byEngine).toContainText("6 merges");
    await expect(byEngine).toContainText("claude");
    await expect(byEngine).toContainText("4 merges");
    await expect(byEngine).toContainText("No cost reported");

    const byArea = page.locator("h5:has-text('By area'):has-text('Open Trust') + .cx-aptb");
    await expect(byArea).toContainText("Autonomy");
    await expect(byArea).toContainText("src");
    await expect(byArea).toContainText("10 merges");
    await expect(byArea).toContainText("100% merged without you · 10 of 10");
    await expect(byArea).toContainText("1 of 10");
    await expect(byArea).toContainText("reverted · 10%");

    const autopilotByArea = page.locator("h5:has-text('Autopilot by area') + .cx-aptb");
    await expect(autopilotByArea).toContainText("Now");
    await expect(autopilotByArea).toContainText("src");
    await expect(autopilotByArea).toContainText("On");
    await expect(autopilotByArea).toContainText("Earning Full: 7 of 10 clean merges in 30 days");
    await expect(autopilotByArea).toContainText("1 of 10");
    await expect(autopilotByArea).toContainText("reverted · 30 days · 10 merges");
    const srcEscapedCell = autopilotByArea.locator("[data-area-state]").filter({ hasText: "src" }).locator(":scope > div").nth(3);
    await expect(srcEscapedCell.locator("b")).toHaveText("0");
    await expect(srcEscapedCell.locator("small")).toHaveText("confirmed · 30 days");

    await page.getByRole("button", { name: "Project: dashboard-repo" }).click();
    const menu = page.getByRole("menu", { name: "Project" });
    await expect(menu.getByRole("menuitemradio", { name: "dashboard-repo, 10 merges" })).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(menu).toHaveCount(0);

    await revertTile.getByRole("button", { name: "Open revert rate by week" }).click();
    await expect(page.getByText("Reverted merges by week", { exact: true })).toBeVisible();
    await expect(page.getByText("The revert", { exact: true })).toBeVisible();
    const revertList = page.locator(".cx-t10list");
    await expect(revertList).toBeVisible();
    await expect(revertList).toContainText(`Dev seed merge ${revertedMergeSha}.`);
    await expect(revertList.getByText("Reverted by you", { exact: true })).toBeVisible();
    await page.getByRole("button", { name: "All metrics" }).click();
    await expect(page.locator("[data-tile]")).toHaveCount(6);
  });
});
