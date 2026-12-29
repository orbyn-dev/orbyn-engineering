import { expect, test } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { desktopPerson } from "../desktop-person";
import { startProject } from "../service";

const mib = 1024 * 1024;
const editable = ("x".repeat(127) + "\n").repeat(mib / 128);

async function seedCheckout(repo: string) {
  const folder = join(repo, "many");
  await mkdir(folder);
  // Bound open descriptors and keep the generated directory out of the untracked diff.
  await Promise.all(Array.from({ length: 16 }, async (_, worker) => {
    for (let i = worker; i < 10_000; i += 16) {
      await writeFile(join(folder, `row-${String(i).padStart(4, "0")}.txt`), i === 9999 ? "last entry" : "");
    }
  }));
  await writeFile(join(repo, "editable.txt"), editable);
  await writeFile(join(repo, "oversized.txt"), editable.repeat(4) + "x");
  await writeFile(join(repo, "patch.txt"), "base\n");
  const git = (...args: string[]) => execFileSync("git", args, { cwd: repo, timeout: 20_000, stdio: "ignore" });
  git("add", "--", "many", "editable.txt", "oversized.txt", "patch.txt");
  git("-c", "user.name=Fixture", "-c", "user.email=fixture@example.test", "commit", "-qm", "Stress fixture");
  await writeFile(join(repo, "patch.txt"), Array.from({ length: 5000 }, (_, i) => `change ${i}\n`).join(""));
}

test("Code filters 10,000 files, bounds previews, saves 1 MiB and navigates a large diff", async ({ page }) => {
  test.setTimeout(120_000);
  const { service } = await startProject({ builtUi: true, parentStdin: true });
  try {
    await seedCheckout(service.repo);
    await page.setViewportSize({ width: 1440, height: 900 });
    await desktopPerson(page, service.personKey ?? "");
    await page.goto(service.page);
    await page.getByRole("group", { name: "Workspace mode" }).getByRole("button", { name: "Code", exact: true }).click();
    const code = page.getByRole("region", { name: "Code workspace" });
    await code.getByRole("button").filter({ hasText: service.repo }).click();
    const row = (path: string) => code.locator(`.code-tools button[title="${path}"]`);
    await row("many").click();
    const filter = code.getByRole("textbox", { name: "Filter many", exact: true });
    await expect(filter).toBeVisible({ timeout: 15_000 });
    const listed = code.locator('.code-tools button[title^="many/"]');
    await expect(listed).toHaveCount(200);
    for (const remaining of [800, 600, 400, 200]) {
      await code.getByRole("button", { name: `Show ${remaining} more` }).click();
    }
    await expect(listed).toHaveCount(1000);
    await filter.fill("row-9999");
    await expect(listed).toHaveCount(1);
    await expect(code.getByLabel("Filter this folder", { exact: true })).toHaveValue("");
    await row("many/row-9999.txt").click();
    await expect(code.getByRole("textbox", { name: "many/row-9999.txt" })).toContainText("last entry");
    await row("many").click();

    await row("oversized.txt").click();
    await expect(code.getByText("This file exceeds the preview limit.")).toBeVisible();
    await expect(code.getByRole("button", { name: "Open full file" })).toBeEnabled();
    await expect(code.getByRole("button", { name: "Save file", exact: true })).toBeDisabled();

    await row("editable.txt").click();
    const editor = code.getByRole("textbox", { name: "editable.txt" });
    await expect(editor).toBeEditable({ timeout: 15_000 });
    await editor.focus();
    await page.keyboard.insertText("saved ");
    await page.keyboard.press("ControlOrMeta+s");
    await expect.poll(async () => (await readFile(join(service.repo, "editable.txt"), "utf8")) === "saved " + editable,
      { timeout: 15_000 }).toBe(true);

    await code.getByRole("button", { name: "Source Control", exact: true }).click();
    await code.getByRole("complementary", { name: "Source Control" }).getByTitle("patch.txt", { exact: true }).click();
    const patch = code.getByRole("group", { name: "Patch", exact: true });
    await expect(patch).toContainText("change 0");
    const expand = code.getByRole("button", { name: "Show anyway" });
    await expand.click();
    await expect(expand).toHaveCount(0);
    // The last row is only mounted when the diff viewport reaches it.
    await code.locator(".ide-diff-scroll").evaluate((pane) => pane.scrollTo(0, pane.scrollHeight));
    const last = patch.getByText("Added: change 4999", { exact: true });
    await expect(last).toBeInViewport();
    await code.getByRole("button", { name: "Close diff" }).click();
    await expect(editor).toBeEditable();
    expect(await service.api("GET", "/api/threads")).toEqual([]);
  } finally {
    await service.stop();
  }
});
