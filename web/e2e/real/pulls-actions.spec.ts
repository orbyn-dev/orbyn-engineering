import { expect, test, type Page } from "@playwright/test";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { startReviewProject } from "./workspace/reviewFixtures";
import { threadIdOf, type PullFixture, type Service } from "./service";

/**
 * Pull request screen actions against the real service and stand-in forge:
 * View log, Re-run, Fix in a thread, and Open the file.
 */

const PATCH = "@@ -1,2 +1,3 @@\n keep\n-old\n+new\n+more";
const fixtures: PullFixture[] = [
  {
    number: 1,
    title: "Failing check pull",
    createdAt: "2026-08-01T00:00:00Z",
    headRefName: "feat-actions",
    baseRefName: "main",
    author: { login: "ada" },
    statusCheckRollup: [{ conclusion: "FAILURE", status: "COMPLETED" }],
    checks: [
      { name: "lint", state: "SUCCESS", bucket: "pass", link: "https://example.com/lint", workflow: "CI", description: "" },
      {
        name: "e2e",
        state: "FAILURE",
        bucket: "fail",
        link: "https://github.com/o/r/actions/runs/555",
        workflow: "CI",
        description: "login ignores unsafe next values",
      },
    ],
    files: [
      { filename: "src/a.ts", status: "modified", additions: 2, deletions: 1, patch: PATCH },
    ],
  },
];

let service: Service;
let projectId = "";
const detail = (page: Page) => page.getByRole("article", { name: "Failing check pull" });

test.beforeAll(async () => {
  ({ service, projectId } = await startReviewProject(fixtures));
  mkdirSync(join(service.repo, "src"), { recursive: true });
  writeFileSync(join(service.repo, "src/a.ts"), "export const a = 1;\n");
});
test.afterAll(() => service?.stop());
test.beforeEach(({ page }) => page.setViewportSize({ width: 1500, height: 1000 }));

test("failing checks offer View log, Re-run, and Fix in a thread", async ({ page }) => {
  test.setTimeout(90_000);
  await page.goto(`${service.page}#/pulls/${projectId}/1`);
  const article = detail(page);
  await expect(article).toBeVisible({ timeout: 30_000 });

  const banner = article.locator(".pulls-banner");
  await expect(banner.getByRole("link", { name: "View log" })).toHaveAttribute("href", "https://github.com/o/r/actions/runs/555");
  await expect(banner.getByRole("button", { name: "Fix in a thread" })).toBeVisible();

  await article.getByRole("tab", { name: /^Checks/ }).click();
  await expect(article.getByRole("button", { name: "Re-run" })).toBeVisible();
  await article.getByRole("button", { name: "Re-run" }).click();
  const rerunDialog = page.getByRole("dialog", { name: "Re-run e2e?" });
  await expect(rerunDialog).toBeVisible();
  await rerunDialog.getByRole("button", { name: "Re-run" }).click();
  await expect(page.getByText("Re-run started")).toBeVisible();
  await expect.poll(() => service.ghCalls().some((call) => call[0] === "run" && call[1] === "rerun" && call[2] === "555" && call[3] === "--failed")).toBe(true);

  await article.getByRole("button", { name: "Fix in a thread" }).click();
  await expect(page).toHaveURL(/#\/threads\//);
  const threadId = threadIdOf(page);
  const composer = page.getByRole("textbox");
  await expect(composer).toHaveValue(/Failing check pull/);
  await expect(composer).toHaveValue(/e2e/);
  const messages = await service.api<{ role: string; text: string }[]>("GET", `/api/threads/${threadId}/messages`);
  expect(messages).toEqual([]);
});

test("Open the file on a PR file header opens the file in Code", async ({ page }) => {
  test.setTimeout(90_000);
  await page.goto(`${service.page}#/pulls/${projectId}/1`);
  const article = detail(page);
  await expect(article).toBeVisible({ timeout: 30_000 });

  await article.getByRole("tab", { name: /^Files changed/ }).click();
  await article.getByRole("button", { name: "Open in Code: src/a.ts" }).click();
  const code = page.getByRole("region", { name: "Code workspace" });
  const editor = code.getByRole("textbox", { name: "src/a.ts", exact: true });
  await expect(editor).toBeVisible({ timeout: 30_000 });
  await expect(editor).toContainText("export const a = 1;");
});
