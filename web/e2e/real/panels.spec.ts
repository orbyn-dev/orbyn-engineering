import { expect, test, type Page } from "@playwright/test";
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { chatSettled, chatTop, expectChatUntouched, mainTop, wheelBothEnds } from "./panel-scroll";
import { openDetails, openPanelTab, send, settled, startProject, threadIdOf, type Service } from "./service";

/** The chat, the panels and the sidebar scroll on their own. */

let service: Service;
let projectId = "";

const chat = (page: Page) => page.getByRole("log", { name: "Thread messages" });
const gap = (page: Page) =>
  chat(page).evaluate((element) => element.scrollHeight - element.scrollTop - element.clientHeight);

/**
 * Parks the chat near 600px. A finished turn folds first, which would move the position set here. Rows that mount at the
 * new place are then measured, and the view shifts by the difference so the row at its top stays put, so the park only
 * counts once that has settled too.
 */
async function parkChat(page: Page) {
  await chatSettled(page);
  await chat(page).evaluate((element) => {
    element.scrollTop = 600;
  });
  await chatSettled(page);
}

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ scenes: true }));
  const lines = Array.from({ length: 400 }, (_, at) => `line ${at}`).join("\n");
  writeFileSync(join(service.repo, "big.txt"), `${lines}\n`);
  execFileSync("git", ["add", "."], { cwd: service.repo });
  execFileSync("git", ["-c", "user.name=T", "-c", "user.email=t@example.com", "commit", "-qm", "Big"], { cwd: service.repo });
  writeFileSync(join(service.repo, "big.txt"), `${lines.replaceAll("line", "changed")}\n`);
});
test.afterAll(() => service.stop());

async function longThread(page: Page, scene = "[scene:long]") {
  await page.setViewportSize({ width: 1500, height: 520 });
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, scene);
  await expect(page).toHaveURL(/#\/threads\//);
}

test("each panel scrolls alone, past both ends, with the chat parked mid-way", async ({ page }) => {
  await longThread(page);
  await settled(service, threadIdOf(page));
  await expect(page.getByText("Paragraph 120 of a long answer.")).toBeVisible();
  await parkChat(page);
  await page.waitForTimeout(100);

  const parked = await chatTop(page);
  await openPanelTab(page, "Diff");
  await page.locator("[data-diff-file='big.txt']").waitFor();
  expect(await chatTop(page)).toBe(parked);
  await expectChatUntouched(page, page.locator(".d2 .l").nth(20));
  // The file's lines scroll inside the panel's own view, past both ends, and not the chat.
  expect(await page.locator(".x2main").evaluate((element) => element.scrollTop)).toBeGreaterThan(0);

  await page.keyboard.press("ControlOrMeta+p");
  await page.getByRole("dialog", { name: "Command palette" }).getByRole("combobox", { name: "Search" }).fill("big.txt");
  await page.getByRole("dialog", { name: "Command palette" }).getByRole("option", { name: /big\.txt/ }).click();
  const preview = page.getByRole("region", { name: "Read big.txt", exact: true });
  await expectChatUntouched(page, preview);
  expect(await preview.evaluate((element) => element.scrollTop)).toBeGreaterThan(0);
});

test("images and binaries open from the raw route, and oversized text opens in full on request", async ({ page }) => {
  const pixel = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";
  writeFileSync(join(service.repo, "pixel.png"), Buffer.from(pixel, "base64"));
  writeFileSync(join(service.repo, "blob.bin"), Buffer.from([0, 1, 2, 0x41, 0x42, 0xff]));
  writeFileSync(join(service.repo, "huge.log"), `start of the log\n${"x".repeat(5_000_000)}`);
  await longThread(page);
  await settled(service, threadIdOf(page));
  const palette = page.getByRole("dialog", { name: "Command palette" });
  const open = async (name: string) => {
    await page.keyboard.press("ControlOrMeta+p");
    await palette.getByRole("combobox", { name: "Search" }).fill(name);
    await palette.getByRole("option", { name: new RegExp(name.replace(".", "\\.")) }).first().click();
  };

  await open("pixel.png");
  const image = page.getByRole("img", { name: "pixel.png" });
  await expect.poll(() => image.evaluate((element: HTMLImageElement) => element.naturalWidth)).toBe(1);
  await expect(page.getByRole("link", { name: "Save file" })).toHaveAttribute("href", /download=true/);

  await open("blob.bin");
  // A file with no text has no editor (editor-binary): it says so and gives its size.
  await expect(page.getByText("Can’t show this file")).toBeVisible();
  await expect(page.getByText(/blob\.bin is a binary file \(6 B\)/)).toBeVisible();

  await open("huge.log");
  // editor-large: over the 4 MiB read cap nothing is read until the person asks for the whole file.
  await expect(page.getByText("Not opened · 4.8 MiB.")).toBeVisible();
  const preview = page.getByRole("region", { name: "Read huge.log", exact: true });
  await expect(preview).toHaveCount(0);
  await expect(page.getByRole("textbox", { name: "Edit huge.log" })).toHaveCount(0);
  await page.getByRole("button", { name: "Open anyway" }).click();
  await expect(page.getByText("Opened in full · 4.8 MiB.")).toBeVisible();
  await expect(preview).toBeVisible();
  // Check the entire payload in the browser without serializing 5 MB into a failure report.
  const complete = await preview.locator(".fv-txt").evaluateAll((lines) =>
    lines.map((line) => line.textContent).join("") === "start of the log\n" + "x".repeat(5_000_000),
  );
  expect(complete).toBe(true);
});

test("a historical turn shows file changes without per-file restore", async ({ page }) => {
  const notes = join(service.repo, "notes.txt");
  writeFileSync(notes, "as committed\n");
  execFileSync("git", ["add", "notes.txt"], { cwd: service.repo });
  execFileSync("git", ["-c", "user.name=T", "-c", "user.email=t@example.com", "commit", "-qm", "Notes"], { cwd: service.repo });
  await longThread(page, "[scene:edit]");
  await settled(service, threadIdOf(page));
  expect(readFileSync(notes, "utf8")).toBe("changed by the agent\n");

  await openPanelTab(page, "Diff");
  await page.getByRole("button", { name: /^Scope: / }).click();
  await page.getByRole("menuitem", { name: "Turn", exact: true }).click();
  await expect(page.getByRole("group", { name: "Changed files" }).getByRole("button", { name: /^Modified notes\.txt/ })).toBeVisible();
  await expect(page.getByRole("button", { name: "Restore notes.txt to before this turn" })).toHaveCount(0);
  expect(readFileSync(notes, "utf8")).toBe("changed by the agent\n");
});

test("the details card and terminal keep the wheel to themselves", async ({ page }) => {
  await longThread(page);
  await settled(service, threadIdOf(page));
  await parkChat(page);
  await expectChatUntouched(page, await openDetails(page));

  await page.keyboard.press("ControlOrMeta+j");
  const terminal = page.locator(".terminal-drawer-body");
  await expect(terminal).toBeVisible();
  await page.waitForTimeout(300);
  const before = await chatTop(page);
  await wheelBothEnds(page, terminal);
  expect(await chatTop(page)).toBeLessThanOrEqual(before);
  expect(await mainTop(page)).toBe(0);
});

test("the Browser panel and the sidebar keep the wheel to themselves", async ({ page }) => {
  await longThread(page);
  await settled(service, threadIdOf(page));
  for (const at of Array.from({ length: 30 }, (_, index) => index)) {
    await service.api("POST", "/api/threads", {
      project_id: projectId,
      engine: (await service.api<{ id: string }[]>("GET", "/api/engines"))[0]?.id,
      model: null,
      title: `Filler ${at}`,
      worktree: null,
      skill_profile: null,
    });
  }
  await expect(page.locator("li[data-thread-item]").filter({ hasText: "Filler 29" })).toBeVisible({ timeout: 10_000 });
  await parkChat(page);
  await expectChatUntouched(page, page.locator(".sidebar-scroll"));

  await openPanelTab(page, "Browser");
  await expect(page.locator(".browser-panel")).toBeVisible();
  await expectChatUntouched(page, page.locator(".browser-panel"));
});

test("wheeling a panel during a run leaves the chat stuck to the bottom", async ({ page }) => {
  test.setTimeout(90_000);
  await longThread(page, "[scene:stream]");
  await expect(page.getByText("Streamed line 60.")).toBeVisible({ timeout: 15_000 });
  await openPanelTab(page, "Diff");
  await page.locator(".d2 .l").nth(20).waitFor();
  await wheelBothEnds(page, page.locator(".d2 .l").nth(20));
  await expect(page.getByText("Tick 30.")).toBeAttached({ timeout: 30_000 });
  expect(await gap(page)).toBeLessThan(80);
  await settled(service, threadIdOf(page));
  await expect.poll(() => gap(page)).toBeLessThan(80);
  expect(await mainTop(page)).toBe(0);
});
