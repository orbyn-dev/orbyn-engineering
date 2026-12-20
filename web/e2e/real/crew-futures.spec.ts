import { expect, test, type Locator, type Page, type TestInfo } from "@playwright/test";
import type { FuturesProject } from "../../src/generated/FuturesProject";
import { startProject } from "./service";

const looks = [
  ["light", { theme: "light", darkPreset: null }],
  ["dark", { theme: "dark", darkPreset: null }],
  ["dim", { theme: "dark", darkPreset: "dim" }],
] as const;
const wide = { width: 1280, height: 900 };
const narrow = { width: 390, height: 844 };

async function capture(page: Page, dialog: Locator, info: TestInfo, name: string) {
  await expect(dialog).toBeVisible();
  await expect.poll(() => page.evaluate(() =>
    document.documentElement.scrollWidth - document.documentElement.clientWidth,
  )).toBeLessThanOrEqual(1);
  await expect.poll(() => dialog.evaluate((element) => {
    const rect = element.getBoundingClientRect();
    return rect.left >= 0 && rect.right <= window.innerWidth + 1 &&
      rect.top >= 0 && rect.bottom <= window.innerHeight + 1 &&
      element.scrollWidth <= element.clientWidth + 1;
  })).toBe(true);
  await expect.poll(() => dialog.locator(".dialog-body").evaluate((element) =>
    element.scrollWidth - element.clientWidth,
  )).toBeLessThanOrEqual(1);
  await page.screenshot({ path: info.outputPath(name + ".png"), animations: "disabled" });
}

function watchThread(page: Page, servicePage: string, threadId: string) {
  // This is an ordinary single-repository thread. Core::thread_repos returns
  // NotFound by contract and repos/api.ts uses that response to hide its picker.
  // Check the actual GET on each navigation before exempting its console noise.
  const reposUrl = new URL(`/api/threads/${threadId}/repos`, servicePage).href;
  const ordinaryThread = () => page.waitForResponse((response) =>
    response.request().method() === "GET" && response.url() === reposUrl,
  );
  const errors: string[] = [];
  page.on("pageerror", (error) => errors.push(error.message));
  page.on("console", (message) => {
    if (message.type() !== "error") return;
    if (message.location().url === reposUrl && /^Failed to load resource: .*status of 404\b/.test(message.text())) return;
    errors.push(message.text());
  });
  return { ordinaryThread, errors };
}

// Each look gets a new project with no previous settings or experiments.
// Creating a thread through the API does not send a prompt or start a provider run.
for (const [look, prefs] of looks) {
  test(`Crew Futures remembers a project decision after reload (${look})`, async ({ page }, info) => {
    test.setTimeout(90_000);
    const { service, projectId } = await startProject({ crewPreview: true, fakeEngines: true });
    try {
      const thread = await service.api<{ id: string }>("POST", "/api/threads", {
        project_id: projectId, engine: "codex", title: "Workspace defaults",
        model: null, worktree: null, skill_profile: null,
      });
      const path = `/api/crew/projects/${projectId}/futures`;
      const read = () => service.api<FuturesProject>("GET", path);
      expect(await read()).toEqual({ enabled: true, experiments: [] });

      const { ordinaryThread, errors } = watchThread(page, service.page, thread.id);
      await page.addInitScript((stored) => localStorage.setItem("orbyn.prefs.v1", JSON.stringify(stored)), prefs);
      await page.setViewportSize(wide);
      // Futures belongs to a project conversation, independent of delegation mode.
      const explore = page.getByRole("menuitem", { name: "Explore consequences" });
      await page.goto(`${service.page}#/new/scratch`);
      await expect(page.getByRole("textbox", { name: "Message", exact: true })).toBeVisible();
      await expect(explore).toHaveCount(0);
      await service.api("PATCH", `/api/threads/${thread.id}`, { archived: true });
      const opening = ordinaryThread();
      await page.goto(`${service.page}#/threads/${thread.id}`);
      expect((await opening).status()).toBe(404);
      const root = page.locator("html");
      await expect(root).toHaveAttribute("data-theme", prefs.theme);
      await expect.poll(() => root.getAttribute("data-preset")).toBe(prefs.darkPreset);

      const dialog = page.getByRole("dialog", { name: "Explore consequences" });
      const button = (name: string) => dialog.getByRole("button", { name, exact: true });
      await expect(page.getByText("This thread is archived and read-only.")).toBeVisible();
      await expect(explore).toHaveCount(0);
      // The explorer excludes archived conversations. Restoring one must
      // resume its own scoped checkout lookup, never an unscoped fallback.
      const checkout = page.waitForResponse((response) => {
        const url = new URL(response.url());
        return url.pathname === `/api/projects/${projectId}/worktrees` && url.searchParams.get("thread") === thread.id;
      });
      await page.getByRole("button", { name: "Unarchive", exact: true }).click();
      expect((await checkout).status()).toBe(200);
      await page.getByRole("button", { name: "Composer actions" }).click();
      await expect(explore).toBeVisible();
      await expect(explore).toHaveAttribute("aria-haspopup", "dialog");
      await expect(page.getByRole("tablist", { name: "Reply scope" })).toBeVisible();
      await expect(explore).toHaveAttribute("title", "Explore consequences");
      await explore.press("Enter");
      await expect(dialog.getByRole("button", { name: "Example" })).toHaveText("Workspace theme");
      await expect(dialog.getByRole("button", { name: "Experiment", exact: true })).toHaveText("Find a missing decision");
      await expect(button("Preview experiment")).toBeEnabled();
      await expect(dialog.getByRole("button", { name: /enable|disable/i })).toHaveCount(0);
      await expect(dialog.getByText("Replays and decisions stay on this device.")).toBeVisible();
      if (look === "light") await capture(page, dialog, info, "crew-futures-entry");
      await button("Preview experiment").click();
      const heading = dialog.getByRole("heading", { name: /Workspace theme.*Find a missing decision/ });
      await expect(heading).toBeFocused();
      await expect(dialog.getByRole("status").filter({ hasText: "Ready to replay" })).toBeVisible();
      if (look === "light") await capture(page, dialog, info, "crew-futures-preview");
      const preview = await read();
      expect(preview.experiments).toHaveLength(1);
      expect(preview.experiments[0]).toMatchObject({
        projectId, threadId: thread.id, status: "proposed", operation: { kind: "paradox", fixture: "theme" },
      });

      await button("Run replay").click();
      await expect(dialog.getByRole("status").filter({ hasText: "Decision needed" })).toBeVisible();
      const pair = dialog.getByRole("table", { name: "Two histories" });
      await expect(pair.getByRole("rowheader")).toHaveText(["Inherited", "Chose explicitly"]);
      await expect(pair.getByRole("cell")).toHaveText(["Dark", "Light", "Light", "Dark", "Dark", "Light"]);
      await button("Reset default").click();
      await expect(pair.getByRole("cell")).toHaveText(["Dark", "Dark", "Dark", "Dark"]);
      await button("Change default to Light").click();
      await expect(dialog.getByRole("button", { name: "Your decision" })).toHaveText("Choose a rule or defer");
      await expect(button("Save decision")).toBeDisabled();
      if (look === "light") await capture(page, dialog, info, "crew-futures-paradox");
      await capture(page, dialog, info, look + "-decision-wide");
      await page.setViewportSize(narrow);
      if (look === "light") await capture(page, dialog, info, "crew-futures-narrow");
      await capture(page, dialog, info, look + "-decision-narrow");
      await dialog.getByRole("button", { name: "Your decision" }).click();
      await page.getByRole("option", { name: "Keep personal choices", exact: true }).click();
      await button("Save and replay").click();
      await expect(dialog.getByRole("status").filter({ hasText: "Decision recorded" })).toBeVisible();
      const replay = dialog.getByRole("table", { name: "Replayed rule" });
      await expect(replay.getByRole("cell")).toHaveText(["Light", "Dark"]);
      await expect(dialog.getByRole("button", { name: "Your decision" })).toHaveCount(0);
      await replay.scrollIntoViewIfNeeded();
      await capture(page, dialog, info, look + "-recorded-narrow");

      await page.setViewportSize(wide);
      await page.keyboard.press("Escape");
      await expect(dialog).toHaveCount(0);
      await expect(page.getByRole("button", { name: "Composer actions" })).toBeFocused();
      const reloading = ordinaryThread();
      await page.reload();
      expect((await reloading).status()).toBe(404);
      await page.getByRole("button", { name: "Composer actions" }).click();
      await expect(explore).toBeVisible();
      await explore.click();
      const history = dialog.getByRole("button", { name: /Workspace theme.*Decision recorded/ });
      await expect(history).toBeVisible();
      if (look === "light") await capture(page, dialog, info, "crew-futures-history");
      await history.click();
      await expect(replay.getByRole("cell")).toHaveText(["Light", "Dark"]);
      await expect(dialog.getByText("Saved choice", { exact: true })).toBeVisible();
      if (look === "light") await capture(page, dialog, info, "crew-futures-recorded");
      await capture(page, dialog, info, look + "-history-wide");
      const saved = await read();
      expect(saved.experiments).toHaveLength(1);
      expect(saved.experiments[0]).toMatchObject({
        id: preview.experiments[0]?.id, status: "recorded",
        decision: { choice: "preserve", digest: preview.experiments[0]?.digest },
      });
      expect(errors).toEqual([]);
    } finally {
      await service.stop();
    }
  });
}

test("Crew Futures compares a custom rule, design alternatives, a conflict and offline restarts", async ({ page }, info) => {
  test.setTimeout(90_000);
  const { service, projectId } = await startProject({ crewPreview: true, fakeEngines: true });
  try {
    const thread = await service.api<{ id: string }>("POST", "/api/threads", {
      project_id: projectId, engine: "codex", title: "Project appearance",
      model: null, worktree: null, skill_profile: null,
    });
    const { ordinaryThread, errors } = watchThread(page, service.page, thread.id);
    await page.addInitScript(() => localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ theme: "light" })));
    await page.setViewportSize(wide);
    const opening = ordinaryThread();
    await page.goto(`${service.page}#/threads/${thread.id}`);
    expect((await opening).status()).toBe(404);
    await page.getByRole("button", { name: "Composer actions" }).click();
    await page.getByRole("menuitem", { name: "Explore consequences" }).click();
    const dialog = page.getByRole("dialog", { name: "Explore consequences" });
    const button = (name: string) => dialog.getByRole("button", { name, exact: true });
    const field = (name: string) => dialog.getByRole("button", { name, exact: true });
    const choose = async (name: string, option: string) => {
      await field(name).click();
      await page.getByRole("option", { name: option, exact: true }).click();
    };
    const table = (name: string) => dialog.getByRole("table", { name, exact: true });
    const run = async () => {
      await button("Preview experiment").click();
      await expect(dialog.getByRole("status").filter({ hasText: "Ready to replay" })).toBeVisible();
      await button("Run replay").click();
    };
    const frame = (name: string) => capture(page, dialog, info, "crew-futures-" + name);
    await dialog.getByText("Model a project setting", { exact: true }).click();
    await expect(button("Preview experiment")).toBeDisabled();
    await dialog.getByRole("textbox", { name: "Setting name" }).fill("Project appearance");
    await frame("setup");
    await choose("Saved state", "Value and personal override");
    await choose("After restart", "Read the personal override");
    await run();
    await expect(dialog.getByText("The stored state retains the distinction", { exact: true })).toBeVisible();
    await expect(field("Your decision")).toHaveCount(0);
    await expect(table("Two histories").getByRole("cell")).toHaveText(["Light", "Light", "Light", "Dark", "Dark", "Light"]);
    await frame("custom-preserved");

    // The service fixture ships only 'how'. The omitted skill must still name its affected check.
    const skills = dialog.getByText(/^Skills · 1 selected$/);
    await skills.click();
    await expect(dialog.getByText("how", { exact: true })).toBeVisible();
    const missing = dialog.locator(".futures-skill").filter({ hasText: "orbyn-data-migration" });
    await expect(missing).toContainText("Unavailable");
    await expect(missing).toContainText("Verify upgrade, existing-record compatibility, and recovery on stored data");
    await missing.scrollIntoViewIfNeeded();
    await frame("skills");
    await button("Experiments").click();
    await expect(field("Saved state")).toHaveText("Value and personal override");
    await choose("After restart", "Follow the new default");
    await choose("Agreed rule", "Keep personal choices");
    await run();
    await expect(dialog.getByText("The model breaks the agreed rule", { exact: true })).toBeVisible();
    await expect(field("Your decision")).toHaveCount(0);
    await expect(table("Two histories").getByRole("cell")).toHaveText(["Light", "Light", "Light", "Light", "Dark", "Light"]);
    await frame("custom-regression");

    await button("Experiments").click();
    await choose("Experiment", "Rehearse a policy change");
    await run();
    await expect(table("Storage designs").getByRole("rowheader")).toHaveText(["Separate override", "Source flag"]);
    await expect(table("Storage designs").getByRole("cell")).toHaveText(["Dark", "Dark", "Yes", "Light", "Light", "No"]);
    await frame("rehearse");

    await button("Experiments").click();
    await choose("Experiment", "Combine behaviors");
    const immediate = dialog.getByRole("checkbox", { name: "Enforce policy immediately" });
    const personal = dialog.getByRole("checkbox", { name: "Keep personal choices" });
    await immediate.check();
    await run();
    await expect(table("Conflicting requirements").getByRole("rowheader")).toHaveText(["Allow offline access", "Enforce policy immediately"]);
    await expect(table("Model comparison").getByRole("rowheader")).toHaveText(["Model 1", "Model 2"]);
    await frame("conflict");
    await button("Revise requirements").click();
    await expect(personal).toBeFocused();
    await expect(immediate).toBeChecked();
    await immediate.uncheck();
    await run();
    await expect(table("Model comparison").getByRole("rowheader")).toHaveText(["Model 1", "Model 2", "Combined"]);
    await expect(table("Model comparison").getByRole("cell")).toHaveText(["Dark", "Unavailable", "Light", "Dark", "Dark", "Dark"]);
    await expect(table("Conflicting requirements")).toHaveCount(0);
    await expect(dialog.getByText("Allow offline access · Passed", { exact: true })).toBeVisible();
    await frame("combine");

    await button("Experiments").click();
    await choose("Experiment", "Test an offline restart");
    await run();
    await expect(table("Offline restarts").getByRole("rowheader")).toHaveText(["0", "1"]);
    await expect(table("Offline restarts").getByRole("cell")).toHaveText(["Light", "Light", "Light", "Dark", "Dark", "Light"]);
    await expect(dialog.getByText("First failure after 1 missed update.", { exact: true })).toBeVisible();
    await frame("stress");

    const saved = await service.api<FuturesProject>("GET", `/api/crew/projects/${projectId}/futures`);
    expect(saved.experiments).toHaveLength(6);
    expect(saved.experiments.filter((row) => row.operation.kind === "combine").map((row) => row.status).sort())
      .toEqual(["awaitingDecision", "completed"]);
    expect(saved.experiments.filter((row) => row.model?.label === "Project appearance")).toHaveLength(2);
    expect(errors).toEqual([]);
  } finally {
    await service.stop();
  }
});
