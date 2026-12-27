import { expect, test, type Page } from "@playwright/test";
import { readinessFor } from "../mock/api/readiness";
import type { EngineStatus } from "../src/generated/EngineStatus";
import type { ProjectCrewProfile } from "../src/generated/ProjectCrewProfile";
import type { ThreadBotsResponse } from "../src/generated/ThreadBotsResponse";

test.beforeEach(async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({
    welcomeDone: true, foldersNotice: false, projectFolders: true,
  })));
});

async function connectCodex(page: Page) {
  await page.route("**/api/engines/codex/readiness*", async (route) => {
    const response = await route.fetch({ url: new URL("/api/engines", route.request().url()).href });
    const engines: EngineStatus[] = await response.json();
    const codex = engines.find((engine) => engine.id === "codex");
    if (!codex) throw new Error("Missing Codex fixture");
    await route.fulfill({ json: readinessFor({ ...codex, auth: "logged_in" }, new Date().toISOString()) });
  });
  await page.route("**/api/engines", async (route) => {
    const response = await route.fetch();
    const engines: EngineStatus[] = await response.json();
    for (const engine of engines) if (engine.id === "codex") engine.auth = "logged_in";
    await route.fulfill({ response, json: engines });
  });
}

for (const width of [320, 1440]) {
  test("Crew goal, evidence and controls at " + width + " px", async ({ page }, info) => {
    await page.setViewportSize({ width, height: 850 });
    await page.goto("/__mock/scenario/crew-goals?to=/%23/threads/t-done");
    await page.getByRole("link", { name: /See parallel runs/ }).click();
    await expect(page).toHaveURL(/#\/crew\/activity\?project=p-app&goal=t-done$/);
    const panel = page.getByRole("region", { name: "Parallel runs" });
    await expect(panel.getByRole("heading", { name: "Improve invoice exports" })).toBeVisible();
    await expect(panel.getByText("1 bot working · 1 task queued", { exact: true })).toBeVisible();
    await page.screenshot({ path: info.outputPath(`stages-${width}.png`), animations: "disabled" });
    const details = panel.getByRole("region", { name: "Task evidence" });
    await expect(details).toContainText("Expected 12 rows, received 13");
    const review = panel.getByRole("button", { name: /^Review changes/ });
    await review.press("Enter");
    await expect(details).toBeFocused();
    await expect(details).toContainText("Waiting for Check CSV download");
    await details.press("Escape");
    await expect(review).toBeFocused();
    await panel.getByRole("radio", { name: "Timeline" }).click();
    await expect(panel.locator(".cg-track")).toHaveCount(4);
    await page.screenshot({ path: info.outputPath(`timeline-${width}.png`), animations: "disabled" });
    await expect(review).toHaveAttribute("aria-pressed", "true");
    expect(await panel.evaluate((element) => Math.max(...[element, ...element.querySelectorAll(".cg-row, .cg-grid, .cg-detail")].map((row) => row.scrollWidth - row.clientWidth)))).toBeLessThanOrEqual(1);
    await panel.getByRole("button", { name: "Pause", exact: true }).click();
    await expect(panel).toContainText("New assignments are paused");
    await panel.getByRole("button", { name: "Resume" }).click();
    await expect(panel.getByRole("button", { name: "Pause", exact: true })).toBeVisible();
    await panel.getByRole("button", { name: "Stop", exact: true }).click();
    await page.getByRole("dialog").getByRole("button", { name: "Stop goal" }).click();
    await expect(panel).toContainText("Parallel runs · Stopped");
  });

  test("Team setup adds only missing roles to a cancellable draft at " + width + " px", async ({ page }, info) => {
    await page.setViewportSize({ width, height: 850 });
    await page.emulateMedia({ reducedMotion: "reduce" });
    await connectCodex(page);
    const writes: string[] = [];
    await page.route("**/api/crew/projects/p-app/profile", async (route) => {
      const method = route.request().method();
      if (method !== "GET") {
        writes.push(method);
        return route.continue();
      }
      const response = await route.fetch();
      const profile: ProjectCrewProfile = await response.json();
      profile.work_mode = "parallel";
      profile.max_parallel_bots = 4;
      // The approved frame already has a Codex Reviewer. Preserve it and its name.
      for (const bot of profile.roster) if (bot.role === "reviewer") bot.provider = "codex";
      await route.fulfill({ response, json: profile });
    });
    await page.goto("/__mock/scenario/crew-goals?to=/%23/crew/setup?project=p-app");
    const roles = page.getByRole("region", { name: "Role mapping" });
    const add = roles.getByRole("button", { name: "Add missing roles" });
    const qa = roles.getByRole("textbox", { name: "Role name for QA" });
    const expectOriginalRoles = async () => {
      await expect(roles.getByText("Missing for Crew goals: Codex QA", { exact: true })).toBeVisible();
      await expect(roles.getByLabel("Isolated worktree for Builder")).toBeChecked();
      await expect(roles.getByRole("button", { name: /^Reviewer model:/ })).toHaveAttribute("data-provider", "Codex");
      await expect(page.getByRole("group", { name: "Max parallel bots" })).toContainText("4");
    };
    await expectOriginalRoles();
    await expect(add).toBeEnabled();
    await page.evaluate(async () => { await document.fonts.ready; });
    const bounds = await roles.evaluate((card) => {
      const banner = card.querySelector(".ch-goal-setup")!;
      const copy = banner.firstElementChild!.getBoundingClientRect();
      const button = banner.querySelector("button")!.getBoundingClientRect();
      return {
        overflow: Math.max(card.scrollWidth - card.clientWidth, banner.scrollWidth - banner.clientWidth),
        stacked: button.top >= copy.bottom,
        inBounds: button.left >= 0 && button.right <= window.innerWidth,
      };
    });
    expect(bounds.overflow).toBeLessThanOrEqual(1);
    expect(bounds.inBounds).toBe(true);
    expect(bounds.stacked).toBe(width === 320);
    await page.screenshot({ path: info.outputPath(`setup-${width}.png`), animations: "disabled" });
    await add.press("Enter");
    await expect(qa).toBeFocused();
    await expect(qa).toBeInViewport();
    await expect(roles.getByRole("status").filter({ hasText: /^Added QA/ })).toHaveText("Added QA. Review the roles, then save team setup.");
    await expect(qa).toHaveCount(1);
    await expect(roles.getByRole("textbox", { name: /Role name for Builder/ })).toHaveCount(1);
    await expect(roles.getByRole("textbox", { name: /Role name for Reviewer/ })).toHaveCount(1);
    await expect(add).toHaveCount(0);
    await page.screenshot({ path: info.outputPath(`draft-${width}.png`), animations: "disabled" });
    await page.getByRole("button", { name: "Cancel", exact: true }).click();
    await expect(page).toHaveURL(/#\/crew\/team$/);
    await page.goBack();
    await expectOriginalRoles();
    await expect(add).toBeEnabled();
    await expect(qa).toHaveCount(0);
    expect(writes).toEqual([]);
  });

  test("Parallel count reflects simultaneous unfinished work at " + width + " px", async ({ page }, info) => {
    await page.setViewportSize({ width, height: 850 });
    await page.route("**/api/crew/threads/t-done/bots", async (route) => {
      const response = await route.fetch();
      const snapshot: ThreadBotsResponse = await response.json();
      const dates = snapshot.goal!.attempts.find((attempt) => attempt.step_id === "dates")!;
      dates.state = "running";
      delete dates.ended_at;
      await route.fulfill({ response, json: snapshot });
    });
    await page.goto("/__mock/scenario/crew-goals?to=/%23/threads/t-done");
    await page.getByRole("link", { name: /See parallel runs/ }).click();
    const panel = page.getByRole("region", { name: "Parallel runs" });
    await expect(panel.getByText("2 bots working in parallel · 1 task queued", { exact: true })).toBeVisible();
    await page.screenshot({ path: info.outputPath(`parallel-${width}.png`), animations: "disabled" });
  });
}

test("Team slash picker starts a goal only through the person route", async ({ page }) => {
  await page.goto("/__mock/scenario/crew-goals?to=/%23/threads/t-tools");
  const field = page.locator(".composer textarea").first();
  await field.fill("/");
  await page.getByRole("option", { name: /crew-goal/ }).click();
  const dialog = page.getByRole("dialog", { name: "Run a Crew goal" });
  await dialog.getByLabel("Objective").fill("Fix midnight exports");
  await dialog.getByLabel("Acceptance checks").fill("Pass CSV and date tests");
  const started = page.waitForRequest((req) => req.method() === "POST" && req.url().endsWith("/api/crew/threads/t-tools/goal/start"));
  await dialog.getByRole("button", { name: "Start goal" }).click();
  expect((await started).postDataJSON()).toEqual({
    prompt: "Run as a Crew goal\nObjective: Fix midnight exports\nAcceptance: Pass CSV and date tests\nDelivery: patch",
  });
  await expect(dialog).not.toBeVisible();
  await page.getByRole("link", { name: /See parallel runs/ }).click();
  await expect(page.getByRole("region", { name: "Parallel runs" }).getByRole("heading", { name: "Fix midnight exports" })).toBeVisible();
});

test("Team setup explains a signed-out verifier without substituting another provider", async ({ page }) => {
  await page.goto("/__mock/scenario/crew-goals?to=/%23/crew/setup?project=p-app");
  const roles = page.getByRole("region", { name: "Role mapping" });
  await expect(roles).toContainText("Connect Codex to add QA and Reviewer.");
  await expect(roles.getByRole("button", { name: "Add missing roles" })).toBeDisabled();
});

test("A failed team save keeps the draft and retries only on request", async ({ page }) => {
  await connectCodex(page);
  const saves: ProjectCrewProfile[] = [];
  await page.route("**/api/crew/projects/p-app/profile", async (route) => {
    if (route.request().method() === "PUT") {
      saves.push(route.request().postDataJSON());
      if (saves.length === 1) {
        return route.fulfill({ status: 500, json: { code: "save_failed", message: "Save failed" } });
      }
    }
    return route.continue();
  });
  await page.goto("/__mock/scenario/crew-goals?to=/%23/crew/setup?project=p-app");
  const roles = page.getByRole("region", { name: "Role mapping" });
  await expect(roles).toContainText("Missing for Crew goals: Codex QA and Codex Reviewer");
  await roles.getByRole("button", { name: "Add missing roles" }).click();
  const qa = roles.getByRole("textbox", { name: "Role name for QA" });
  await expect(qa).toBeFocused();
  const save = page.getByRole("button", { name: "Save team setup" });
  await save.click();
  await expect(page.getByRole("alert").filter({ hasText: "Couldn’t save team setup" })).toBeVisible();
  await expect(qa).toHaveValue("QA");
  expect(saves).toHaveLength(1);
  await save.click();
  await expect(page).toHaveURL(/#\/crew\/team$/);
  expect(saves).toHaveLength(2);
  expect(saves[1]?.roster).toEqual(saves[0]?.roster);
  expect(saves[1]?.roster.filter((bot) => bot.role === "builder")).toHaveLength(1);
  expect(saves[1]?.roster).toEqual(expect.arrayContaining([
    expect.objectContaining({ name: "Builder", role: "builder", provider: "codex", worktree_isolated: true }),
    expect.objectContaining({ name: "QA", role: "tester", provider: "codex" }),
    expect.objectContaining({ name: "Reviewer", provider: "claude" }),
    expect.objectContaining({ name: "Reviewer 2", provider: "codex" }),
  ]));
});
