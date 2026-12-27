import { execFileSync } from "node:child_process";
import { expect, test, type Page } from "@playwright/test";
import { openDetails, send, settled, startProject, threadIdOf, type Service } from "./service";
import { startForgejoStandIn } from "./forgejo-standin";
import { startGitLabStandIn } from "./gitlab-standin";

/**
 * F69, linking a NON-GitHub issue to a thread, on a real `orbynd` with `ORBYN_ISSUES=1`. No browser route is mocked.
 *
 * Real: the service, `GET /api/issues/find`, `POST /api/threads/{id}/issue-links` and `.../remove`, `GET /api/issues/links`, the connect
 * routes (host and token), and the Link an issue dialog, the Details card, the header chip and the issue page in the page.
 * Stand-in: Forgejo is `forgejo-standin.ts` and GitLab is `gitlab-standin.ts`, each through its debug-only
 * `ORBYN_E2E_TRACKER_ORIGIN_*` override, with tokens kept in memory. Neither is a real tracker, and their field names stay unverified
 * against a real Forgejo, Codeberg or GitLab.
 *
 * Covered, once for Forgejo and once for GitLab: the dialog's search finds the tracker's issue (tracker label and scope on the row),
 * Link sends exactly one `POST /api/threads/{id}/issue-links` (204) and the service keeps the snapshot, the Details row and the header
 * chip show the tracker's display key, the issue page's Linked threads card lists the thread, and Unlink removes it (one write, chip gone,
 * the card empty again). Not covered: a real Forgejo or GitLab, Azure DevOps and Linear, and the phone sheet.
 */

test.describe.configure({ mode: "serial" });
test.setTimeout(120_000);

const SCOPE = "acme/widgets";
const WINDOW = { width: 1500, height: 1000 };

interface IssueRef {
  tracker: string;
  scope: string;
  key: string;
  display_key: string;
  title: string;
  state: { category: "open" | "closed" };
}

interface Kind {
  tracker: "forgejo" | "gitlab";
  label: string;
  host: string;
  title: string;
  /** The word the search types: the issue's number, which the find route reads as the issue key. */
  search: string;
}

const KINDS: Kind[] = [
  { tracker: "forgejo", label: "Forgejo", host: "https://forge.example.test", title: "Retry the queue", search: "1" },
  { tracker: "gitlab", label: "GitLab", host: "https://gitlab.example.test", title: "Retry the queue", search: "1" },
];

const chip = (page: Page) => page.locator(".iss-chip-btn");

for (const kind of KINDS) {
  test.describe(kind.label, () => {
    let service: Service;
    let projectId = "";
    let stop: () => Promise<void> = async () => undefined;
    const links = () => service.api<Record<string, IssueRef[]>>("GET", "/api/issues/links");
    const issuePage = `#/issues/${kind.tracker}/${encodeURIComponent(SCOPE)}/1`;

    test.beforeAll(async () => {
      if (kind.tracker === "forgejo") {
        const standIn = await startForgejoStandIn({ scope: SCOPE });
        stop = async () => standIn.stop();
        ({ service, projectId } = await startProject({ forge: true, issues: true, fakeEngines: true, env: { ORBYN_E2E_TRACKER_ORIGIN_FORGEJO: standIn.origin, ORBYN_E2E_MEMORY_CREDENTIALS: "1" } }));
        execFileSync("git", ["-C", service.repo, "remote", "set-url", "origin", `${kind.host}/${SCOPE}.git`]);
        const row = await service.api<Record<string, unknown>>("POST", "/api/issues/trackers/forgejo/connect", { host: kind.host, token: standIn.token });
        expect(row).toMatchObject({ tracker: "forgejo", connected: true });
      } else {
        const standIn = await startGitLabStandIn({ scope: SCOPE });
        stop = async () => standIn.stop();
        ({ service, projectId } = await startProject({ forge: true, issues: true, fakeEngines: true, env: { ORBYN_E2E_TRACKER_ORIGIN_GITLAB: standIn.origin, ORBYN_E2E_MEMORY_CREDENTIALS: "1" } }));
        execFileSync("git", ["-C", service.repo, "remote", "set-url", "origin", `${kind.host}/${SCOPE}.git`]);
        const row = await service.api<Record<string, unknown>>("POST", "/api/issues/trackers/gitlab/connect", { host: kind.host, token: standIn.token, scope: SCOPE });
        expect(row).toMatchObject({ tracker: "gitlab", connected: true });
      }
    });
    test.afterAll(async () => {
      await service?.stop();
      await stop();
    });

    test(`${kind.label}: the Link an issue dialog finds the issue, one write links it, the chip and the issue page show it, and Unlink removes it`, async ({ page }) => {
      await page.setViewportSize(WINDOW);
      await page.goto(`${service.page}#/new/${projectId}`);
      await send(page, "start on the retry issue");
      await expect(page).toHaveURL(/#\/threads\//);
      const threadId = threadIdOf(page);
      await settled(service, threadId);
      const written = (suffix: string) => (response: { request(): { method(): string }; url(): string }) =>
        response.request().method() === "POST" && new URL(response.url()).pathname === `/api/threads/${threadId}/issue-links${suffix}`;

      // Nothing is linked yet, and the find route answers the tracker's issue with its own label data.
      expect((await links())[threadId] ?? []).toEqual([]);
      const found = await service.api<IssueRef[]>("GET", `/api/issues/find?q=${kind.search}`);
      expect(found.some((issue) => issue.tracker === kind.tracker && issue.scope === SCOPE && issue.key === "1")).toBe(true);

      const card = await openDetails(page);
      await expect(card.getByText("None linked")).toBeVisible();
      await card.getByRole("button", { name: "Link an issue…" }).click();
      const dialog = page.getByRole("dialog", { name: "Link an issue" });
      await expect(dialog).toBeVisible();
      await dialog.getByLabel("Search issues").fill(kind.search);
      const option = dialog.getByRole("option", { name: new RegExp(`#1 ${kind.title}`) });
      await expect(option).toBeVisible();
      await expect(option).toContainText(`${kind.label} · ${SCOPE}`);
      await option.click();

      let posts = 0;
      page.on("request", (request) => {
        if (request.method() === "POST" && new URL(request.url()).pathname === `/api/threads/${threadId}/issue-links`) posts += 1;
      });
      const answered = page.waitForResponse(written(""));
      await dialog.getByRole("button", { name: "Link", exact: true }).click();
      expect((await answered).status()).toBe(204);
      await expect(dialog).toBeHidden();
      expect(posts).toBe(1);

      // The service keeps the link and the tracker's snapshot beside the thread.
      const byThread = await links();
      expect(byThread[threadId]).toHaveLength(1);
      expect(byThread[threadId]![0]).toMatchObject({ tracker: kind.tracker, scope: SCOPE, key: "1", display_key: "#1", title: kind.title, state: { category: "open" } });

      // The Details row and the header chip carry the tracker's display key, the thread list its marker.
      const row = card.getByRole("button", { name: `#1 ${kind.title}` });
      await expect(row).toBeVisible();
      await expect(row).toContainText(`${kind.label} · #1`);
      await expect(card.getByRole("button", { name: "Unlink #1" })).toBeVisible();
      await expect(chip(page)).toHaveAttribute("aria-label", "Issues: #1");
      await expect(chip(page)).toContainText("#1");
      await expect(page.getByRole("img", { name: "Issue #1, open" })).toBeVisible();

      // The issue page's Linked threads card lists this thread by its settled title.
      let title = "";
      await expect
        .poll(
          async () => {
            title = (await service.api<{ title: string }>("GET", `/api/threads/${threadId}`)).title;
            return title;
          },
          { timeout: 15_000, message: "the first message names the thread" },
        )
        .not.toBe("New thread");
      await page.goto(`${service.page}${issuePage}`);
      await expect(page.getByRole("heading", { name: kind.title, exact: true })).toBeVisible();
      await expect(page.locator(".page-sub")).toContainText(`#1 · ${kind.label} · ${SCOPE}`);
      const linked = page.getByRole("group", { name: "Linked threads" });
      await expect(linked.locator(`a[href="#/threads/${threadId}"]`)).toBeVisible();
      await expect(linked).toContainText(title);

      // Unlink from the Details row: one remove write, the chip goes, and the issue page lists no thread.
      await page.goto(`${service.page}#/threads/${threadId}`);
      const details = await openDetails(page);
      const removed = page.waitForResponse(written("/remove"));
      await details.getByRole("button", { name: "Unlink #1" }).click();
      expect((await removed).status()).toBe(204);
      await expect(details.getByText("None linked")).toBeVisible();
      await expect(chip(page)).toHaveCount(0);
      expect((await links())[threadId] ?? []).toEqual([]);
      await page.goto(`${service.page}${issuePage}`);
      await expect(page.getByRole("group", { name: "Linked threads" })).toContainText("No thread is linked to this issue yet.");
      await expect(page.getByRole("heading", { name: kind.title, exact: true })).toBeVisible();
    });
  });
}
