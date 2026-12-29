import { expect, test } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { writeFile } from "node:fs/promises";
import { join } from "node:path";
import { desktopPerson } from "../desktop-person";
import { startProject } from "../service";

test("Source Control reads and stages one literal checkout path without creating a chat", async ({ page }) => {
  test.setTimeout(60_000);
  const { service } = await startProject({ parentStdin: true });
  const git = (...args: string[]) => execFileSync("git", args, { cwd: service.repo, encoding: "utf8" });
  try {
    await page.setViewportSize({ width: 1440, height: 900 });
    await desktopPerson(page, service.personKey ?? "");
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
    const image = tool.getByTitle("image.bin", { exact: true });
    const notes = tool.getByTitle("notes [1].txt", { exact: true });
    await expect(image.getByTitle("untracked (binary)", { exact: true })).toHaveText("U");
    await expect(notes.getByTitle("untracked", { exact: true })).toHaveText("U");
    await image.click();
    await expect(code.getByText("Binary file changed — text diff unavailable.", { exact: true })).toBeVisible();
    await code.getByRole("button", { name: "Close diff" }).click();
    const stage = tool.getByRole("button", { name: "Stage notes [1].txt", exact: true });
    const unstage = tool.getByRole("button", { name: "Unstage notes [1].txt", exact: true });
    // Row actions accept pointer events only on hover or keyboard focus.
    await notes.hover();
    await stage.click();
    await expect(unstage).toBeVisible();
    const staged = () => git("diff", "--cached", "--no-renames", "--name-only").trim().split("\n").sort();
    expect(staged()).toEqual(["README.md", "guide.md", "notes [1].txt"]);
    await notes.hover();
    await unstage.click();
    await expect(stage).toBeVisible();
    expect(staged()).toEqual(["README.md", "guide.md"]);
    expect(await service.api("GET", "/api/threads")).toEqual([]);
  } finally { await service.stop(); }
});
