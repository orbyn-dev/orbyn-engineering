import { expect, test, type Page, type Response } from "@playwright/test";
import type { ApiError } from "../../src/generated/ApiError";
import type { LessonDetail } from "../../src/generated/LessonDetail";
import { startProject, type Service } from "./service";

/**
 * Crew lesson evidence against the real service (KC5), which the mock specs beside it cannot reach. The Preview flag
 * and the debug seed are the service start's own choices: `startProject({ crewPreview: true, seedProposals: true })`
 * turns on both, so a lost Preview flag fails in `beforeAll` and a lost seed route fails at the first seed.
 *
 * Covered, one real answer per step:
 * - Seeded escape lessons: one seed call writes three escape-source lessons in "Evidence area", and the real
 *   `GET /api/crew/lessons?repo=...` draws all three as rows.
 * - One card: opening a seeded row makes the real `GET /api/crew/lessons/<id>?repo=...` answer 200. Its
 *   `detail.evidence` has an entry with kind `escape`, and the card's "Where it came from" box draws the Source row
 *   with that evidence id as an `<a class="cx-t10r">` link, plus the Updated row.
 * - The escape link: the anchor carries the router's exact `#/settings/crew/escapes` href, and clicking it moves the
 *   hash to that Escapes page.
 * - The samples read: `GET /api/crew/tasks/does-not-exist/samples` answers 404. `service.api` throws on a non-2xx, so
 *   a token-bearing fetch reads the raw status and the body's `not_found` code.
 *
 * What is not covered, honestly:
 * - No crew task runs. There is no task lesson and no EvalHistory sample row, so the samples route is only shown
 *   refusing an unknown task; its success shape and a real task's sample are left to the core and route tests.
 * - The seed writes generic escape-source lessons. No real escape is recorded or confirmed, no engine runs and no brief
 *   carries a lesson. The Escapes page is reached by the link, but this spec does not read this seed's evidence there.
 */

/** The desktop window less its native title bar, as the other real specs use it. */
const WINDOW = { width: 1280, height: 792 };
/** A fresh dev server compiles the page on its first load. */
const PAGE_READY = 30_000;
const READ_TIMEOUT = 30_000;

/** The one area whose seeded lessons this spec reads. */
const EVIDENCE_AREA = "Evidence area";

test.describe.configure({ mode: "serial" });

let service: Service;
let projectId: string;
let projectName: string;

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ crewPreview: true, seedProposals: true }));
  const info = await service.api<{ crew_preview?: boolean }>("GET", "/api/info");
  // A lost crewPreview flag must fail the run, not skip every lessons route.
  expect(info.crew_preview, "the service reports Crew Preview on").toBe(true);
  const projects = await service.api<{ id: string; name: string }[]>("GET", "/api/projects");
  const project = projects.find((entry) => entry.id === projectId);
  expect(project, "the added project is in the real project list").toBeDefined();
  projectName = project!.name;
});

test.afterAll(async () => {
  await service?.stop();
});

/** The one real read for a pathname, started before the navigation that causes it. */
function read(page: Page, pathname: string) {
  return page.waitForResponse(
    (response) => response.request().method() === "GET" && new URL(response.url()).pathname === pathname,
    { timeout: READ_TIMEOUT },
  );
}

/** The answer once it arrives; any status outside the expected set is the failure. */
async function answered(
  pending: Promise<Response>,
  label: string,
  expected: number | readonly number[] = 200,
): Promise<Response> {
  const response = await pending;
  const statuses = typeof expected === "number" ? [expected] : expected;
  expect(statuses, `${label} answered ${response.status()}`).toContain(response.status());
  return response;
}

const lessonsUrl = () => `${service.page}#/settings/crew/lessons?repo=${encodeURIComponent(projectId)}`;
const lessonPath = (id: string) => `/api/crew/lessons/${encodeURIComponent(id)}`;
const missingSamplesPath = "/api/crew/tasks/does-not-exist/samples";

interface Seeded {
  lessons: string[];
  proposal_id: string | null;
}

/** The debug seam: writes `lessons` new escape lessons of `area` and answers the group's open proposal, if any. */
async function seedProposal(area: string, lessons = 3): Promise<Seeded> {
  const seeded = await service.api<Seeded>("POST", "/api/crew/dev/seed-proposal", {
    repo: projectId,
    lessons,
    area,
  });
  expect(seeded.lessons, `the seed wrote ${lessons} lessons`).toHaveLength(lessons);
  return seeded;
}

test("a seeded escape lesson's card links its escape evidence to Escapes and shows Updated", async ({ page }) => {
  test.setTimeout(120_000);
  await page.setViewportSize(WINDOW);

  const seeded = await seedProposal(EVIDENCE_AREA, 3);
  const id = seeded.lessons[0]!;
  const text = `Dev seed lesson 1 for ${EVIDENCE_AREA}.`;

  // The list is the real read: three rows, in this repository's group.
  const listed = read(page, "/api/crew/lessons");
  await page.goto(lessonsUrl());
  await answered(listed, "GET /api/crew/lessons");
  await expect(page.getByRole("heading", { name: `This repository · ${projectName}` })).toBeVisible({
    timeout: PAGE_READY,
  });
  await expect(page.locator(".cx-lsrow")).toHaveCount(3, { timeout: PAGE_READY });

  // Open the first seeded row through its own Open button. Its card makes the real detail read.
  const row = page.locator(".cx-lsrow").filter({ hasText: text });
  await expect(row).toBeVisible({ timeout: PAGE_READY });
  const detailRead = read(page, lessonPath(id));
  await row.getByRole("button", { name: "Open", exact: true }).click();
  const detailResponse = await answered(detailRead, `GET ${lessonPath(id)}`);
  expect(((await detailResponse.json()) as LessonDetail).lesson.id).toBe(id);
  await expect(page.getByRole("heading", { name: /^Crew › Lesson/ })).toBeVisible({ timeout: PAGE_READY });

  // The same lesson read from outside the page carries the seed's escape evidence.
  const detail = await service.api<LessonDetail>(
    "GET",
    `${lessonPath(id)}?repo=${encodeURIComponent(projectId)}`,
  );
  expect(detail.lesson.id).toBe(id);
  const evidence = detail.evidence.find((entry) => entry.kind === "escape");
  expect(evidence, "the seeded lesson carries an escape evidence id").toBeDefined();
  expect(evidence!.id, "the escape evidence id is the seed's own").toMatch(/^dev-seed-\d+$/);

  // The card's Source row: the escape id is a real link to the Escapes page, and the Updated row is drawn.
  const where = page.locator(".cx-fbx").filter({ hasText: "Where it came from" });
  await expect(where).toBeVisible();
  const sourceLabel = where.getByText("Source", { exact: true });
  await expect(sourceLabel).toBeVisible();
  const sourceValue = sourceLabel.locator("xpath=following-sibling::b[1]");
  const escapeLink = sourceValue.getByRole("link", { name: `Escape ${evidence!.id}`, exact: true });
  await expect(escapeLink).toHaveClass("cx-t10r");
  await expect(escapeLink).toHaveAttribute("href", "#/settings/crew/escapes");

  const updatedLabel = where.getByText("Updated", { exact: true });
  await expect(updatedLabel).toBeVisible();
  await expect(updatedLabel.locator("xpath=following-sibling::b[1]")).toHaveText(/\S/);

  // Clicking the evidence link moves the hash to the router's Escapes page.
  await escapeLink.click();
  await expect.poll(() => new URL(page.url()).hash).toContain("settings/crew/escapes");
  expect(new URL(page.url()).hash, "the router's exact Escapes hash").toBe("#/settings/crew/escapes");
});

test("the samples read refuses an unknown task with 404 not_found", async () => {
  // `service.api` has no raw-status helper: it throws on a non-2xx, so its thrown text is the status assertion.
  const thrown = await service.api("GET", missingSamplesPath).then(
    () => "",
    (error: unknown) => String(error),
  );
  expect(thrown, "service.api throws on the samples read's 404").toContain("404");
  expect(thrown, "the thrown answer carries the contract code").toContain("not_found");

  // The raw read past `service.api`: the real status and the body's code, with the page's bearer token.
  const token = new URL(service.page).searchParams.get("token") ?? "";
  expect(token, "the dev server URL carries its bearer token").not.toBe("");
  const response = await fetch(`${service.url}${missingSamplesPath}`, {
    headers: { Authorization: `Bearer ${token}` },
  });
  expect(response.status, "the raw samples read answers 404").toBe(404);
  const failure = (await response.json()) as ApiError;
  expect(failure.code, "the raw answer's contract code").toBe("not_found");
});
