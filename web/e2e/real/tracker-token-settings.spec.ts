import { execFileSync } from "node:child_process";
import { join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { expect, test, type Page, type Response } from "@playwright/test";
import { startForgejoStandIn, type ForgejoStandIn } from "./forgejo-standin";
import { startGitLabStandIn, type GitLabStandIn } from "./gitlab-standin";
import { projectSettingsUrl, startProject, type Service } from "./service";

// One service holds the connection from one test to the next (connect, Replace, Remove), so the tests run in order.
test.describe.configure({ mode: "serial" });
test.setTimeout(120_000);

/**
 * F67: the token flows of Settings › Source control › Forges & Accounts › Issue trackers, driven in a browser against a real `orbynd` with
 * `ORBYN_ISSUES=1`. The Forgejo and GitLab trackers are stand-in servers behind the debug-only
 * `ORBYN_E2E_TRACKER_ORIGIN_<X>` override, tokens are kept in memory (`ORBYN_E2E_MEMORY_CREDENTIALS=1`, no keychain), and `gh`
 * is the stand-in on PATH. Everything the page draws is the service's own answer; no route is mocked.
 *
 * Covered here (the other specs call connect and bind over HTTP, or draw the rows with nothing stored):
 *  - Add token…: the one dialog, its password field, the host sent as `https://`, the token only in the JSON body of the one
 *    `POST /api/issues/trackers/forgejo/connect`, the row Saved with the host, no token in any page text, request URL or answer.
 *  - Bind from that connection through the page (Choose…, Save: one `POST /api/projects/{id}/issue-tracker`), and that neither
 *    connect nor bind sends the tracker a request.
 *  - Replace…: Cancel writes nothing; a replacement token is the one the service then sends (the stand-in answers 401 to it,
 *    and a second Replace restores the right one).
 *  - Remove…: Cancel writes nothing; confirming is one `POST …/disconnect`, the row is Not connected, reads are 409, the project's
 *    binding stays and reads as not connected, and the tracker is asked nothing.
 *  - Needs attention, the service's own reason: a stored GitLab connection with no token reads "No token is saved" (banner, row,
 *    Retry, the banner's Try again, Replace and Remove); with no usable keychain it reads "There is no usable keychain here", and a
 *    connect there is refused with the service's sentence in the dialog.
 *
 * A connection with no token cannot be made through the routes (connect saves the token first), so the Needs attention cases store the
 * connection by writing the `issue_trackers` row of the service's SQLite file from outside, which is what a person's store holds after
 * their keychain entry is lost. That is a fixture, not a product route.
 *
 * Not covered: a real tracker or keychain (the stand-ins are UNVERIFIED against one), Azure DevOps and Linear dialogs, a refused
 * token (the service never asks the tracker at connect), and the token fields a password manager might fill.
 */

const WINDOW = { width: 1500, height: 1000 };
const HOST = "https://forge.example.test";
const SCOPE = "acme/widgets";
const WRONG_TOKEN = "forgejo-replacement-token-9999";
const NO_TOKEN = "No token is saved";
const NO_KEYCHAIN = "There is no usable keychain here";

interface TrackerRow {
  tracker: string;
  connected: boolean;
  scope?: string | null;
  host?: string | null;
  detail?: string | null;
}
interface BindingRead {
  binding: { tracker: string; scope: string; connected: boolean } | null;
}

const git = (cwd: string, ...args: string[]) =>
  execFileSync(
    "git",
    ["-c", "user.name=Test", "-c", "user.email=test@example.com", ...args],
    { cwd, stdio: "ignore" },
  );

const bindingPath = (projectId: string) =>
  `/api/projects/${encodeURIComponent(projectId)}/issue-tracker`;
const trackerRows = (service: Service) =>
  service.api<TrackerRow[]>("GET", "/api/issues/trackers");
const rowOf = async (service: Service, tracker: string) =>
  (await trackerRows(service)).find((row) => row.tracker === tracker);

/** What a failed service call says: its status and body, never thrown. */
async function failure(
  service: Service,
  method: string,
  path: string,
  body?: unknown,
): Promise<{ status: number; text: string }> {
  try {
    await service.api(method, path, body);
  } catch (error) {
    const parsed = /^[A-Z]+ \S+: (\d{3}) ([\s\S]*)$/.exec(
      (error as Error).message,
    );
    if (parsed) return { status: Number(parsed[1]), text: parsed[2] ?? "" };
    throw error;
  }
  return { status: 200, text: "" };
}

/** A stored connection with no token, as a store holds it after its keychain entry is lost (see the header). */
function storeConnection(
  service: Service,
  tracker: string,
  host: string,
): void {
  const db = new DatabaseSync(join(service.dataDir, "orbyn.sqlite3"));
  try {
    db.exec("PRAGMA busy_timeout = 5000");
    db.prepare(
      "INSERT OR REPLACE INTO issue_trackers (tracker, host, scopes, connected_at) VALUES (?, ?, '[]', '2026-01-01T00:00:00Z')",
    ).run(tracker, host);
  } finally {
    db.close();
  }
}
function storedTrackers(service: Service): string[] {
  const db = new DatabaseSync(join(service.dataDir, "orbyn.sqlite3"));
  try {
    return (
      db
        .prepare("SELECT tracker FROM issue_trackers ORDER BY tracker")
        .all() as { tracker: string }[]
    ).map((row) => row.tracker);
  } finally {
    db.close();
  }
}

/**
 * Watches one page: every request's URL and body, and the answers of the trackers and binding routes, so a token typed in the
 * dialog can be searched for everywhere it could go. The connect request itself is the one place the token may be.
 */
function watch(page: Page, secrets: string[], servicePage: string) {
  const leaks: string[] = [];
  const writes: { method: string; path: string; body: unknown }[] = [];
  const reads: Promise<void>[] = [];
  const carries = (text: string) =>
    secrets.some((secret) => text.includes(secret));
  page.on("request", (request) => {
    const url = new URL(request.url());
    const data = request.postData() ?? "";
    const ours = url.origin === new URL(servicePage).origin;
    // Every request is searched, whatever its host or path; only recording a write is limited to the service's own routes.
    if (
      ours &&
      url.pathname.startsWith("/api/") &&
      request.method() !== "GET" &&
      /\/(connect|disconnect|issue-tracker)$/.test(url.pathname)
    )
      writes.push({
        method: request.method(),
        path: url.pathname,
        body: data === "" ? undefined : JSON.parse(data),
      });
    if (carries(request.url()))
      leaks.push(`url ${request.method()} ${url.host}${url.pathname}`);
    if (
      carries(data) &&
      !(
        ours && /^\/api\/issues\/trackers\/[a-z_]+\/connect$/.test(url.pathname)
      )
    )
      leaks.push(`body ${request.method()} ${url.host}${url.pathname}`);
  });
  page.on("response", (response: Response) => {
    const url = new URL(response.url());
    if (
      !url.pathname.startsWith("/api/issues/trackers") &&
      !url.pathname.endsWith("/issue-tracker")
    )
      return;
    reads.push(
      response.text().then(
        (text) => {
          if (carries(text)) leaks.push(`answer ${url.pathname}`);
        },
        () => undefined,
      ),
    );
  });
  return {
    writes,
    /** The writes to one route, oldest first. */
    to: (path: string) => writes.filter((write) => write.path === path),
    async clean() {
      await Promise.all(reads);
      const text = await page.evaluate(
        () => document.body.innerText + document.documentElement.outerHTML,
      );
      if (carries(text)) leaks.push("page text");
      return leaks;
    },
  };
}

const connectPath = (tracker: string) =>
  `/api/issues/trackers/${tracker}/connect`;
const disconnectPath = (tracker: string) =>
  `/api/issues/trackers/${tracker}/disconnect`;
const answered = (page: Page, method: string, path: string) =>
  page.waitForResponse(
    (response) =>
      response.request().method() === method &&
      new URL(response.url()).pathname === path,
  );

const table = (page: Page) =>
  page.getByRole("table", { name: "Issue trackers" });
const trackerRow = (page: Page, name: string) =>
  table(page).getByRole("row").filter({ hasText: name });

async function openSettings(page: Page, service: Service, projectId: string) {
  await page.setViewportSize(WINDOW);
  const settings = await projectSettingsUrl(service, projectId, "source-control");
  await page.goto(`${settings}&tab=forges`);
  await expect(page.getByRole("tab", { name: "Forges & Accounts" })).toHaveAttribute("aria-selected", "true", { timeout: 30_000 });
  await expect(table(page)).toBeVisible({ timeout: 30_000 });
}

/** Fills the open token dialog; the address only where the dialog asks for one. */
async function fillDialog(page: Page, token: string, address?: string) {
  const dialog = page.getByRole("dialog");
  if (address !== undefined)
    await dialog.getByRole("textbox", { name: /address/i }).fill(address);
  await dialog.getByLabel("API token").fill(token);
  return dialog;
}

// Forgejo: connect, bind, Replace, Remove. ------------------------------------------------------------------------------------------

test.describe("Forgejo token flows in Settings", () => {
  let standIn: ForgejoStandIn;
  let service: Service;
  let projectId: string;

  test.beforeAll(async () => {
    standIn = await startForgejoStandIn({ scope: SCOPE });
    ({ service, projectId } = await startProject({
      forge: true,
      issues: true,
      env: {
        ORBYN_E2E_TRACKER_ORIGIN_FORGEJO: standIn.origin,
        ORBYN_E2E_MEMORY_CREDENTIALS: "1",
      },
    }));
    // The project's own remote on the connection's host is where its repository list comes from.
    git(service.repo, "remote", "set-url", "origin", `${HOST}/${SCOPE}.git`);
  });
  test.afterAll(async () => {
    await service?.stop();
    await standIn?.stop();
  });

  const candidates = () =>
    failure(
      service,
      "GET",
      `/api/issues/candidates?tracker=forgejo&scope=${encodeURIComponent(SCOPE)}`,
    );

  test("Add token… saves through the one dialog: the host gets https://, the token travels only in the connect body, and the row reads Saved", async ({
    page,
  }) => {
    const seen = watch(page, [standIn.token], service.page);
    await openSettings(page, service, projectId);
    const forgejo = trackerRow(page, "Forgejo");
    await expect(forgejo).toContainText("Not connected");
    await expect(forgejo).toContainText(
      "Host and API token, kept in your keychain",
    );
    await forgejo.getByRole("button", { name: "Add token…" }).click();

    const dialog = page.getByRole("dialog");
    await expect(dialog).toContainText("Forgejo address and token");
    await expect(dialog).toContainText(
      "Paste the token. Orbyn saves it in your keychain and does not show it again.",
    );
    const token = dialog.getByLabel("API token");
    await expect(token).toHaveAttribute("type", "password");
    const save = dialog.getByRole("button", { name: "Save token" });
    await expect(save).toBeDisabled();
    await dialog
      .getByRole("textbox", { name: "Forgejo address" })
      .fill("forge.example.test");
    await expect(save).toBeDisabled();
    await token.fill(standIn.token);
    // The password field is not echoed into the page: React sets the property, never a value attribute.
    await expect(token).not.toHaveAttribute("value", /.+/);
    await expect(save).toBeEnabled();

    const written = answered(page, "POST", connectPath("forgejo"));
    await save.click();
    const connect = await written;
    expect(connect.status()).toBe(200);
    expect(new URL(connect.request().url()).search).toBe("");
    expect(connect.request().postDataJSON()).toEqual({
      host: HOST,
      token: standIn.token,
    });
    const answer = await connect.text();
    expect(answer).not.toContain(standIn.token);
    expect(JSON.parse(answer)).toMatchObject({
      tracker: "forgejo",
      connected: true,
      host: HOST,
    });

    await expect(dialog).toHaveCount(0);
    await expect(page.locator('input[type="password"]')).toHaveCount(0);
    await expect(forgejo).toContainText("Saved");
    await expect(forgejo).toContainText(`Saved in your keychain · ${HOST}`);
    await expect(
      forgejo.getByRole("button", { name: "Replace…" }),
    ).toBeVisible();
    await expect(
      forgejo.getByRole("button", { name: "Remove…" }),
    ).toBeVisible();
    await expect(
      forgejo.getByRole("button", { name: "Add token…" }),
    ).toHaveCount(0);
    expect(await rowOf(service, "forgejo")).toMatchObject({
      connected: true,
      host: HOST,
    });
    expect(seen.to(connectPath("forgejo"))).toHaveLength(1);

    // Bound from this connection through the page: its repository list is the project's own remote, and one Save is one bind.
    const repository = page.locator('.trk-repo[data-tracker="forgejo"]');
    await expect(repository).toContainText("None chosen");
    await repository
      .getByRole("button", { name: "Choose…", exact: true })
      .click();
    await repository.getByRole("radio", { name: SCOPE, exact: true }).check();
    const bound = answered(page, "POST", bindingPath(projectId));
    await repository.getByRole("button", { name: "Save", exact: true }).click();
    expect((await bound).status()).toBe(200);
    await expect(repository.locator(".trk-repo-value")).toHaveText(SCOPE);
    expect(
      (await service.api<BindingRead>("GET", bindingPath(projectId))).binding,
    ).toMatchObject({ tracker: "forgejo", scope: SCOPE, connected: true });
    expect(seen.to(bindingPath(projectId))).toEqual([
      {
        method: "POST",
        path: bindingPath(projectId),
        body: { tracker: "forgejo", scope: SCOPE },
      },
    ]);

    // The service asked the tracker nothing at connect or at bind; a read afterwards is the first request, and it carries the token.
    expect(standIn.requests).toHaveLength(0);
    expect((await candidates()).status).toBe(200);
    expect(standIn.requests.length).toBeGreaterThan(0);
    expect(standIn.requests.every((request) => request.authorized)).toBe(true);
    expect(JSON.stringify(standIn.requests)).not.toContain(standIn.token);
    expect(await seen.clean()).toEqual([]);
  });

  test("Replace… keeps the saved token until Save; Cancel writes nothing; the replacement is the token the service then sends", async ({
    page,
  }) => {
    const seen = watch(page, [standIn.token, WRONG_TOKEN], service.page);
    await openSettings(page, service, projectId);
    const forgejo = trackerRow(page, "Forgejo");
    await expect(forgejo).toContainText("Saved");

    // Cancel: the dialog closes, nothing is written and the row is as it was.
    await forgejo.getByRole("button", { name: "Replace…" }).click();
    let dialog = await fillDialog(page, WRONG_TOKEN);
    await expect(dialog).toContainText(
      "Paste the new token. The saved token stays until the new one is saved.",
    );
    // The address is the saved host, ready to keep.
    await expect(
      dialog.getByRole("textbox", { name: "Forgejo address" }),
    ).toHaveValue(HOST);
    await dialog.getByRole("button", { name: "Cancel" }).click();
    await expect(dialog).toHaveCount(0);
    expect(seen.writes).toEqual([]);
    const before = standIn.requests.length;
    expect((await candidates()).status).toBe(200);
    expect(
      standIn.requests.slice(before).every((request) => request.authorized),
    ).toBe(true);

    // Save a different token: the row stays Saved (the row cannot know), and the next read is sent with it and refused by the stand-in.
    await forgejo.getByRole("button", { name: "Replace…" }).click();
    dialog = await fillDialog(page, WRONG_TOKEN);
    const replaced = answered(page, "POST", connectPath("forgejo"));
    await dialog.getByRole("button", { name: "Save token" }).click();
    expect((await replaced).request().postDataJSON()).toEqual({
      host: HOST,
      token: WRONG_TOKEN,
    });
    await expect(dialog).toHaveCount(0);
    await expect(forgejo).toContainText("Saved");
    const mark = standIn.requests.length;
    expect((await candidates()).status).toBeGreaterThanOrEqual(400);
    const sent = standIn.requests.slice(mark);
    expect(sent.length).toBeGreaterThan(0);
    expect(
      sent.every((request) => !request.authorized && request.status === 401),
    ).toBe(true);

    // And back to the stand-in's own token: reads are accepted again.
    await forgejo.getByRole("button", { name: "Replace…" }).click();
    dialog = await fillDialog(page, standIn.token);
    await dialog.getByRole("button", { name: "Save token" }).click();
    await expect(dialog).toHaveCount(0);
    const again = standIn.requests.length;
    expect((await candidates()).status).toBe(200);
    expect(
      standIn.requests
        .slice(again)
        .every((request) => request.authorized && request.status === 200),
    ).toBe(true);
    expect(seen.to(connectPath("forgejo"))).toHaveLength(2);
    expect(await seen.clean()).toEqual([]);
  });

  test("Remove… asks first; Cancel writes nothing; confirming is one disconnect, the binding stays and reads as not connected", async ({
    page,
  }) => {
    const seen = watch(page, [standIn.token, WRONG_TOKEN], service.page);
    await openSettings(page, service, projectId);
    const forgejo = trackerRow(page, "Forgejo");
    await expect(forgejo).toContainText("Saved");

    await forgejo.getByRole("button", { name: "Remove…" }).click();
    const confirm = page.getByRole("dialog");
    await expect(confirm).toContainText(
      "Remove Forgejo’s token from the keychain?",
    );
    await expect(confirm).toContainText("Orbyn deletes the token it saved.");
    await confirm.getByRole("button", { name: "Cancel" }).click();
    await expect(confirm).toHaveCount(0);
    expect(seen.writes).toEqual([]);
    expect(await rowOf(service, "forgejo")).toMatchObject({ connected: true });

    const asked = standIn.requests.length;
    await forgejo.getByRole("button", { name: "Remove…" }).click();
    const removed = answered(page, "POST", disconnectPath("forgejo"));
    await page
      .getByRole("dialog")
      .getByRole("button", { name: "Remove token" })
      .click();
    const disconnect = await removed;
    expect(disconnect.status()).toBe(200);
    expect(JSON.parse(await disconnect.text())).toMatchObject({
      tracker: "forgejo",
      connected: false,
    });
    await expect(forgejo).toContainText("Not connected");
    await expect(
      forgejo.getByRole("button", { name: "Add token…" }),
    ).toBeVisible();
    await expect(
      forgejo.getByRole("button", { name: /Replace|Remove/ }),
    ).toHaveCount(0);
    await expect(page.locator(".trk-repo")).toHaveCount(0);
    expect(seen.to(disconnectPath("forgejo"))).toHaveLength(1);
    expect(await rowOf(service, "forgejo")).toMatchObject({
      connected: false,
      host: null,
    });

    // The service reads nothing for it now, and the tracker was asked nothing by the removal.
    const refused = await candidates();
    expect(refused.status).toBe(409);
    expect(refused.text).toContain("tracker_not_connected");
    expect(standIn.requests).toHaveLength(asked);
    // The project's binding is kept, and the service says it is not connected.
    expect(
      (await service.api<BindingRead>("GET", bindingPath(projectId))).binding,
    ).toMatchObject({ tracker: "forgejo", scope: SCOPE, connected: false });
    expect(await seen.clean()).toEqual([]);
  });
});

// GitLab: a stored connection with no token is Needs attention, in the service's own words. ---------------------------------------

test.describe("Needs attention: No token is saved", () => {
  let standIn: GitLabStandIn;
  let service: Service;
  let projectId: string;
  const GL_HOST = "https://gitlab.example.test";

  test.beforeAll(async () => {
    standIn = await startGitLabStandIn({ scope: SCOPE });
    ({ service, projectId } = await startProject({
      forge: true,
      issues: true,
      env: {
        ORBYN_E2E_TRACKER_ORIGIN_GITLAB: standIn.origin,
        ORBYN_E2E_MEMORY_CREDENTIALS: "1",
      },
    }));
    // The project's own remote on the connection's host is the scope a read can name.
    git(service.repo, "remote", "set-url", "origin", `${GL_HOST}/${SCOPE}.git`);
  });
  test.afterAll(async () => {
    await service?.stop();
    await standIn?.stop();
  });

  test("the banner, the row and the API say the service's reason; Retry asks again; Try again picks up a token saved meanwhile", async ({
    page,
  }) => {
    const seen = watch(page, [standIn.token], service.page);
    storeConnection(service, "gitlab", GL_HOST);
    expect(await rowOf(service, "gitlab")).toEqual({
      tracker: "gitlab",
      connected: false,
      scope: null,
      host: GL_HOST,
      detail: NO_TOKEN,
    });

    await openSettings(page, service, projectId);
    const banner = page.locator(".set-banner.err");
    await expect(banner).toHaveCount(1);
    await expect(banner).toHaveAttribute("role", "alert");
    await expect(banner).toContainText(NO_TOKEN);
    const gitlab = trackerRow(page, "GitLab");
    await expect(gitlab).toContainText("Needs attention");
    await expect(gitlab).toContainText(`Saved in your keychain · ${GL_HOST}`);
    for (const name of ["Retry", "Replace…", "Remove…"])
      await expect(gitlab.getByRole("button", { name })).toBeVisible();
    await expect(
      gitlab.getByRole("button", { name: "Add token…" }),
    ).toHaveCount(0);
    // No other tracker is flagged.
    await expect(
      table(page).getByRole("row").filter({ hasText: "Needs attention" }),
    ).toHaveCount(1);

    // Retry reads the trackers again; nothing changed, so it still says the same.
    const asked = answered(page, "GET", "/api/issues/trackers");
    await gitlab.getByRole("button", { name: "Retry" }).click();
    expect((await asked).status()).toBe(200);
    await expect(banner).toContainText(NO_TOKEN);
    await expect(gitlab).toContainText("Needs attention");

    // A token saved meanwhile (another window, or the API): the banner's Try again reads the rows again and the row is Saved.
    await service.api("POST", connectPath("gitlab"), {
      host: GL_HOST,
      token: standIn.token,
    });
    const second = answered(page, "GET", "/api/issues/trackers");
    await banner.getByRole("button", { name: "Try again" }).click();
    await second;
    await expect(gitlab).toContainText("Saved");
    await expect(gitlab).not.toContainText("Needs attention");
    await expect(page.locator(".set-banner.err")).toHaveCount(0);
    expect(await rowOf(service, "gitlab")).toMatchObject({
      connected: true,
      host: GL_HOST,
      detail: null,
    });
    // The saved token is what the service sends GitLab.
    expect(
      (
        await failure(
          service,
          "GET",
          `/api/issues/candidates?tracker=gitlab&scope=${encodeURIComponent(SCOPE)}`,
        )
      ).status,
    ).toBe(200);
    expect(standIn.requests.length).toBeGreaterThan(0);
    expect(standIn.requests.every((request) => request.authorized)).toBe(true);
    expect(seen.writes).toEqual([]);
    expect(await seen.clean()).toEqual([]);
  });

  test("Replace… on a Needs attention row saves a token into the stored connection: the host is kept and the banner goes", async ({
    page,
  }) => {
    // Drop the token the previous test saved, then store the connection alone again.
    await service.api("POST", disconnectPath("gitlab"));
    storeConnection(service, "gitlab", GL_HOST);
    const seen = watch(page, [standIn.token], service.page);
    await openSettings(page, service, projectId);
    const gitlab = trackerRow(page, "GitLab");
    await expect(gitlab).toContainText("Needs attention");
    await gitlab.getByRole("button", { name: "Replace…" }).click();
    const dialog = await fillDialog(page, standIn.token);
    // The saved address is already in the field, and GitLab's default is not substituted for it.
    await expect(
      dialog.getByRole("textbox", { name: "GitLab address" }),
    ).toHaveValue(GL_HOST);
    const written = answered(page, "POST", connectPath("gitlab"));
    await dialog.getByRole("button", { name: "Save token" }).click();
    expect((await written).request().postDataJSON()).toEqual({
      host: GL_HOST,
      token: standIn.token,
    });
    await expect(dialog).toHaveCount(0);
    await expect(gitlab).toContainText("Saved");
    await expect(page.locator(".set-banner.err")).toHaveCount(0);
    expect(await rowOf(service, "gitlab")).toMatchObject({
      connected: true,
      detail: null,
    });
    expect(await seen.clean()).toEqual([]);
  });

  test("Remove… on a Needs attention row deletes the stored connection and the row is Not connected", async ({
    page,
  }) => {
    await service.api("POST", disconnectPath("gitlab"));
    storeConnection(service, "gitlab", GL_HOST);
    expect(storedTrackers(service)).toEqual(["gitlab"]);
    await openSettings(page, service, projectId);
    const gitlab = trackerRow(page, "GitLab");
    await expect(gitlab).toContainText("Needs attention");
    await gitlab.getByRole("button", { name: "Remove…" }).click();
    const removed = answered(page, "POST", disconnectPath("gitlab"));
    await page
      .getByRole("dialog")
      .getByRole("button", { name: "Remove token" })
      .click();
    expect((await removed).status()).toBe(200);
    await expect(gitlab).toContainText("Not connected");
    await expect(
      gitlab.getByRole("button", { name: "Add token…" }),
    ).toBeVisible();
    await expect(page.locator(".set-banner.err")).toHaveCount(0);
    expect(storedTrackers(service)).toEqual([]);
    expect(await rowOf(service, "gitlab")).toMatchObject({
      connected: false,
      host: null,
      detail: null,
    });
  });
});

// No usable keychain: the service's own sentences, on a connect and on a stored connection. --------------------------------------

test.describe("Needs attention: no usable keychain", () => {
  let service: Service;
  let projectId: string;

  test.beforeAll(async () => {
    ({ service, projectId } = await startProject({
      forge: true,
      issues: true,
      keychainUnavailable: true,
    }));
  });
  test.afterAll(() => service?.stop());

  test("a connect is refused in the dialog with the service's sentence and stores nothing; a stored connection reads the same reason", async ({
    page,
  }) => {
    const secret = "never-saved-token-4242";
    const seen = watch(page, [secret], service.page);
    await openSettings(page, service, projectId);
    const forgejo = trackerRow(page, "Forgejo");
    await forgejo.getByRole("button", { name: "Add token…" }).click();
    const dialog = await fillDialog(page, secret, "forge.example.test");
    const written = answered(page, "POST", connectPath("forgejo"));
    await dialog.getByRole("button", { name: "Save token" }).click();
    const refused = await written;
    expect(refused.status()).toBe(422);
    expect(refused.request().postDataJSON()).toEqual({
      host: HOST,
      token: secret,
    });
    // The dialog stays open and says the service's words, as text; the row is still Not connected and nothing was stored.
    const alert = dialog.getByRole("alert");
    await expect(alert).toContainText(
      "There is no usable keychain here, so a token cannot be saved.",
    );
    await expect(dialog).toBeVisible();
    expect(await rowOf(service, "forgejo")).toMatchObject({
      connected: false,
      host: null,
    });
    expect(storedTrackers(service)).toEqual([]);
    await dialog.getByRole("button", { name: "Cancel" }).click();
    await expect(dialog).toHaveCount(0);
    await expect(forgejo).toContainText("Not connected");

    // A connection stored before the keychain went away reads Needs attention with the service's other sentence.
    storeConnection(service, "gitlab", "https://gitlab.example.test");
    expect(await rowOf(service, "gitlab")).toMatchObject({
      connected: false,
      detail: NO_KEYCHAIN,
    });
    await page.reload();
    await expect(table(page)).toBeVisible({ timeout: 30_000 });
    const gitlab = trackerRow(page, "GitLab");
    await expect(gitlab).toContainText("Needs attention");
    await expect(page.locator(".set-banner.err")).toContainText(NO_KEYCHAIN);
    await expect(gitlab.getByRole("button", { name: "Retry" })).toBeVisible();
    // The token typed for the refused connect is in none of the page, its requests other than the connect, or the answers.
    expect(await seen.clean()).toEqual([]);
  });
});
