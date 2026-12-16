import { expect, test, type Page } from "@playwright/test";
import { DatabaseSync } from "node:sqlite";
import { join } from "node:path";
import { openPanelTab, send, settled, startProject, threadIdOf, type Service } from "./service";

/**
 * A48: the Linked threads panel tab on a real orbynd, the states a real service reaches: the family listed, a member that is
 * gone leaving the tab on "No linked threads", and a stopped service drawing "Waiting for the Orbyn service". The tab's failed
 * state is not reachable here: the family read fails only for a thread that is gone, and `threads.parent_thread_id` cascades on
 * delete, so removing a member removes its family and the page with it; it stays covered by `Family.test.tsx`.
 */

interface Listed {
  id: string;
  title: string;
  lifecycle: { relation: string | null; parent_thread_id: string | null };
}

let service: Service;
let projectId = "";

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ scenes: true }));
});
test.afterAll(() => service.stop());
test.beforeEach(({ page }) => page.setViewportSize({ width: 1500, height: 900 }));

const fresh = async (page: Page, prompt: string) => {
  await page.goto(`${service.page}#/new/${projectId}`);
  await send(page, prompt);
  await expect(page).toHaveURL(/#\/threads\//);
  return threadIdOf(page);
};

test("the Linked threads tab lists the family and drops a member that is deleted", async ({ page }) => {
  const id = await fresh(page, "[scene:usage] root");
  await settled(service, id);
  // New side chats are blocked. Seed the historical relation in this disposable service, as in side-chats.spec.ts.
  await expect(service.api("POST", `/api/threads/${id}/fork`, { title: "The member", side: true }))
    .rejects.toThrow("Side chats are read-only");
  const fork = await service.api<Listed>("POST", `/api/threads/${id}/fork`, { title: "The member" });
  const db = new DatabaseSync(join(service.dataDir, "orbyn.sqlite3"));
  try {
    expect(db.prepare("UPDATE threads SET relation = 'side' WHERE id = ? AND relation = 'fork'").run(fork.id).changes).toBe(1);
  } finally {
    db.close();
  }
  const side = await service.api<Listed>("GET", `/api/threads/${fork.id}`);
  expect(side.lifecycle).toMatchObject({ relation: "side", parent_thread_id: id });
  await page.reload();
  const tab = await openPanelTab(page, "Linked threads");
  const rows = tab.getByRole("link");
  await expect(rows).toHaveCount(2);
  await expect(rows.first()).toContainText("Root");
  await expect(rows.nth(1)).toContainText("The member");

  // The member goes: the service's family read no longer holds it, and the tab says there is nobody linked.
  await service.api("DELETE", `/api/threads/${side.id}`);
  await page.reload();
  const again = await openPanelTab(page, "Linked threads");
  await expect(again.getByText("No linked threads")).toBeVisible();
  await expect(again.getByRole("link")).toHaveCount(0);
});

test("a stopped service draws the Waiting copy in the Linked threads tab", async ({ page }) => {
  const id = await fresh(page, "[scene:usage] root");
  await settled(service, id);
  const tab = await openPanelTab(page, "Linked threads");
  await expect(tab.getByText("No linked threads")).toBeVisible();
  await service.stop();
  await expect(tab.getByText("Waiting for the Orbyn service")).toBeVisible({ timeout: 30_000 });
  await expect(tab.getByText("No linked threads")).toHaveCount(0);
});
