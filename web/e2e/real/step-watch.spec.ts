import { execFileSync } from "node:child_process";
import { expect, test } from "@playwright/test";
import type { StepWatch } from "../../src/generated/StepWatch";
import { startProject } from "./service";

test("an observed PR keeps one card through a failed check, a comment and recovery without waking the thread", async ({ page }) => {
  const head = "8eac531" + "a".repeat(33);
  const failed = { name: "CSV round trip", conclusion: "failure" };
  const { service, projectId } = await startProject({
    crewPreview: true, fakeEngines: true, forge: [{
      number: 7, title: "Export invoices", headRefOid: head, stepChecks: [failed],
    }],
  });
  try {
    // The service scopes the stand-in's API calls by the origin URL. No fetch or push is needed.
    execFileSync("git", ["remote", "set-url", "origin", "https://github.com/o/r.git"], { cwd: service.repo });
    const thread = await service.api<{ id: string }>("POST", "/api/threads", {
      project_id: projectId, engine: "codex", title: "Verify invoices",
    });
    const base = `/api/threads/${thread.id}`;
    await service.api("POST", `${base}/pulls`, { number: 7 });
    await service.api("POST", `${base}/session-plan`, {
      expected_revision: 0, plan: {
        id: "", title: "Export invoices", markdown: "Verify the export.", constraints: "Keep the CSV format.",
        steps: [{ id: "csv", title: "Verify CSV", completed: false }],
      },
    });
    const cards = () => service.api<StepWatch[]>("GET", `${base}/step-watches`);
    const pass = () => service.api("POST", "/api/watches/check");
    await page.goto(`${service.page}#/threads/${thread.id}`);
    await page.locator(".pr-chip").click();
    const popover = page.getByRole("dialog", { name: "Pull requests" });
    await popover.getByRole("button", { name: "Watch this step" }).click();
    await popover.getByRole("button", { name: "Plan step" }).click();
    await page.getByRole("option", { name: "Verify CSV", exact: true }).click();
    await popover.getByRole("button", { name: "Watch this step" }).click();
    await expect.poll(async () => (await cards()).filter((card) => card.active).length).toBe(1);
    service.ghEdit(7, { issueComments: [{ id: 11, body: "Any update?", user: { login: "ada" }, created_at: "2026-10-01T00:00:00Z" }] });
    await pass();
    await pass();
    const alerts = () => service.api<StepWatch[]>("GET", "/api/step-watches/needs-you");
    const waiting = await alerts();
    expect(waiting).toHaveLength(1);
    expect(waiting[0]).toMatchObject({ number: 7, status: "failing", head, step_title: "Verify CSV" });
    await page.goto(`${service.page}#/crew/inbox?project=${projectId}`);
    await page.reload();
    const card = page.getByRole("article", { name: "Watched checks for PR #7" });
    await expect(card).toContainText("CSV round trip");
    await card.getByRole("button", { name: "Review fix with Crew" }).click();
    const preview = page.getByRole("dialog", { name: "Start a crew" });
    await expect(preview).toContainText("Keep the CSV format.");
    await preview.getByRole("button", { name: "Cancel" }).click();
    await page.setViewportSize({ width: 360, height: 760 });
    await expect(card).toBeVisible();
    expect(await card.evaluate((node) => node.scrollWidth <= node.clientWidth + 1)).toBe(true);
    service.ghEdit(7, { stepChecks: [{ ...failed, conclusion: "success" }] });
    await pass();
    expect(await alerts()).toEqual([]);
    expect(await cards()).toMatchObject([{ id: waiting[0]!.id, status: "passing", needs_you: false }]);
    await page.goto(`${service.page}#/crew/activity?project=${projectId}`);
    await expect(card).toContainText("Checks passed");
    await card.getByRole("button", { name: "Stop watching" }).click();
    await expect(card).toContainText("Watch stopped");
    expect(await service.api("GET", `${base}/queue`)).toEqual([]);
    expect(await service.api("GET", `${base}/messages`)).toEqual([]);
    expect(await service.api("GET", `${base}/watches`)).toEqual([]);
  } finally {
    await service.stop();
  }
});

test("the service timer observes a failure while the browser is away and never wakes the thread", async ({ page }) => {
  // The lifecycle watches every second 60-second tick. Allow one full interval and service startup.
  test.setTimeout(190_000);
  const head = "9ebc012" + "b".repeat(33);
  const { service, projectId } = await startProject({
    crewPreview: true, fakeEngines: true,
    forge: [{ number: 8, title: "Invoice totals", headRefOid: head, stepChecks: [] }],
  });
  try {
    execFileSync("git", ["remote", "set-url", "origin", "https://github.com/o/r.git"], { cwd: service.repo });
    const thread = await service.api<{ id: string }>("POST", "/api/threads", {
      project_id: projectId, engine: "codex", title: "Observe invoice totals",
    });
    const base = `/api/threads/${thread.id}`;
    await service.api("POST", `${base}/pulls`, { number: 8 });
    await service.api("POST", `${base}/session-plan`, {
      expected_revision: 0, plan: {
        id: "", title: "Invoice totals", markdown: "Verify rounding.", constraints: "Preserve currency precision.",
        steps: [{ id: "rounding", title: "Verify rounding", completed: false }],
      },
    });
    const manual: string[] = [];
    page.on("request", (req) => {
      if (new URL(req.url()).pathname === "/api/watches/check") manual.push(req.method());
    });
    await page.goto(`${service.page}#/threads/${thread.id}`);
    await page.getByRole("button", { name: "#8, Pull requests", exact: true }).press("Enter");
    const popover = page.getByRole("dialog", { name: "Pull requests" });
    const open = popover.getByRole("button", { name: "Watch this step" });
    await expect(open).toBeEnabled();
    await open.press("Enter");
    const choice = popover.getByRole("button", { name: "Plan step" });
    await expect(choice).toBeEnabled();
    await choice.focus();
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("ArrowDown");
    await page.keyboard.press("Enter");
    await expect(choice).toHaveText("Verify rounding");
    await expect(choice).toBeFocused();
    await page.keyboard.press("Tab");
    await expect(open).toBeFocused();
    await page.keyboard.press("Enter");
    const linked = popover.getByRole("article", { name: "Watched checks for PR #8" });
    await expect(linked).toContainText("Waiting for checks");
    await expect(linked).toContainText("Verify rounding");
    await page.goto("about:blank");
    service.ghEdit(8, {
      stepChecks: [{ name: "Currency rounding", conclusion: "failure" }],
      issueComments: [{ id: 12, body: "Please check this.", user: { login: "ada" }, created_at: "2026-10-01T00:00:00Z" }],
    });
    const alerts = () => service.api<StepWatch[]>("GET", "/api/step-watches/needs-you");
    await expect.poll(alerts, { timeout: 150_000, intervals: [1000, 2500, 5000] }).toMatchObject([{
      active: true, needs_you: true, head, number: 8, status: "failing", coverage: "current",
      checks: [{ name: "Currency rounding", state: "fail" }], step: { step_id: "rounding", revision: 1 },
    }]);
    expect(service.ghCalls().some((args) => args.some((arg) => arg.includes(`/commits/${head}/check-runs`)))).toBe(true);
    await page.goto(`${service.page}#/crew/activity?project=${projectId}`);
    const card = page.getByRole("article", { name: "Watched checks for PR #8" });
    await expect(card).toContainText("Currency rounding");
    await card.getByRole("button", { name: "Stop watching" }).press("Enter");
    await expect(card).toContainText("Watch stopped");
    expect(await alerts()).toEqual([]);
    expect(await service.api("GET", `${base}/step-watches`)).toMatchObject([{
      number: 8, head, active: false, needs_you: false, status: "stopped",
    }]);
    expect(await service.api("GET", `${base}/queue`)).toEqual([]);
    expect(await service.api("GET", `${base}/messages`)).toEqual([]);
    expect(await service.api("GET", `${base}/watches`)).toEqual([]);
    expect(manual).toEqual([]);
  } finally {
    await service.stop();
  }
});
