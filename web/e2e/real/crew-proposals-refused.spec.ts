import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { expect, test, type Page, type Response } from "@playwright/test";
import type { ApiError } from "../../src/generated/ApiError";
import type { SkillProposal } from "../../src/generated/SkillProposal";
import type { SkillProposalList } from "../../src/generated/SkillProposalList";
import { startProject, type Service } from "./service";

/**
 * The refusals of Approve on the review page, against the real service in a real browser (KC9). `crew-proposals.spec.ts`
 * drives the happy path from the card; the service's own 409 `name_taken` and 400 `secret_refused` were run over HTTP only
 * (`crates/orbynd/tests/crew_skill_proposal.rs`). Here the person edits the skill text on the review page:
 * - a text naming a skill the shared library holds (`how`, which the test service's library ships) answers 409
 *   `name_taken`; the page shows the service's sentence under "Can't add the skill", keeps the edited text, the proposal
 *   stays open and no folder is made under `<data>/skills-local`;
 * - a text holding a `ghp_` token answers 400 `secret_refused`; the page shows the service's exact sentence as an alert,
 *   marks the text invalid and writes nothing; removing the token and pressing Approve then answers 200 and the skill
 *   file under `<data>/skills-local/<name>/SKILL.md` holds the person's edited text and a `local_revision`.
 *
 * Not covered: a real engine, a name taken by an earlier local skill through the browser, editing an existing local skill.
 */

const WINDOW = { width: 1280, height: 792 };
const PAGE_READY = 30_000;
const READ_TIMEOUT = 30_000;
const SECRET_REFUSAL = "Not saved: this looks like it holds a secret. Edit it and save again.";

test.describe.configure({ mode: "serial" });

let service: Service;
let projectId: string;

test.beforeAll(async () => {
  ({ service, projectId } = await startProject({ crewPreview: true, seedProposals: true }));
  const info = await service.api<{ crew_preview?: boolean }>("GET", "/api/info");
  expect(info.crew_preview, "the service reports Crew Preview on").toBe(true);
});

test.afterAll(async () => {
  await service?.stop();
});

const slug = (value: string) => value.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "");
const skillNameFor = (area: string) => `crew-escape-${slug(area)}`;
const skillFile = (name: string) => join(service.dataDir, "skills-local", name, "SKILL.md");
const skillFolder = (name: string) => join(service.dataDir, "skills-local", name);
const proposalsUrl = () => `/api/crew/skill-proposals?repo=${encodeURIComponent(projectId)}`;
const approvePath = (id: string) => `/api/crew/skill-proposals/${encodeURIComponent(id)}/approve`;

function write(page: Page, method: string, pathname: string) {
  return page.waitForResponse(
    (response) => response.request().method() === method && new URL(response.url()).pathname === pathname,
    { timeout: READ_TIMEOUT },
  );
}

async function answered(pending: Promise<Response>, expected: number): Promise<Response> {
  const response = await pending;
  expect(response.status(), `the write answered ${response.status()}`).toBe(expected);
  return response;
}

/** Seeds three lessons in one area and opens the proposal's review page, started from the real card's Review button. */
async function openReview(page: Page, area: string): Promise<SkillProposal> {
  const seeded = await service.api<{ lessons: string[]; proposal_id: string | null }>("POST", "/api/crew/dev/seed-proposal", {
    repo: projectId,
    lessons: 3,
    area,
  });
  expect(seeded.proposal_id, "three lessons make a proposal").not.toBeNull();
  const list = await service.api<SkillProposalList>("GET", proposalsUrl());
  const proposal = list.proposals.find((one) => one.id === seeded.proposal_id)!;
  expect(proposal.state).toBe("open");
  await page.setViewportSize(WINDOW);
  await page.goto(`${service.page}#/settings/crew/lessons?repo=${encodeURIComponent(projectId)}`);
  const card = page.getByRole("region", { name: `Proposed skill ${skillNameFor(area)}`, exact: true });
  await expect(card).toBeVisible({ timeout: PAGE_READY });
  await card.getByRole("button", { name: `Review ${skillNameFor(area)}`, exact: true }).click();
  await expect(page.getByRole("heading", { name: /^Crew › Proposed skill/ })).toBeVisible({ timeout: PAGE_READY });
  await expect(page.getByRole("textbox", { name: "Skill text" })).toHaveValue(proposal.text, { timeout: PAGE_READY });
  return proposal;
}

async function stillOpen(proposal: SkillProposal) {
  const list = await service.api<SkillProposalList>("GET", proposalsUrl());
  const now = list.proposals.find((one) => one.id === proposal.id)!;
  expect(now.state, "the refused proposal is still open").toBe("open");
  expect(now.rev).toBe(proposal.rev);
}

test("a text naming a shared-library skill is refused name_taken and the page keeps the text", async ({ page }) => {
  test.setTimeout(120_000);
  const proposal = await openReview(page, "src/taken");
  const name = skillNameFor("src/taken");
  const edited = "---\nname: how\ndescription: Another.\n---\n\n- Mine.\n";
  const box = page.getByRole("textbox", { name: "Skill text" });
  await box.fill(edited);

  const approving = write(page, "POST", approvePath(proposal.id));
  await page.getByRole("button", { name: "Approve", exact: true }).click();
  const refused = (await (await answered(approving, 409)).json()) as ApiError;
  expect(refused.code).toBe("name_taken");

  const banner = page.getByRole("alert").filter({ hasText: "Can’t add the skill" });
  await expect(banner).toBeVisible({ timeout: PAGE_READY });
  await expect(banner).toContainText(refused.message);
  await expect(banner).toContainText("Nothing was added. Your text is still here and the proposal is still open.");
  await expect(box).toHaveValue(edited);
  await expect(page.getByRole("button", { name: "Approve", exact: true })).toBeEnabled();

  expect(existsSync(skillFolder("how")), "no local skill was written at the taken name").toBe(false);
  expect(existsSync(skillFolder(name)), "nor at the proposal's own name").toBe(false);
  await stillOpen(proposal);
});

test("a text holding a secret is refused, then the same page approves the cleaned text", async ({ page }) => {
  test.setTimeout(120_000);
  const proposal = await openReview(page, "src/secret");
  const name = skillNameFor("src/secret");
  const box = page.getByRole("textbox", { name: "Skill text" });
  const secret = `---\nname: ${name}\ndescription: A template.\n---\n\nThe token is ghp_${"q".repeat(36)}.\n`;
  await box.fill(secret);

  const refusing = write(page, "POST", approvePath(proposal.id));
  await page.getByRole("button", { name: "Approve", exact: true }).click();
  const refused = (await (await answered(refusing, 400)).json()) as ApiError;
  expect(refused.code).toBe("secret_refused");
  expect(refused.message).toBe(SECRET_REFUSAL);

  const alert = page.getByRole("alert").filter({ hasText: SECRET_REFUSAL });
  await expect(alert).toBeVisible({ timeout: PAGE_READY });
  await expect(box).toHaveValue(secret);
  await expect(box).toHaveClass(/cx-invalid/);
  expect(existsSync(skillFolder(name)), "nothing was written").toBe(false);
  await stillOpen(proposal);

  const clean = `---\nname: ${name}\ndescription: A cleaned template.\n---\n\n- Keep the check green before merging.\n`;
  await box.fill(clean);
  const approving = write(page, "POST", approvePath(proposal.id));
  await page.getByRole("button", { name: "Approve", exact: true }).click();
  const approved = (await (await answered(approving, 200)).json()) as SkillProposal;
  expect(approved.state).toBe("approved");
  expect(approved.skill?.name).toBe(name);

  await expect(page.getByRole("status").filter({ hasText: "Added to skills-local." })).toBeVisible({ timeout: PAGE_READY });
  const written = readFileSync(skillFile(name), "utf8");
  expect(written).toContain(`name: ${name}`);
  expect(written).toContain("local_revision");
  expect(written).toContain("- Keep the check green before merging.");
  expect(written).not.toContain("ghp_");
});
