import { expect, test, type Page } from "@playwright/test";
import { DatabaseSync } from "node:sqlite";
import { join } from "node:path";
import { send, settled, startProject, threadIdOf, type Service } from "./service";

/** Historical side chats remain readable, with handoffs to their parent. */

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


async function historicalSide(page: Page) {
  const id = await started(page, "[scene:usage] main");
  await settled(service, id);
  const child = await service.api<Listed>("POST", `/api/threads/${id}/fork`, { title: "Side chat" });
  await service.api("POST", `/api/threads/${child.id}/runs`, { prompt: "What did it find?" });
  await settled(service, child.id);
  const db = new DatabaseSync(join(service.dataDir, "orbyn.sqlite3"));
  try {
    const marked = db.prepare("UPDATE threads SET relation = 'side' WHERE id = ? AND relation = 'fork'").run(child.id);
    expect(marked.changes).toBe(1);
  } finally {
    db.close();
  }
  await page.goto(`${service.page}#/threads/${child.id}`);
  await page.reload();
  await expect(sideChat(page)).toBeVisible();
  await expect(box(page)).toHaveCount(0);
  return { id, side: child.id };
}

test("a historical side chat remains readable and deletable without a direct composer", async ({ page }) => {
  const { id, side } = await historicalSide(page);
  await expect(page.locator(".msg-user").getByText("What did it find?")).toBeVisible();
  await expect(page.locator(`li[data-thread-item="${side}"]`)).toHaveCount(0);
  await sideChat(page).getByRole("button", { name: "Delete" }).click();
  await page.getByRole("dialog").getByRole("button", { name: "Delete" }).click();
  await expect(page).toHaveURL(new RegExp(`#/threads/${id}$`));
  await expect.poll(async () => (await sideOf(id)).length).toBe(0);
});

test("asking the Chief about history preserves the parent draft and attachment without sending", async ({ page }) => {
  const { id, side } = await historicalSide(page);
  await page.getByRole("button", { name: "Close Side chat", exact: true }).click();
  await expect(page).toHaveURL(new RegExp(`#/threads/${id}$`));
  await box(page).fill("Keep this unsent draft");
  await page.getByLabel("Attach files").first().setInputFiles({ name: "draft.txt", mimeType: "text/plain", buffer: Buffer.from("draft") });
  const attachments = page.getByRole("list", { name: "Attachments" });
  await expect(attachments).toContainText("draft.txt");
  const writes: string[] = [];
  page.on("request", (request) => {
    if (request.method() === "DELETE" || (request.method() === "POST" && /\/(runs|queue|steer)$/.test(new URL(request.url()).pathname))) writes.push(request.url());
  });
  await page.evaluate((side) => { location.hash = `#/threads/${side}`; }, side);
  await expect(box(page)).toHaveCount(0);
  await page.getByRole("button", { name: "Ask Chief of Staff", exact: true }).click();
  await expect(page).toHaveURL(new RegExp(`#/threads/${id}$`));
  await expect(box(page)).toHaveValue("Keep this unsent draft");
  await expect(attachments).toContainText("draft.txt");
  expect(writes).toEqual([]);
  expect((await sideOf(id)).map((child) => child.id)).toEqual([side]);
});

test("Bring back waits for an idle parent and confirms the handoff", async ({ page }) => {
  const { id } = await historicalSide(page);
  const run = await service.api<{ id: string }>("POST", `/api/threads/${id}/runs`, { prompt: "[hang]" });
  await page.reload();
  const button = sideChat(page).getByRole("button", { name: "Bring back" });
  await expect(button).toBeDisabled();
  await service.api("POST", `/api/runs/${run.id}/cancel`, {});
  await settled(service, id);
  await page.reload();
  await expect(button).toBeEnabled();
  await button.click();
  await expect(page.getByText("The thread gets this with your next message")).toBeVisible();
});
