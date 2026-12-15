import { expect, test, type Page } from "@playwright/test";
import { openPanelTab, send, settled, startProject, threadIdOf, type Service } from "./service";

/** Side chats through the real service: asked beside a thread, then brought back. */

interface Listed {
  id: string;
  title: string;
  active_run: unknown;
  lifecycle: { relation: string | null; parent_thread_id: string | null };
}

let service: Service;
let projectId = "";

const box = (page: Page) => page.getByRole("textbox", { name: /^Message/ }).first();
const sideChat = (page: Page) => page.getByRole("group", { name: "Side chat actions" });
const sideOf = async (id: string) =>
  (await service.api<Listed[]>("GET", `/api/threads?project_id=${projectId}`)).filter((thread) => thread.lifecycle.parent_thread_id === id && thread.lifecycle.relation === "side");

const started = async (page: Page, prompt: string) => {
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, prompt);
  await expect(page).toHaveURL(/#\/threads\//);
  return threadIdOf(page);
};

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ scenes: true }));
});
test.afterAll(() => service.stop());
test.beforeEach(({ page }) => page.setViewportSize({ width: 1500, height: 900 }));

test("/side opens a linked thread outside the row list, and it can be found again", async ({ page }) => {
  const id = await started(page, "[scene:usage] main");
  await settled(service, id);
  await box(page).fill("/side what did it find?");
  await box(page).press("Enter");
  await expect(sideChat(page)).toBeVisible();
  await expect(page.locator(".msg-user").getByText("what did it find?")).toBeVisible();
  const [side] = await sideOf(id);
  expect(side).toBeTruthy();
  await expect(page).toHaveURL(new RegExp(`#/threads/${side?.id}$`));
  await settled(service, side?.id ?? "");
  await expect(page.locator(`li[data-thread-item="${side?.id}"]`)).toHaveCount(0);
  await page.reload();
  await expect(sideChat(page)).toBeVisible();
  await page.getByRole("button", { name: "Close Side chat", exact: true }).click();
  await expect(page).toHaveURL(new RegExp(`#/threads/${id}$`));
  expect(await sideOf(id)).toHaveLength(1);
  const linked = await openPanelTab(page, "Linked threads");
  await linked.getByRole("link", { name: /^Side chat/ }).click();
  await expect(page).toHaveURL(new RegExp(`#/threads/${side?.id}$`));
  await expect(page.locator(".msg-user").getByText("what did it find?")).toBeVisible();
  await sideChat(page).getByRole("button", { name: "Delete" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Delete" }).click();
  await expect(page).toHaveURL(new RegExp(`#/threads/${id}$`));
  await expect.poll(async () => (await sideOf(id)).length).toBe(0);
});

test("closing a fresh side chat while the parent works preserves its unsent draft and attachment in Linked threads", async ({ page }) => {
  const id = await started(page, "[hang]");
  await expect(page.getByRole("button", { name: "Stop" })).toBeVisible({ timeout: 15_000 });
  const linked = await openPanelTab(page, "Linked threads");
  await linked.getByRole("button", { name: "Start a linked thread" }).click();
  await expect(sideChat(page)).toBeVisible();
  await expect.poll(async () => (await sideOf(id)).length).toBe(1);
  await expect(sideChat(page).getByRole("button", { name: "Bring back" })).toBeDisabled();
  const sideId = threadIdOf(page);
  const deletes: string[] = [];
  page.on("request", (request) => {
    if (request.method() === "DELETE" && new URL(request.url()).pathname === `/api/threads/${sideId}`) deletes.push(request.url());
  });
  await box(page).fill("Keep this unsent draft");
  await page.getByLabel("Attach files").first().setInputFiles({ name: "draft.txt", mimeType: "text/plain", buffer: Buffer.from("draft") });
  const attachments = page.getByRole("list", { name: "Attachments" });
  await expect(attachments).toContainText("draft.txt");
  await page.getByRole("button", { name: "Close Side chat", exact: true }).click();
  await expect(page).toHaveURL(new RegExp(`#/threads/${id}$`));
  expect((await sideOf(id)).map((side) => side.id)).toEqual([sideId]);
  const reopened = await openPanelTab(page, "Linked threads");
  await reopened.getByRole("link", { name: /^Side chat/ }).click();
  await expect(page).toHaveURL(new RegExp(`#/threads/${sideId}$`));
  await expect(box(page)).toHaveValue("Keep this unsent draft");
  await expect(attachments).toContainText("draft.txt");
  expect(deletes).toEqual([]);
  await page.getByRole("button", { name: "Close Side chat", exact: true }).click();
  await expect(page).toHaveURL(new RegExp(`#/threads/${id}$`));
  await page.getByRole("button", { name: "Stop" }).click();
  await settled(service, id);
});

test("Bring back waits for an idle thread and reports what it did", async ({ page }) => {
  const id = await started(page, "[scene:usage] base");
  await settled(service, id);
  await box(page).fill("/btw a note");
  await box(page).press("Enter");
  const button = sideChat(page).getByRole("button", { name: "Bring back" });
  await expect(button).toBeEnabled({ timeout: 15_000 });
  await button.click();
  await expect(page.getByText("The thread gets this with your next message")).toBeVisible();
});
