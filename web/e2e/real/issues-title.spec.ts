import { expect, test, type Page } from "@playwright/test";
import { resolve } from "node:path";
import { readForgeState } from "./forge-state";
import { startProject, type Service } from "./service";
import { frameEvidence } from "./frame-evidence";

/**
 * The issue page's title editor (the pencil beside the heading) against a real `orbynd` with `ORBYN_ISSUES=1` and a stand-in
 * `gh`. Each test starts its own service, so the stored issue, the recorded `gh` calls and the 30 s list cache are its own.
 *
 * Covered: one save is one `POST /api/issues/item/update` carrying only the title, one PATCH at the stand-in carrying only the
 * title (the stand-in records each PATCH body in `issueEdits`), and the new title in the heading and the list; a blank, a
 * whitespace-only and a 257 character title refused on the page with nothing sent, and 256 characters accepted; Cancel and
 * Escape; a refused write that keeps the draft, sends nothing by itself and saves on a second Save once the refusal is cleared;
 * and an unchanged title that cannot be saved.
 */

test.setTimeout(60_000);

const WINDOW = { width: 1500, height: 1000 };
const OLD = "Retry the queue";
const ISSUE = (service: Service) => `${service.page}#/issues/github/o%2Fr/7`;
const UPDATE = "/api/issues/item/update";

interface Stored {
  number: number;
  title: string;
  body: string;
  labels: { name: string }[];
  assignees: { login: string }[];
}

let service: Service;

const statePath = () => resolve(service.binDir, "..", "gh-state.json");
const stored = (number: number): Stored | undefined => (readForgeState(statePath()).issues as Stored[]).find((issue) => issue.number === number);
const edits = () => (readForgeState(statePath()).issueEdits ?? []) as { number: number; patch: Record<string, unknown> }[];
const patches = () => service.ghCalls().filter((call) => call.join(" ") === "api -X PATCH repos/o/r/issues/7 --input -").length;

/** Counts the update requests the page itself sends, from now on. */
function countUpdates(page: Page): () => number {
  let sent = 0;
  page.on("request", (request) => {
    if (request.method() === "POST" && new URL(request.url()).pathname === UPDATE) sent += 1;
  });
  return () => sent;
}
const answered = (page: Page) => page.waitForResponse((response) => response.request().method() === "POST" && new URL(response.url()).pathname === UPDATE);

/** Opens issue 7 and its title editor. */
async function openEditor(page: Page) {
  await page.goto(ISSUE(service));
  await expect(page.getByRole("heading", { name: OLD, exact: true })).toBeVisible({ timeout: 30_000 });
  const pencil = page.getByRole("button", { name: "Edit title" });
  await expect(pencil).toBeEnabled();
  await pencil.click();
  const box = page.getByRole("textbox", { name: "Title", exact: true });
  await expect(box).toHaveValue(OLD);
  return box;
}

test.beforeEach(async ({ page }) => {
  await page.setViewportSize(WINDOW);
  ({ service } = await startProject({ forge: true, issues: true }));
  await service.api("POST", "/api/issues/trackers/github/connect", { scope: "o/r" });
});
test.afterEach(() => service.stop());

test("the title pencil saves one update carrying only the title", async ({ page }) => {
  const box = await openEditor(page);
  // While the form is open it takes the heading's place.
  await expect(page.getByRole("heading", { name: OLD, exact: true })).toHaveCount(0);
  const title = "Retry the queue after a restart";
  await box.fill(title);
  await frameEvidence(page, "issue-write-title");
  const before = patches();
  const updates = countUpdates(page);
  const written = answered(page);
  await page.getByRole("button", { name: "Save", exact: true }).click();
  const answer = await written;
  expect(answer.status()).toBe(200);
  // The page's own request: the title and nothing else.
  expect(answer.request().postDataJSON()).toEqual({ tracker: "github", scope: "o/r", key: "7", title });
  await expect(page.getByRole("textbox", { name: "Title", exact: true })).toHaveCount(0);
  await expect(page.getByRole("heading", { name: title, exact: true })).toBeVisible();
  expect(updates()).toBe(1);
  // One edit reached the stand-in gh, and it carried the title only; the rest of the issue is as it was.
  expect(patches()).toBe(before + 1);
  expect(edits()).toEqual([{ number: 7, patch: { title } }]);
  const after = stored(7);
  expect(after?.title).toBe(title);
  expect(after?.body).toBe("The queue stalls when the worker restarts.");
  expect(after?.labels).toEqual([{ name: "bug" }]);
  expect(after?.assignees).toEqual([{ login: "me" }]);
  // The list shows the new title (this service has not read the list before, so it is not a cached answer).
  await page.goto(`${service.page}#/issues`);
  await expect(page.locator(".iss-rows > li").filter({ hasText: title })).toHaveCount(1, { timeout: 30_000 });
  expect(patches()).toBe(before + 1);
});

test("a blank or whitespace-only title is refused on the page and nothing is sent", async ({ page }) => {
  const box = await openEditor(page);
  const updates = countUpdates(page);
  const save = page.getByRole("button", { name: "Save", exact: true });
  for (const draft of ["", "   ", " \t "]) {
    await box.fill(draft);
    await expect(page.getByRole("alert")).toHaveText("The title cannot be empty.");
    await expect(box).toHaveAttribute("aria-invalid", "true");
    await expect(save).toBeDisabled();
    // Enter submits the form, and the disabled Save refuses it as well.
    await box.press("Enter");
  }
  await page.waitForTimeout(300);
  expect(updates()).toBe(0);
  expect(patches()).toBe(0);
  expect(stored(7)?.title).toBe(OLD);
  // The editor is still open with the draft.
  await expect(box).toBeVisible();
});

test("a 257 character title is refused on the page, and exactly 256 characters is saved", async ({ page }) => {
  const box = await openEditor(page);
  const updates = countUpdates(page);
  const save = page.getByRole("button", { name: "Save", exact: true });
  await box.fill("x".repeat(257));
  await expect(page.getByRole("alert")).toHaveText("The title is over 256 characters.");
  await expect(save).toBeDisabled();
  await box.press("Enter");
  await page.waitForTimeout(300);
  expect(updates()).toBe(0);
  expect(patches()).toBe(0);
  expect(stored(7)?.title).toBe(OLD);

  const limit = "y".repeat(256);
  await box.fill(limit);
  await expect(page.getByRole("alert")).toHaveCount(0);
  await expect(save).toBeEnabled();
  const written = answered(page);
  await save.click();
  const answer = await written;
  expect(answer.status()).toBe(200);
  expect(answer.request().postDataJSON()).toEqual({ tracker: "github", scope: "o/r", key: "7", title: limit });
  expect(updates()).toBe(1);
  await expect(page.getByRole("region", { name: "Issue details" }).getByRole("heading", { level: 1 })).toHaveText(limit);
  expect(stored(7)?.title).toBe(limit);
  expect(patches()).toBe(1);
});

test("Cancel and Escape restore the heading and send nothing", async ({ page }) => {
  const box = await openEditor(page);
  const updates = countUpdates(page);
  await box.fill("A title nobody saves");
  await page.getByRole("button", { name: "Cancel", exact: true }).click();
  await expect(page.getByRole("textbox", { name: "Title", exact: true })).toHaveCount(0);
  await expect(page.getByRole("heading", { name: OLD, exact: true })).toBeVisible();

  // Reopening starts from the issue's title, not the abandoned draft; Escape leaves the same way.
  await page.getByRole("button", { name: "Edit title" }).click();
  await expect(box).toHaveValue(OLD);
  await box.fill("Another title nobody saves");
  await box.press("Escape");
  await expect(page.getByRole("textbox", { name: "Title", exact: true })).toHaveCount(0);
  await expect(page.getByRole("heading", { name: OLD, exact: true })).toBeVisible();
  await page.waitForTimeout(300);
  expect(updates()).toBe(0);
  expect(patches()).toBe(0);
  expect(stored(7)?.title).toBe(OLD);
});

test("a refused write keeps the draft, sends nothing by itself, and a second Save once the refusal is gone succeeds", async ({ page }) => {
  const box = await openEditor(page);
  const draft = "Retry the queue, kept through a refusal";
  await box.fill(draft);
  service.ghEdit(0, { issueEditError: "gh: HTTP 502: Bad Gateway (stand-in)" });
  const updates = countUpdates(page);
  const refused = answered(page);
  await page.getByRole("button", { name: "Save", exact: true }).click();
  const first = await refused;
  expect(first.ok()).toBe(false);
  expect(first.request().postDataJSON()).toEqual({ tracker: "github", scope: "o/r", key: "7", title: draft });
  // The page says nothing changed, the editor stays open and the draft is exactly as typed.
  await expect(page.getByRole("alert")).toContainText("Nothing changed.");
  await expect(box).toBeVisible();
  await expect(box).toHaveValue(draft);
  await expect(box).toBeEnabled();
  // Nothing retries by itself.
  await page.waitForTimeout(1000);
  expect(updates()).toBe(1);
  expect(stored(7)?.title).toBe(OLD);
  expect(edits()).toEqual([]);

  // The refusal is cleared; a second Save sends one more request and it lands.
  service.ghEdit(0, { issueEditError: "" });
  const written = answered(page);
  await page.getByRole("button", { name: "Save", exact: true }).click();
  const second = await written;
  expect(second.status()).toBe(200);
  expect(second.request().postDataJSON()).toEqual({ tracker: "github", scope: "o/r", key: "7", title: draft });
  await expect(page.getByRole("textbox", { name: "Title", exact: true })).toHaveCount(0);
  await expect(page.getByRole("heading", { name: draft, exact: true })).toBeVisible();
  expect(updates()).toBe(2);
  expect(edits()).toEqual([{ number: 7, patch: { title: draft } }]);
  expect(stored(7)?.title).toBe(draft);
});

test("an unchanged title cannot be saved and sends nothing", async ({ page }) => {
  const box = await openEditor(page);
  const updates = countUpdates(page);
  const save = page.getByRole("button", { name: "Save", exact: true });
  await expect(save).toBeDisabled();
  await box.press("Enter");
  // Typing the same title back is unchanged too.
  await box.fill(`${OLD}!`);
  await expect(save).toBeEnabled();
  await box.fill(OLD);
  await expect(save).toBeDisabled();
  await box.press("Enter");
  await page.waitForTimeout(300);
  expect(updates()).toBe(0);
  expect(patches()).toBe(0);
  await expect(box).toBeVisible();
  expect(stored(7)?.title).toBe(OLD);
});
