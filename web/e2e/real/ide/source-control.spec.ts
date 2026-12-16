import { expect, test } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { writeFile } from "node:fs/promises";
import { join } from "node:path";
import { startProject } from "../service";

test("Source Control reads and stages one literal checkout path without creating a chat", async ({ page }) => {
  test.setTimeout(60_000);
  const { service } = await startProject();
  const git = (...args: string[]) => execFileSync("git", args, { cwd: service.repo, encoding: "utf8" });
  try {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(service.page);
    await page.getByRole("group", { name: "Workspace mode" }).getByRole("button", { name: "Code", exact: true }).click();
    const code = page.getByRole("region", { name: "Code workspace" });
    await code.getByRole("button").filter({ hasText: service.repo }).click();
    await code.getByRole("button", { name: "Source Control", exact: true }).click();
    const tool = code.getByRole("complementary", { name: "Source Control" });
    await expect(tool.getByText("Working tree clean")).toBeVisible();
    git("mv", "README.md", "guide.md");
    await writeFile(join(service.repo, "notes [1].txt"), "untracked\n");
    await writeFile(join(service.repo, "image.bin"), Buffer.from([0, 255, 0, 1]));
    await tool.getByRole("button", { name: "Refresh changes" }).click();
    await expect(tool.getByRole("button", { name: "Unstage README.md" })).toBeVisible();
    await expect(tool.getByRole("button", { name: "Unstage guide.md" })).toBeVisible();
    await expect(tool.locator('button[title="image.bin"]')).toContainText("Binary");
    await expect(tool.locator('button[title="notes [1].txt"]')).toContainText("Untracked");
    await tool.locator('button[title="image.bin"]').click();
    await expect(code.locator(".code-patch")).toContainText("Binary files");
    await code.getByRole("button", { name: "Close diff" }).click();
    const stage = tool.getByRole("button", { name: "Stage notes [1].txt", exact: true });
    const unstage = tool.getByRole("button", { name: "Unstage notes [1].txt", exact: true });
    await stage.click();
    await expect(unstage).toBeVisible();
    const staged = () => git("diff", "--cached", "--no-renames", "--name-only").trim().split("\n").sort();
    expect(staged()).toEqual(["README.md", "guide.md", "notes [1].txt"]);
    await unstage.click();
    await expect(stage).toBeVisible();
    expect(staged()).toEqual(["README.md", "guide.md"]);
    expect(await service.api("GET", "/api/threads")).toEqual([]);
  } finally { await service.stop(); }
});
