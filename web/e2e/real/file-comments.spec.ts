import { expect, test, type Page } from "@playwright/test";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { send, settled, startProject, type Service } from "./service";
import { tabMenuAction } from "../support/workspacePanel";

let service: Service;
let projectId: string;
test.beforeAll(async () => { ({ service, projectId } = await startProject({ fakeEngines: true })); });
test.afterAll(async () => { await service?.stop(); });

/** A plain text file of the checkout, opened from the palette into the editor whose gutter carries line comments. */
async function openEditor(page: Page, name: string, text: string) {
  writeFileSync(join(service.repo, name), text);
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId, engine: "codex", model: null, title: "Editor review", worktree: null, skill_profile: null,
  });
  await page.goto(`${service.page}#/threads/${thread.id}`);
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible();
  await page.keyboard.press("ControlOrMeta+p");
  const palette = page.getByRole("dialog", { name: "Command palette" });
  await palette.getByRole("combobox", { name: "Search" }).fill(name);
  await palette.getByRole("button", { name: new RegExp(name.replace(".", "\\.")) }).first().click();
  const viewer = page.locator(".files-viewer");
  const code = viewer.getByRole("textbox", { name: `Edit ${name}` });
  await expect(code).toHaveValue(text);
  return { viewer, code };
}

test("file ranges become editable review chips and reach the persisted prompt", async ({ page }) => {
  const original = "first line\n<script>captured text</script>\nlast line\n";
  const file = join(service.repo, "review-source.md");
  writeFileSync(file, original);
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId, engine: "codex", model: null, title: "File review", worktree: null, skill_profile: null,
  });
  await page.goto(`${service.page}#/threads/${thread.id}`);
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible();
  await page.keyboard.press("ControlOrMeta+p");
  const palette = page.getByRole("dialog", { name: "Command palette" });
  await palette.getByRole("combobox", { name: "Search" }).fill("review-source.md");
  await palette.getByRole("button", { name: /review-source\.md/ }).first().click();
  const viewer = page.locator(".files-viewer");
  // A Markdown file opens as its preview; its source is where lines are commented on. Plain text files open in the editor (Engineer Designs v106), whose line threads are not built yet.
  await viewer.getByRole("radio", { name: "Source" }).click();
  await viewer.getByRole("button", { name: "Comment on line 3", exact: true }).click();
  await viewer.getByRole("button", { name: "Comment on line 1", exact: true }).click({ modifiers: ["Shift"] });
  await viewer.getByRole("textbox", { name: "File comment" }).fill("Please check this range");
  await viewer.getByRole("button", { name: "Add comment", exact: true }).click();
  const chip = page.getByRole("button", { name: "Review comment review-source.md:1–3", exact: true });
  await chip.click();
  const details = page.getByRole("dialog", { name: "Review comment review-source.md:1–3", exact: true });
  await expect(details.locator("pre")).toHaveText(original.trimEnd());
  await details.getByRole("textbox", { name: "Review comment", exact: true }).fill("Edited review comment");
  await details.getByRole("button", { name: "Save comment" }).click();
  await expect(viewer.getByRole("list", { name: "File comments" })).toContainText("Edited review comment");
  await chip.click();
  await details.getByRole("button", { name: "Remove comment" }).click();
  await expect(chip).toHaveCount(0);
  await viewer.getByRole("button", { name: "Comment on line 2", exact: true }).click();
  await viewer.getByRole("textbox", { name: "File comment" }).fill("Captured source stays readable");
  await viewer.getByRole("button", { name: "Add comment", exact: true }).click();
  await page.getByRole("button", { name: "Review comment review-source.md:2", exact: true }).click();
  const finalDetails = page.getByRole("dialog", { name: "Review comment review-source.md:2", exact: true });
  await finalDetails.getByRole("textbox", { name: "Review comment", exact: true }).fill("Review saved after resize");
  await page.setViewportSize({ width: 760, height: 900 });
  await expect(finalDetails.getByRole("button", { name: "Save comment" })).toBeVisible();
  await expect(finalDetails.getByRole("textbox", { name: "Review comment", exact: true })).toHaveValue("Review saved after resize");
  await page.screenshot({ path: test.info().outputPath("review-comment-narrow.png") });
  await finalDetails.getByRole("button", { name: "Save comment" }).click();
  await expect(finalDetails).toBeHidden();
  await expect(page.getByRole("button", { name: "Review comment review-source.md:2", exact: true })).toBeFocused();
  for (const close of ["Cancel", "Escape"]) {
    await page.setViewportSize({ width: 1440, height: 1000 });
    await page.getByRole("button", { name: "Review comment review-source.md:2", exact: true }).click();
    await expect(finalDetails.getByRole("textbox", { name: "Review comment", exact: true })).toHaveValue("Review saved after resize");
    await page.setViewportSize({ width: 760, height: 900 });
    await expect(finalDetails).toBeVisible();
    if (close === "Escape") await page.keyboard.press("Escape");
    else await finalDetails.getByRole("button", { name: "Cancel", exact: true }).click();
    await expect(finalDetails).toBeHidden();
    await expect(page.getByRole("button", { name: "Review comment review-source.md:2", exact: true })).toBeFocused();
  }
  await page.setViewportSize({ width: 1440, height: 1000 });
  // Editing the file after attachment must not replace the captured prompt context.
  writeFileSync(file, "later disk version\n");
  await send(page, "explain this comment");
  await settled(service, thread.id);
  const messages = JSON.stringify(await service.api("GET", `/api/threads/${thread.id}/messages?limit=10`));
  expect(messages).toContain("Review on `review-source.md:2`");
  expect(messages).toContain("Review saved after resize");
  expect(messages).toContain("<script>captured text</script>");
  expect(messages).not.toContain("later disk version");
  expect(readFileSync(file, "utf8")).toBe("later disk version\n");
  await expect(page.getByRole("list", { name: "Context chips" })).toHaveCount(0);
});

test("a plain text file takes line comments from the editor's gutter, as the same chips", async ({ page }) => {
  const original = "first line\n<script>captured text</script>\nlast line\n";
  writeFileSync(join(service.repo, "editor-source.txt"), original);
  const thread = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId, engine: "codex", model: null, title: "Editor review", worktree: null, skill_profile: null,
  });
  await page.goto(`${service.page}#/threads/${thread.id}`);
  await expect(page.getByRole("textbox", { name: /^Message/ })).toBeVisible();
  await page.keyboard.press("ControlOrMeta+p");
  const palette = page.getByRole("dialog", { name: "Command palette" });
  await palette.getByRole("combobox", { name: "Search" }).fill("editor-source.txt");
  await palette.getByRole("button", { name: /editor-source\.txt/ }).first().click();
  const viewer = page.locator(".files-viewer");
  await expect(viewer.getByRole("textbox", { name: "Edit editor-source.txt" })).toHaveValue(original);
  const gutter = viewer.locator(".ed-gutw");
  const overLine = (line: number) => gutter.hover({ position: { x: 20, y: 4 + (line - 1) * 19 + 8 } });
  await overLine(3);
  await viewer.getByRole("button", { name: "Comment on line 3", exact: true }).click();
  await overLine(1);
  await viewer.getByRole("button", { name: "Comment on line 1", exact: true }).click({ modifiers: ["Shift"] });
  await viewer.getByRole("textbox", { name: "File comment" }).fill("Please check this range");
  await viewer.getByRole("button", { name: "Add comment", exact: true }).click();
  const chip = page.getByRole("button", { name: "Review comment editor-source.txt:1–3", exact: true });
  await chip.click();
  const details = page.getByRole("dialog", { name: "Review comment editor-source.txt:1–3", exact: true });
  await expect(details.locator("pre")).toHaveText(original.trimEnd());
  await details.getByRole("button", { name: "Remove comment" }).click();
  await expect(chip).toHaveCount(0);
});

test("a commented line's dot opens one peek card over the code, flipping when there is no room", async ({ page }) => {
  test.setTimeout(60_000);
  await page.setViewportSize({ width: 1500, height: 950 });
  const text = Array.from({ length: 80 }, (_, index) => `line ${index + 1}`).join("\n");
  const { viewer, code } = await openEditor(page, "peek-source.txt", text);
  const gutter = viewer.locator(".ed-gutw");
  const overLine = (line: number) => gutter.hover({ position: { x: 20, y: 4 + (line - 1) * 19 + 8 } });
  const addComment = async (line: number, comment: string) => {
    await overLine(line);
    await viewer.getByRole("button", { name: `Comment on line ${line}`, exact: true }).click();
    await viewer.getByRole("textbox", { name: "File comment" }).fill(comment);
    await viewer.getByRole("button", { name: "Add comment", exact: true }).click();
  };
  await addComment(2, "Why line two?");
  await addComment(3, "And line three?");
  const dot2 = viewer.locator('.ed-dot[data-line="2"]');
  const dot3 = viewer.locator('.ed-dot[data-line="3"]');
  await expect(dot2).toBeVisible();
  await expect(dot3).toBeVisible();

  // The default 380 px panel is too narrow for a 420 px card: the card keeps the body's 16 px margins.
  const card = page.getByRole("dialog", { name: "Comment on line 2", exact: true });
  const dotAtOpen = await dot2.boundingBox();
  const codeAtOpen = await code.boundingBox();
  await dot2.click();
  await expect(card).toBeVisible();
  await expect(card).toBeFocused();
  await expect(card.getByText("You", { exact: true })).toBeVisible();
  await expect(card.getByText("Why line two?", { exact: true })).toBeVisible();
  // The same comment stays in the list under the editor while the card is open.
  await expect(viewer.getByRole("list", { name: "File comments" })).toContainText("Why line two?");
  await expect(card).toHaveCSS("position", "absolute");
  await expect.poll(async () => {
    const shown = await card.boundingBox();
    const host = await viewer.locator(".ed-body").boundingBox();
    return !!shown && !!host && Math.abs(shown.x - host.x - 16) < 1;
  }).toBe(true);
  const narrow = await card.boundingBox();
  const bodyAtOpen = await viewer.locator(".ed-body").boundingBox();
  expect(Math.abs(narrow!.width - (bodyAtOpen!.width - 32))).toBeLessThanOrEqual(1);
  // Opening the card changes no line's position: it sits over the code.
  expect((await dot2.boundingBox())!.y).toBeCloseTo(dotAtOpen!.y, 0);
  expect((await code.boundingBox())!.height).toBeCloseTo(codeAtOpen!.height, 0);

  await page.keyboard.press("Escape");
  await expect(card).toBeHidden();
  await expect(dot2).toBeFocused();

  await dot2.click();
  await expect(card).toBeVisible();
  await viewer.locator(".ed-status").click();
  await expect(card).toBeHidden();

  // One card at a time: another line's dot replaces the open card.
  await dot2.click();
  await expect(card).toBeVisible();
  await dot3.click();
  const card3 = page.getByRole("dialog", { name: "Comment on line 3", exact: true });
  await expect(card3).toBeVisible();
  await expect(page.getByRole("dialog", { name: /^Comment on line/ })).toHaveCount(1);
  await expect(dot2).toHaveAttribute("aria-expanded", "false");
  await expect(dot3).toHaveAttribute("aria-expanded", "true");

  // Remove comment acts at once: the card, the dot and the composer chip go together.
  await expect(card3.getByRole("button", { name: "Remove comment" })).toHaveCount(1);
  await card3.getByRole("button", { name: "Remove comment" }).click();
  await expect(card3).toHaveCount(0);
  await expect(dot3).toHaveCount(0);
  await expect(page.getByRole("button", { name: "Review comment peek-source.txt:3", exact: true })).toHaveCount(0);
  await expect(viewer.getByRole("list", { name: "File comments" })).toContainText("Why line two?");
  await expect(viewer.getByRole("list", { name: "File comments" })).not.toContainText("And line three?");

  // The last line has no room below it: the card flips above the line.
  const last = text.split("\n").length;
  await code.click();
  await page.keyboard.press("ControlOrMeta+End");
  await expect(viewer.getByRole("button", { name: `Comment on line ${last}`, exact: true })).toBeVisible();
  await viewer.getByRole("button", { name: `Comment on line ${last}`, exact: true }).click();
  await viewer.getByRole("textbox", { name: "File comment" }).fill("The last line");
  await viewer.getByRole("button", { name: "Add comment", exact: true }).click();
  const dotLast = viewer.locator(`.ed-dot[data-line="${last}"]`);
  await expect(dotLast).toBeVisible();
  await code.click();
  await page.keyboard.press("ControlOrMeta+End");
  await expect.poll(async () => {
    const dot = await dotLast.boundingBox();
    const host = await viewer.locator(".ed-body").boundingBox();
    return !!dot && !!host && dot.y > host.y + host.height - 40;
  }).toBe(true);
  const dotLastAtOpen = await dotLast.boundingBox();
  await dotLast.click();
  const lastCard = page.getByRole("dialog", { name: `Comment on line ${last}`, exact: true });
  await expect(lastCard).toBeVisible();
  await expect.poll(async () => {
    const shown = await lastCard.boundingBox();
    const dot = await dotLast.boundingBox();
    return !!shown && !!dot && shown.y + shown.height <= dot.y + 1;
  }).toBe(true);
  expect((await lastCard.boundingBox())!.y).toBeLessThan(dotLastAtOpen!.y);
  await expect(lastCard.getByText("The last line", { exact: true })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(lastCard).toHaveCount(0);

  // Maximised, the panel is wider than 488 px: the card starts at the code's edge and stops at 420 px.
  await tabMenuAction(page, "Maximise panel");
  await expect(page.getByRole("complementary", { name: "Thread context" })).toHaveAttribute("data-maximized", "true");
  await code.click();
  await page.keyboard.press("ControlOrMeta+End");
  await expect.poll(async () => {
    const dot = await dotLast.boundingBox();
    const host = await viewer.locator(".ed-body").boundingBox();
    return !!dot && !!host && dot.y > host.y + host.height - 40;
  }).toBe(true);
  await dotLast.click();
  await expect(lastCard).toBeVisible();
  await expect.poll(async () => {
    const shown = await lastCard.boundingBox();
    const host = await viewer.locator(".ed-body").boundingBox();
    return !!shown && !!host && Math.abs(shown.x - host.x - 44) < 1;
  }).toBe(true);
  const wide = await lastCard.boundingBox();
  const wideBody = await viewer.locator(".ed-body").boundingBox();
  expect(wideBody!.width).toBeGreaterThan(488);
  expect(Math.abs(wide!.width - 420)).toBeLessThanOrEqual(1);
  await page.keyboard.press("Escape");
  await expect(lastCard).toHaveCount(0);
});

test("an out-of-date comment's peek card shows Out of date and Was its old line", async ({ page }) => {
  test.setTimeout(60_000);
  await page.setViewportSize({ width: 1500, height: 950 });
  const original = "first line\nexport const LIMIT = 25\nlast line";
  const edited = "first line\nexport const LIMIT = 30\nlast line";
  const { viewer, code } = await openEditor(page, "stale-source.txt", original);
  const gutter = viewer.locator(".ed-gutw");
  await gutter.hover({ position: { x: 20, y: 4 + 19 + 8 } });
  await viewer.getByRole("button", { name: "Comment on line 2", exact: true }).click();
  await viewer.getByRole("textbox", { name: "File comment" }).fill("Why 25?");
  await viewer.getByRole("button", { name: "Add comment", exact: true }).click();
  const dot = viewer.locator('.ed-dot[data-line="2"]');
  await expect(dot).toBeVisible();
  // The editor's Save is the real service writing the disk; its remap keeps the comment with its text or marks it stale.
  // An outside write alone is not watched, and a reload leaves the comment on its old revision, so this is the reachable disk edit.
  await code.fill(edited);
  await expect(page.locator(".ed-end")).toHaveText("Unsaved");
  await page.getByRole("button", { name: "Save", exact: true }).click();
  await expect(page.locator(".ed-end")).toHaveText("Saved");
  expect(readFileSync(join(service.repo, "stale-source.txt"), "utf8")).toBe(edited);
  await expect(dot).toBeVisible();
  await dot.click();
  const card = page.getByRole("dialog", { name: "Comment on line 2", exact: true });
  await expect(card).toBeVisible();
  await expect(card.getByText("You", { exact: true })).toBeVisible();
  await expect(card.getByText("Why 25?", { exact: true })).toBeVisible();
  await expect(card.getByText("Out of date: the file was edited", { exact: true })).toBeVisible();
  await expect(card.getByText("Was: export const LIMIT = 25", { exact: true })).toBeVisible();
  await expect(card.getByRole("button")).toHaveCount(1);
  await card.getByRole("button", { name: "Remove comment" }).click();
  await expect(card).toHaveCount(0);
  await expect(dot).toHaveCount(0);
  await expect(viewer.getByRole("list", { name: "File comments" })).toHaveCount(0);
});
