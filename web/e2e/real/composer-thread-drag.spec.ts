import { expect, test, type Locator, type Page } from "@playwright/test";
import { startProject, type Service } from "./service";

/**
 * B43: dragging thread rows from the sidebar onto the composer, against the real service (real thread ids and titles, the real
 * sidebar). The drags are real mouse events in a real layout, as in web/e2e/sidebar-drag.spec.ts, which runs them on the mock.
 */

let service: Service;
let projectId = "";
const ids: Record<string, string> = {};

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ fakeEngines: true }));
  for (const title of ["Alpha thread", "Bravo thread", "Charlie thread"]) {
    ids[title] = (await service.api<{ id: string }>("POST", "/api/threads", { project_id: projectId, engine: "codex", title })).id;
  }
});
test.afterAll(() => service.stop());
test.beforeEach(({ page }) => page.setViewportSize({ width: 1400, height: 900 }));

const tree = (page: Page) => page.locator(".sidebar-scroll");
const row = (page: Page, title: string) => tree(page).locator("li[data-thread-item]", { hasText: title }).locator("a.thread-row");
const composer = (page: Page) => page.getByRole("textbox", { name: /^Message/ });

async function pickUp(page: Page, target: Locator) {
  const box = await target.boundingBox();
  if (!box) throw new Error("no box");
  const at = { x: box.x + 40, y: box.y + box.height / 2 };
  await page.mouse.move(at.x, at.y);
  await page.mouse.down();
  await page.evaluate(() => {
    const probe = window as unknown as { __dragLive: boolean };
    probe.__dragLive = false;
    window.addEventListener("pointermove", (event) => void (probe.__dragLive = event.defaultPrevented));
  });
  await page.mouse.move(at.x, at.y + 10, { steps: 3 });
  await expect.poll(() => page.evaluate(() => (window as unknown as { __dragLive: boolean }).__dragLive)).toBe(true);
}

async function dropOnComposer(page: Page, title: string) {
  await pickUp(page, row(page, title));
  const box = await page.locator(".composer").boundingBox();
  if (!box) throw new Error("no composer box");
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2, { steps: 12 });
  await page.mouse.up();
}

test("a dropped row becomes a thread link with the real id, and a multi-selection one link per thread", async ({ page }) => {
  test.setTimeout(90_000);
  await page.goto(`${service.page}#/threads/${ids["Charlie thread"]}`);
  await expect(row(page, "Alpha thread")).toBeVisible({ timeout: 30_000 });
  await expect(composer(page)).toHaveValue("");

  await dropOnComposer(page, "Alpha thread");
  await expect(composer(page)).toHaveValue(`[Alpha thread](orbyn://thread/${ids["Alpha thread"]}) `);
  await expect(page).toHaveURL(new RegExp(`#/threads/${ids["Charlie thread"]}$`));

  await composer(page).fill("compare with  ");
  await dropOnComposer(page, "Bravo thread");
  await expect(composer(page)).toHaveValue(`compare with [Bravo thread](orbyn://thread/${ids["Bravo thread"]}) `);

  await composer(page).fill("");
  await row(page, "Alpha thread").click({ modifiers: ["ControlOrMeta"] });
  await row(page, "Bravo thread").click({ modifiers: ["ControlOrMeta"] });
  await expect(tree(page).locator("li[data-selected]")).toHaveCount(2);
  await dropOnComposer(page, "Bravo thread");
  const value = await composer(page).inputValue();
  expect(value).toContain(`[Alpha thread](orbyn://thread/${ids["Alpha thread"]})`);
  expect(value).toContain(`[Bravo thread](orbyn://thread/${ids["Bravo thread"]})`);
});
