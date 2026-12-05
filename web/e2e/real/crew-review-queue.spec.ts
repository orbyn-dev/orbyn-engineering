import { execFileSync } from "node:child_process";
import {
  mkdirSync,
  mkdtempSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, test, type Page, type Response } from "@playwright/test";
import type { AutopilotAnswered } from "../../src/generated/AutopilotAnswered";
import type { AutopilotCommentPreview } from "../../src/generated/AutopilotCommentPreview";
import type { AutopilotReviewQueue } from "../../src/generated/AutopilotReviewQueue";
import type { AutopilotRevertCheck } from "../../src/generated/AutopilotRevertCheck";
import { libraryReady, startService, type Service } from "./service";

/**
 * The after-merge Review queue against the real service (M31), which the jsdom tests beside it cannot reach.
 *
 * THE MERGE ROWS ARE SEEDED. No merge here was made by a passed crew task: a merge row normally comes from a passed task
 * whose worker ran, and workers are refused off macOS, so this Linux run has no route that creates one. The rows come from
 * the debug-only test seam `POST /api/crew/dev/seed-merges` (a debug service with `ORBYN_DEV_SEED_MERGES=1`, here
 * `startService({ crewPreview: true, seedMerges: true })`; 404 otherwise). The seam stores the rows a passed task would
 * leave (a briefed task under a lead thread, the merge row, a reverted state) but invents no commit: every sha it is given
 * must already be in the project's checkout. So this spec makes a throwaway git repository with the git CLI: a base commit,
 * merge A that changes `x.txt`, a LATER merge B that changes `x.txt` again (it depends on A), an already reverted merge C
 * with its real revert commit, merge D whose line a plain later commit changed (so git refuses its revert), and merges E
 * and F that touch their own files. A passed crew task creating a merge row is NOT exercised here; that part of M31 needs
 * its own real run (the macOS fake-worker path).
 *
 * Covered, against the real routes and real git:
 * - The queue read lists the six seeded rows; five cards wait and one is the reverted card (`review-reverted`) with the
 *   service's reason and revert commit.
 * - Comment: the dialog's preview box shows the outcome of the service's own read-only `comment-preview` (the spec reads
 *   it again and compares), nothing is stored by the preview, and Send posts `comment`.
 * - Looks good: `looks-good` answers 200 and the queue is read again without that card.
 * - Revert, refused by git: D's revert answers 400 with the service's sentence, which stays in the dialog, and the branch
 *   does not move.
 * - Revert with a dependent: the revert check lists B as depending on A (real `git diff-tree`), "Revert this one alone" is
 *   held, the service's own refusal for scope `alone` is read directly, "Revert both together" posts scope `with_later`,
 *   the branch really moves (the file is back to its base text), and the two reverted cards read the reason given.
 *
 * What is not covered, honestly:
 * - A passed crew task creating a merge row (see above), and the crew's own fix task after a Comment: no worker runs, so
 *   only what the service answers to the comment is asserted.
 * - A forge merge's corrective pull request, the watch on main, and a revert that the repository's own checks refuse.
 */

/** The desktop window less its native title bar, as the other real specs use it. */
const WINDOW = { width: 1280, height: 792 };
/** A fresh dev server compiles the page on its first load. */
const PAGE_READY = 30_000;
const READ_TIMEOUT = 30_000;

test.describe.configure({ mode: "serial" });

let service: Service;
let token: string;
let projectId: string;
let folder: string;
let scratch: string;

interface Made {
  before: string;
  merge: string;
  candidate: string;
}
type Merges = Record<"a" | "b" | "c" | "d" | "e" | "f", Made> & {
  cRevert: string;
};
let merges: Merges;
/** The seeded task id of each merge. */
let tasks: Record<keyof Omit<Merges, "cRevert">, string>;

const git = (...args: string[]) =>
  execFileSync("git", args, { cwd: folder, encoding: "utf8" }).trim();

/** A side branch that rewrites `file`, merged into `crew-main` with a merge commit. */
function merge(name: string, file: string, content: string): Made {
  const before = git("rev-parse", "HEAD");
  git("checkout", "-q", "-b", name);
  writeFileSync(join(folder, file), content);
  git("commit", "-q", "-am", name);
  const candidate = git("rev-parse", "HEAD");
  git("checkout", "-q", "crew-main");
  git("merge", "-q", "--no-ff", "-m", name, name);
  return { before, merge: git("rev-parse", "HEAD"), candidate };
}

/** The history the seed names; the checkout ends on `main`, so `crew-main` is not checked out and a real revert may move it. */
function buildHistory(): Merges {
  mkdirSync(folder, { recursive: true });
  git("init", "-q", "-b", "main");
  git("config", "user.email", "spec@example.test");
  git("config", "user.name", "Spec");
  git("config", "commit.gpgsign", "false");
  // The fixture ignores any hooks the contributor's global Git configuration installs.
  git("config", "core.hooksPath", join(scratch, "no-hooks"));
  const base: Record<string, string> = {
    "x.txt": "one\ntwo\nthree\n",
    "z.txt": "z\n",
    "w.txt": "w1\nw2\nw3\n",
    "y.txt": "y\n",
    "v.txt": "v\n",
  };
  for (const [file, content] of Object.entries(base))
    writeFileSync(join(folder, file), content);
  git("add", ".");
  git("commit", "-q", "-m", "base");
  git("checkout", "-q", "-b", "crew-main");
  const a = merge("a", "x.txt", "ONE\ntwo\nthree\n");
  const b = merge("b", "x.txt", "ONE\ntwo\nTHREE\n");
  const c = merge("c", "z.txt", "z changed\n");
  git("revert", "-m", "1", "--no-edit", c.merge);
  const cRevert = git("rev-parse", "HEAD");
  const d = merge("d", "w.txt", "w1\nD\nw3\n");
  writeFileSync(join(folder, "w.txt"), "w1\nlater\nw3\n");
  git("commit", "-q", "-am", "a later change on the same line");
  const e = merge("e", "y.txt", "Y\n");
  const f = merge("f", "v.txt", "V\n");
  git("checkout", "-q", "main");
  return { a, b, c, d, e, f, cRevert };
}

const seedOf = (
  branch: string,
  made: Made,
  extra: Record<string, unknown>,
) => ({
  branch,
  before_commit: made.before,
  merge_commit: made.merge,
  candidate: made.candidate,
  ...extra,
});

test.beforeAll(async () => {
  // The handle is kept before any setup can fail, so teardown can always stop the service.
  service = await startService({ crewPreview: true, seedMerges: true });
  await libraryReady(service);
  const info = await service.api<{ crew_preview?: boolean }>(
    "GET",
    "/api/info",
  );
  // A lost crewPreview flag must fail the run, not skip every Review route.
  expect(info.crew_preview, "the service reports Crew Preview on").toBe(true);
  token = new URL(service.page).searchParams.get("token") ?? "";
  scratch = realpathSync(mkdtempSync(join(tmpdir(), "orbyn-review-queue-")));
  folder = join(scratch, "project");
  merges = buildHistory();
  const project = await service.api<{ id: string }>(
    "POST",
    "/api/projects/add",
    { path: folder },
  );
  projectId = project.id;
  await service.api("POST", `/api/projects/${projectId}/trust`);
  const lead = await service.api<{ id: string }>("POST", "/api/threads", {
    project_id: projectId,
    engine: "codex",
    title: "Crew lead",
  });
  // Oldest first: a later entry is a later merge of the branch.
  const seeded = await service.api<{ tasks: string[] }>(
    "POST",
    "/api/crew/dev/seed-merges",
    {
      repo: projectId,
      lead: lead.id,
      merges: [
        seedOf("crew-main", merges.a, { risk: "high" }),
        seedOf("crew-main", merges.b, { risk: "medium" }),
        seedOf("crew-main", merges.c, {
          risk: "medium",
          reverted_commit: merges.cRevert,
          reverted_reason: "It broke the build.",
        }),
        seedOf("crew-main", merges.d, { risk: "low" }),
        seedOf("crew-main", merges.e, { risk: "low" }),
        seedOf("crew-main", merges.f, { risk: "medium" }),
      ],
    },
  );
  expect(seeded.tasks).toHaveLength(6);
  const [a, b, c, d, e, f] = seeded.tasks as [
    string,
    string,
    string,
    string,
    string,
    string,
  ];
  tasks = { a, b, c, d, e, f };
});

test.afterAll(async () => {
  await service?.stop();
  if (scratch) rmSync(scratch, { recursive: true, force: true });
});

/** The real read for a pathname, started before the navigation that causes it. */
function read(page: Page, pathname: string) {
  return page.waitForResponse(
    (response) =>
      response.request().method() === "GET" &&
      new URL(response.url()).pathname === pathname,
    { timeout: READ_TIMEOUT },
  );
}

/** The real write for a method and pathname, started before the click that causes it. */
function write(page: Page, method: string, pathname: string) {
  return page.waitForResponse(
    (response) =>
      response.request().method() === method &&
      new URL(response.url()).pathname === pathname,
    { timeout: READ_TIMEOUT },
  );
}

const answerPath = (task: string, verb: string) =>
  `/api/crew/autopilot/review/${encodeURIComponent(task)}/${verb}`;
const queueUrl = () => `${service.page}#/crew/review`;

/** A card is named by its risk and its title, which the live queue takes from the merged candidate commit. */
const card = (page: Page, made: Made) =>
  page.locator(`article[aria-label$="${made.candidate}"]`);

/** A direct call with the person's token, to read the status and sentence of an answer the screen cannot send. */
async function direct(
  method: string,
  path: string,
  body?: unknown,
): Promise<{ status: number; body: Record<string, unknown> }> {
  const response = await fetch(`${service.url}${path}`, {
    method,
    headers: {
      Authorization: `Bearer ${token}`,
      ...(body === undefined ? {} : { "Content-Type": "application/json" }),
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  return {
    status: response.status,
    body: (await response.json()) as Record<string, unknown>,
  };
}

async function json<T>(response: Response): Promise<T> {
  return (await response.json()) as T;
}

test("the queue lists the seeded merges, the reverted one drawn with its reason and revert commit", async ({
  page,
}) => {
  await page.setViewportSize(WINDOW);
  const queue = read(page, "/api/crew/autopilot/review");
  await page.goto(queueUrl());
  const response = await queue;
  expect(response.status()).toBe(200);
  const body = await json<AutopilotReviewQueue>(response);
  expect(body.total).toBe(6);
  expect(body.items.map((item) => item.merge_commit).sort()).toEqual(
    Object.values({
      a: merges.a,
      b: merges.b,
      c: merges.c,
      d: merges.d,
      e: merges.e,
      f: merges.f,
    })
      .map((made) => made.merge)
      .sort(),
  );
  const reverted = body.items.filter(
    (item) => item.review_state === "reverted",
  );
  expect(reverted).toHaveLength(1);
  expect(reverted[0]).toMatchObject({
    task_id: tasks.c,
    revert_commit: merges.cRevert,
    reverted_reason: "It broke the build.",
    reverted_by: "person",
  });

  const list = page.getByRole("list", { name: "Merges to review" });
  await expect(list.getByRole("article")).toHaveCount(6, {
    timeout: PAGE_READY,
  });
  for (const made of [merges.a, merges.b, merges.d, merges.e, merges.f]) {
    const waiting = card(page, made);
    await expect(waiting).toBeVisible();
    for (const name of ["Looks good", "Comment", "Revert"])
      await expect(
        waiting.getByRole("button", { name, exact: true }),
      ).toBeEnabled();
  }
  const done = card(page, merges.c);
  await expect(done).toContainText(
    `Reverted by you in ${merges.cRevert.slice(0, 7)} · It broke the build.`,
  );
  await expect(
    done.getByRole("button", { name: "Revert", exact: true }),
  ).toHaveCount(0);
  await expect(
    page.getByRole("button", { name: "To review 5", exact: true }),
  ).toBeVisible();
  await expect(
    page.getByRole("button", { name: "Reverted 1", exact: true }),
  ).toBeVisible();
});

test("Comment shows the service's own preview brief and sends the comment", async ({
  page,
}) => {
  await page.setViewportSize(WINDOW);
  await page.goto(queueUrl());
  await expect(
    page.getByRole("list", { name: "Merges to review" }).getByRole("article"),
  ).toHaveCount(6, { timeout: PAGE_READY });
  await card(page, merges.f)
    .getByRole("button", { name: "Comment", exact: true })
    .click();
  const dialog = page.getByRole("dialog", { name: "Comment on this merge" });
  await expect(dialog).toBeVisible();
  const text = "Add a note about the v file.";
  const previewing = write(
    page,
    "POST",
    answerPath(tasks.f, "comment-preview"),
  );
  await dialog.getByRole("textbox", { name: "What should change?" }).fill(text);
  const preview = await previewing;
  expect(preview.status()).toBe(200);
  const brief = (await json<AutopilotCommentPreview>(preview)).brief as {
    outcome?: string;
  };
  expect(
    brief.outcome,
    "the service's preview brief has an outcome",
  ).toBeTruthy();
  // The box says what the service's read said, and nothing is stored by reading it.
  await expect(
    dialog.getByText(`“${brief.outcome!.trim()}”`, { exact: true }),
  ).toBeVisible();
  const stored = (await direct("GET", "/api/crew/autopilot/review"))
    .body as unknown as AutopilotReviewQueue;
  expect(
    stored.items.find((item) => item.task_id === tasks.f)?.review_state,
  ).toBe("pending");

  const sending = write(page, "POST", answerPath(tasks.f, "comment"));
  await dialog
    .getByRole("button", { name: "Send as a fix brief", exact: true })
    .click();
  const sent = await sending;
  expect(sent.status(), "the service took the comment").toBe(200);
  const answered = await json<AutopilotAnswered>(sent);
  expect(answered).toMatchObject({
    task_id: tasks.f,
    review_state: "commented",
  });
  await expect(dialog).toBeHidden();
  await expect(
    page.getByText("Crew opened a fix brief for it", { exact: false }),
  ).toBeVisible();
  // A commented merge leaves the waiting list: it is the crew's fix task now.
  await expect(card(page, merges.f)).toHaveCount(0);
});

test("Looks good answers 200 and the queue is read again without the card", async ({
  page,
}) => {
  await page.setViewportSize(WINDOW);
  await page.goto(queueUrl());
  await expect(card(page, merges.e)).toBeVisible({ timeout: PAGE_READY });
  const answering = write(page, "POST", answerPath(tasks.e, "looks-good"));
  const reread = read(page, "/api/crew/autopilot/review");
  await card(page, merges.e)
    .getByRole("button", { name: "Looks good", exact: true })
    .click();
  const response = await answering;
  expect(response.status()).toBe(200);
  expect(await json<AutopilotAnswered>(response)).toMatchObject({
    task_id: tasks.e,
    review_state: "looks_good",
  });
  expect((await reread).status()).toBe(200);
  await expect(card(page, merges.e)).toHaveCount(0);
  await expect(
    page.getByText(`${merges.e.candidate} is marked as reviewed.`),
  ).toBeVisible();
});

test("a revert git refuses stays in the dialog with the service's sentence and moves nothing", async ({
  page,
}) => {
  await page.setViewportSize(WINDOW);
  const tip = git("rev-parse", "crew-main");
  await page.goto(queueUrl());
  await expect(card(page, merges.d)).toBeVisible({ timeout: PAGE_READY });
  const checking = read(
    page,
    `/api/crew/autopilot/review/${encodeURIComponent(tasks.d)}/revert-check`,
  );
  await card(page, merges.d)
    .getByRole("button", { name: "Revert", exact: true })
    .click();
  const dialog = page.getByRole("dialog", { name: "Revert this merge" });
  await expect(dialog).toBeVisible();
  const check = await json<AutopilotRevertCheck>(await checking);
  expect(check.later_merges.some((one) => one.depends)).toBe(false);
  const reverting = write(page, "POST", answerPath(tasks.d, "revert"));
  await dialog
    .getByRole("button", { name: "Open the revert", exact: true })
    .click();
  const refused = await reverting;
  expect(refused.status()).toBe(400);
  const sentence = ((await refused.json()) as { message: string }).message;
  expect(sentence).toBe(
    "a later change touches the same lines, so it cannot be reverted cleanly",
  );
  await expect(dialog.getByRole("alert")).toHaveText(sentence);
  await expect(dialog).toBeVisible();
  expect(
    git("rev-parse", "crew-main"),
    "a refused revert moves no branch",
  ).toBe(tip);
  await dialog.getByRole("button", { name: "Cancel", exact: true }).click();
  await expect(dialog).toBeHidden();
});

test("a revert with a dependent holds 'alone', and 'both together' really reverts both", async ({
  page,
}) => {
  await page.setViewportSize(WINDOW);
  const tip = git("rev-parse", "crew-main");
  await page.goto(queueUrl());
  await expect(card(page, merges.a)).toBeVisible({ timeout: PAGE_READY });
  const checking = read(
    page,
    `/api/crew/autopilot/review/${encodeURIComponent(tasks.a)}/revert-check`,
  );
  await card(page, merges.a)
    .getByRole("button", { name: "Revert", exact: true })
    .click();
  const dialog = page.getByRole("dialog", {
    name: "Another merge depends on this one",
  });
  await expect(dialog).toBeVisible();
  const check = await json<AutopilotRevertCheck>(await checking);
  const dependents = check.later_merges.filter((one) => one.depends);
  // The verdict is real git: B shares x.txt with A, and the later merges of other files do not depend on it.
  expect(dependents.map((one) => one.task_id)).toEqual([tasks.b]);
  await expect(
    dialog.getByText("Depends on it", { exact: true }),
  ).toBeVisible();
  await expect(dialog).toContainText(
    `${merges.b.merge.slice(0, 7)} · ${tasks.b}`,
  );
  const alone = dialog.getByRole("button", {
    name: "Revert this one alone",
    exact: true,
  });
  await expect(alone).toBeDisabled();
  await expect(alone).toHaveAttribute(
    "title",
    "1 later merge depends on this one, so Crew refuses to revert it alone",
  );

  // The service's own refusal for the scope the screen holds back.
  const direct400 = await direct("POST", answerPath(tasks.a, "revert"), {
    merge_commit: merges.a.merge,
    scope: "alone",
  });
  expect(direct400.status).toBe(400);
  expect(direct400.body.message).toBe(
    "1 later merge depends on this one (they change the same files), so it cannot be reverted alone. Revert it with the later merges.",
  );
  expect(git("rev-parse", "crew-main")).toBe(tip);

  await dialog.getByRole("textbox").fill("Wrong default.");
  const reverting = write(page, "POST", answerPath(tasks.a, "revert"));
  await dialog
    .getByRole("button", { name: "Revert both together", exact: true })
    .click();
  const response = await reverting;
  expect(response.status()).toBe(200);
  expect(JSON.parse(response.request().postData() ?? "{}")).toEqual({
    merge_commit: merges.a.merge,
    reason: "Wrong default.",
    scope: "with_later",
  });
  const answered = await json<AutopilotAnswered>(response);
  expect(answered).toMatchObject({
    task_id: tasks.a,
    review_state: "reverted",
    reason: "Wrong default.",
  });
  expect(answered.revert_commits).toHaveLength(2);
  await expect(dialog).toBeHidden();

  // Real git moved: the branch has two new revert commits and x.txt reads as it did before A.
  expect(git("rev-parse", "crew-main")).not.toBe(tip);
  expect(git("show", "crew-main:x.txt")).toBe("one\ntwo\nthree");
  expect(git("rev-list", "--count", `${tip}..crew-main`)).toBe("2");
  await expect(
    page.getByText(
      `${merges.a.candidate} was reverted together with 1 later merge`,
      { exact: false },
    ),
  ).toBeVisible();
  // The queue read again draws both as reverted, with the reason the person gave.
  for (const made of [merges.a, merges.b]) {
    await expect(card(page, made)).toContainText("Reverted by you");
    await expect(card(page, made)).toContainText("Wrong default.");
  }
  await expect(
    page.getByRole("button", { name: "Reverted 3", exact: true }),
  ).toBeVisible();
});
