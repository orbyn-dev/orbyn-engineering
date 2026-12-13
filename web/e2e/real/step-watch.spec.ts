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
    await popover.getByLabel("Plan step").selectOption({ label: "Verify CSV" });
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
