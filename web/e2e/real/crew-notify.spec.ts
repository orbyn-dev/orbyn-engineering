import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { expect, test } from "@playwright/test";
import type { AutopilotDigest } from "../../src/generated/AutopilotDigest";
import type { AutopilotDigestClaim } from "../../src/generated/AutopilotDigestClaim";
import type { NeedsYouList } from "../../src/generated/NeedsYouList";
import type { NeedsYouNotified } from "../../src/generated/NeedsYouNotified";
import { libraryReady, startService, type Service } from "./service";

/**
 * Crew device notifications (M30, KC10) against the real service: the once-per-wait claim and the daily digest claim, the two
 * routes the web hooks `useCrewNotifications` and `useCrewDigestNotification` call before they raise a notification, plus the
 * real-browser digest poll and notification click opening Crew home.
 *
 * THE WAITING ITEM IS SEEDED. Crew workers run on macOS only and a watch's second window can be an hour away, so this Linux run
 * has no route that makes a needs-you item. One merge row is stored through the debug-only seam `POST /api/crew/dev/seed-merges`
 * (`ORBYN_DEV_SEED_MERGES=1`) with `needs_person`, which makes it a `merge_waiting` item of `GET /api/crew/needs-you`. The merge
 * is a real commit of a throwaway git repository, but no passed crew task made it.
 *
 * Covered, over HTTP against the real routes: the item is listed; the claim gives it to the first ask and nothing to the second;
 * an item the service does not know is never given; the digest read counts it as one thing that waited and still waits; no digest
 * is claimed before a send time is saved; once it is, the first claim of the local day gets the digest and later ones nothing;
 * the merge is the digest's one merge; a Looks good answer takes the item off the list and the digest read says nothing still
 * waits while the thing that waited stays counted. Covered in a real browser: `useCrewDigestNotification` posts
 * `/api/crew/autopilot/digest/claim`, raises the `"Crew digest"` notification with its waited/open counts, and clicking the card
 * opens Crew home (`#/crew/approvals`).
 *
 * Not covered: the OS notification card itself in the packaged desktop app (the browser's `window.Notification` global is
 * observed in headless Chromium with `document.hidden` set to true), a later wait of the same item being announced again (its
 * claim is in the core tests), and a worker-made merge.
 */

test.describe.configure({ mode: "serial" });

let service: Service;
let scratch: string;
let task: string;

const git = (folder: string, ...args: string[]) =>
  execFileSync("git", args, { cwd: folder, encoding: "utf8" }).trim();

async function seedWaitingMerge(target: Service, scratchDir: string): Promise<string> {
  const info = await target.api<{ crew_preview?: boolean }>("GET", "/api/info");
  expect(info.crew_preview, "the service reports Crew Preview on").toBe(true);
  const folder = join(scratchDir, "project");
  mkdirSync(folder, { recursive: true });
  git(folder, "init", "-q", "-b", "main");
  git(folder, "config", "user.email", "spec@example.test");
  git(folder, "config", "user.name", "Spec");
  git(folder, "config", "commit.gpgsign", "false");
  git(folder, "config", "core.hooksPath", join(scratchDir, "no-hooks"));
  writeFileSync(join(folder, "x.txt"), "one\n");
  git(folder, "add", ".");
  git(folder, "commit", "-q", "-m", "base");
  git(folder, "checkout", "-q", "-b", "crew-main");
  const before = git(folder, "rev-parse", "HEAD");
  git(folder, "checkout", "-q", "-b", "a");
  writeFileSync(join(folder, "x.txt"), "ONE\n");
  git(folder, "commit", "-q", "-am", "a");
  const candidate = git(folder, "rev-parse", "HEAD");
  git(folder, "checkout", "-q", "crew-main");
  git(folder, "merge", "-q", "--no-ff", "-m", "a", "a");
  const merge = git(folder, "rev-parse", "HEAD");
  git(folder, "checkout", "-q", "main");
  const project = await target.api<{ id: string }>("POST", "/api/projects/add", { path: folder });
  await target.api("POST", `/api/projects/${project.id}/trust`);
  const lead = await target.api<{ id: string }>("POST", "/api/threads", { project_id: project.id, engine: "codex", title: "Crew lead" });
  const seeded = await target.api<{ tasks: string[] }>("POST", "/api/crew/dev/seed-merges", {
    repo: project.id,
    lead: lead.id,
    merges: [{ branch: "crew-main", before_commit: before, merge_commit: merge, candidate, risk: "high", needs_person: "A person must look at this merge." }],
  });
  expect(seeded.tasks).toHaveLength(1);
  return seeded.tasks[0]!;
}

test.beforeAll(async () => {
  service = await startService({ crewPreview: true, seedMerges: true });
  await libraryReady(service);
  scratch = realpathSync(mkdtempSync(join(tmpdir(), "orbyn-crew-notify-")));
  task = await seedWaitingMerge(service, scratch);
});

test.afterAll(async () => {
  await service?.stop();
  if (scratch) rmSync(scratch, { recursive: true, force: true });
});

const notify = (items: { kind: string; id: string }[]) => service.api<NeedsYouNotified>("POST", "/api/crew/needs-you/notify", { items });
const claim = () => service.api<AutopilotDigestClaim>("POST", "/api/crew/autopilot/digest/claim");

test("the seeded merge is one needs-you item and the notify claim gives it once", async () => {
  const list = await service.api<NeedsYouList>("GET", "/api/crew/needs-you");
  expect(list.items).toHaveLength(1);
  expect(list.items[0]).toMatchObject({ kind: "merge_waiting", id: task, dismissible: false });
  const ref = { kind: "merge_waiting", id: task };
  expect(await notify([ref, { kind: "merge_waiting", id: "sha256:unknown" }])).toEqual({ claimed: [ref] });
  expect(await notify([ref])).toEqual({ claimed: [] });
  expect(await notify([ref])).toEqual({ claimed: [] });
});

test("the digest read counts the announced item as waited and still open", async () => {
  const digest = await service.api<AutopilotDigest>("GET", "/api/crew/autopilot/digest");
  expect(digest.quiet).toBe(false);
  expect(digest.waited).toBe(1);
  expect(digest.still_open).toBe(1);
  expect(digest.merged_count).toBe(1);
});

test("the digest claim waits for a saved send time, then goes to the first ask of the local day only", async () => {
  // No send time yet: nothing is claimed, and the refusal does not use the day up.
  expect(await claim()).toMatchObject({ claimed: false });
  expect((await claim()).digest ?? null).toBeNull();

  // 00:00 has always passed, so a claim is due whatever the clock says.
  await service.api("POST", "/api/crew/autopilot/digest/schedule/set", { time: "00:00", utc_offset_minutes: 0 });
  const first = await claim();
  expect(first.claimed).toBe(true);
  expect(first.digest).toMatchObject({ quiet: false, merged_count: 1, waited: 1, still_open: 1 });
  expect(first.digest?.merged[0]?.task_id).toBe(task);
  expect(await claim()).toMatchObject({ claimed: false });
  expect((await claim()).digest ?? null).toBeNull();
});

test("Looks good takes the item off the list while the thing that waited stays counted", async () => {
  const merge = (await service.api<{ items: { task_id: string; merge_commit: string }[] }>("GET", "/api/crew/autopilot/review")).items[0]!;
  expect(merge.task_id).toBe(task);
  await service.api("POST", `/api/crew/autopilot/review/${task}/looks-good`, { merge_commit: merge.merge_commit });
  expect((await service.api<NeedsYouList>("GET", "/api/crew/needs-you")).items).toEqual([]);
  expect(await notify([{ kind: "merge_waiting", id: task }])).toEqual({ claimed: [] });
});

test("useCrewDigestNotification claims the digest in a real browser and clicking the card opens Crew home", async ({ page, context }) => {
  test.setTimeout(90_000);
  await context.grantPermissions(["notifications"]);
  const digestService = await startService({ crewPreview: true, seedMerges: true });
  const digestScratch = realpathSync(mkdtempSync(join(tmpdir(), "orbyn-crew-digest-browser-")));
  try {
    await libraryReady(digestService);
    const digestTask = await seedWaitingMerge(digestService, digestScratch);
    // The digest counts items already announced via needs-you/notify; claiming here also keeps useCrewNotifications from racing the digest poll.
    expect(
      await digestService.api<NeedsYouNotified>("POST", "/api/crew/needs-you/notify", {
        items: [{ kind: "merge_waiting", id: digestTask }],
      }),
    ).toEqual({ claimed: [{ kind: "merge_waiting", id: digestTask }] });
    await digestService.api("POST", "/api/crew/autopilot/digest/schedule/set", { time: "00:00", utc_offset_minutes: 0 });

    await page.addInitScript(() => {
      localStorage.setItem("orbyn.prefs.v1", JSON.stringify({ threadNotifications: true, crewNotifications: true }));
      const notes: Array<{ title: string; body: string; tag: string; closed: boolean; triggerClick: () => void }> = [];
      Object.assign(window, { __digestNotes: notes });
      window.Notification = class {
        static permission = "granted";
        static requestPermission = () => Promise.resolve("granted");
        onclick: (() => void) | null = null;
        private readonly entry: { title: string; body: string; tag: string; closed: boolean; triggerClick: () => void };
        constructor(title: string, options?: { body?: string; tag?: string }) {
          this.entry = {
            title,
            body: options?.body ?? "",
            tag: options?.tag ?? "",
            closed: false,
            triggerClick: () => this.onclick?.(),
          };
          notes.push(this.entry);
        }
        close() {
          this.entry.closed = true;
        }
      } as unknown as typeof Notification;
      Object.defineProperty(document, "hidden", { get: () => true });
    });

    const claimed = page.waitForResponse(
      (response) => response.request().method() === "POST" && new URL(response.url()).pathname === "/api/crew/autopilot/digest/claim",
      { timeout: 30_000 },
    );
    await page.goto(digestService.page);
    const claimResponse = await claimed;
    expect(claimResponse.status()).toBe(200);
    expect(await claimResponse.json()).toMatchObject({
      claimed: true,
      digest: { quiet: false, merged_count: 1, waited: 1, still_open: 1 },
    });

    type RecordedNote = { title: string; body: string; tag: string; closed: boolean };
    const digestNote = () =>
      page.evaluate(
        () => (window as unknown as { __digestNotes: RecordedNote[] }).__digestNotes.find((note) => note.tag === "crew-digest") ?? null,
      );

    await expect.poll(digestNote, { timeout: 15_000 }).toEqual({
      title: "Crew digest",
      body: "1 thing waited, 1 is still open",
      tag: "crew-digest",
      closed: false,
    });

    await page.evaluate(() => {
      const notes = (window as unknown as { __digestNotes: Array<{ tag: string; triggerClick: () => void }> }).__digestNotes;
      notes.find((note) => note.tag === "crew-digest")?.triggerClick();
    });

    await expect(page).toHaveURL(/#\/crew\/approvals$/);
    await expect(page.getByRole("heading", { name: "Crew", exact: true })).toBeVisible({ timeout: 15_000 });
    await expect(page.getByRole("tab", { name: "Approvals", exact: true })).toHaveAttribute("aria-selected", "true");
    expect((await digestNote())?.closed).toBe(true);
  } finally {
    await digestService.stop();
    rmSync(digestScratch, { recursive: true, force: true });
  }
});
